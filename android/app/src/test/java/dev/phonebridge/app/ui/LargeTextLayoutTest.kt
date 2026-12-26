package dev.phonebridge.app.ui

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.PcLink
import dev.phonebridge.app.Pcs
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.Timeline
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.ExternalResource
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode
import uniffi.pb_ffi.PbPeer

/** Font scale 2 and a phone on its side lose no words. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class LargeTextLayoutTest {
    // Before the Compose rule, which starts the activity that reads the text size.
    @get:Rule(order = 0)
    val large = object : ExternalResource() {
        override fun before() = RuntimeEnvironment.setFontScale(2f)
    }

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    @Before
    fun a_pc_that_is_away() {
        val info = android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 }
        org.robolectric.Shadows.shadowOf(app.getSystemService(android.app.ActivityManager::class.java)).setMemoryInfo(info)
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.linked.value = "Studio PC"
        Bridge.pcs.value = Pcs(listOf(PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        Bridge.links.value = mapOf("pc" to PcLink(LinkState.Away))
        Prefs(app).notifyToPc = false
        Timeline.init(app)
        Timeline.clear()
    }

    @After
    fun gone() {
        Bridge.links.value = emptyMap()
        Bridge.pcs.value = Pcs()
        Bridge.linked.value = null
        Timeline.clear()
    }

    private fun show(tab: Tab, look: Int = 1) {
        ThemeChoice.look.intValue = look
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(tab) } }
        repeat(2) { compose.mainClock.advanceTimeBy(2_000) }
    }

    /** The words of every text that holds [text], with how it was laid out. */
    private fun layouts(text: String): List<TextLayoutResult> {
        val action = SemanticsActions.GetTextLayoutResult
        return compose.onAllNodes(SemanticsMatcher.keyIsDefined(action), useUnmergedTree = true).fetchSemanticsNodes().mapNotNull { n ->
            val found = mutableListOf<TextLayoutResult>()
            compose.runOnUiThread { n.config[action].action?.invoke(found) }
            found.firstOrNull()?.takeIf { it.layoutInput.text.text == text }
        }
    }

    private fun whole(text: String) {
        val all = layouts(text)
        assertTrue("$text is not on the screen", all.isNotEmpty())
        for (l in all) assertTrue("$text is cut", (0 until l.lineCount).none { l.isLineEllipsized(it) } && !l.multiParagraph.didExceedMaxLines)
        for (l in all) assertTrue("$text is taller than its place", l.multiParagraph.height <= l.size.height + 1)
    }

    @Test
    fun tab_words_stay_on_one_line() {
        show(Tab.Home)
        for (t in Tab.entries) for (l in layouts(t.label)) assertEquals("${t.label} is broken over lines", 1, l.lineCount)
    }

    @Test
    fun the_home_card_keeps_the_name_and_the_state() {
        show(Tab.Home)
        whole("Studio PC")
        compose.onNodeWithText("Not connected", substring = true, useUnmergedTree = true).assertHeightIsAtLeast(20.dp)
        // Beside two buttons the words had a column narrower than one word.
        for (l in layouts("Transfers")) assertEquals("Transfers is broken over lines", 1, l.lineCount)
    }

    @Test
    fun a_history_row_keeps_the_name_the_size_and_the_pc() {
        Timeline.add(TlEntry(TlKind.File, TlDir.ToPc, "Studio PC", System.currentTimeMillis() - 90_000_000, "IMG_2041.jpg", 2_100_000))
        show(Tab.Timeline)
        whole("IMG_2041.jpg, 2.1 MB")
        whole("Studio PC")
    }

    @Test
    fun a_transfer_keeps_its_name_beside_a_button() {
        ThemeChoice.look.intValue = 1
        Transfers.items.add(TransferItem(1, 1, "", "Studio PC", "Report 1.pdf", 2_400_000, 2_400_000, false, TransferState.Done, uri = "file:///x/files/incoming/a.pdf"))
        compose.setContent { RelayTheme { TransfersScreen(onBack = {}) } }
        whole("Report 1.pdf")
        Transfers.items.clear()
    }

    @Test
    fun native_home_says_in_full_that_no_pc_is_paired() {
        Bridge.linked.value = null
        Bridge.pcs.value = Pcs()
        Bridge.links.value = emptyMap()
        Prefs(app).lastPcName = null
        show(Tab.Home, look = 0)
        whole("No PC paired")
    }

    /** At the usual text size too: two buttons beside the words cut both the name and the state. */
    @Test
    fun an_away_pc_keeps_its_name_beside_two_buttons() {
        RuntimeEnvironment.setFontScale(1f)
        show(Tab.Home)
        whole("Studio PC")
        val state = compose.onNodeWithText("Not connected", substring = true, useUnmergedTree = true).fetchSemanticsNode()
        val words = state.config[androidx.compose.ui.semantics.SemanticsProperties.Text].single().text
        whole(words)
    }

    @Test
    fun the_settings_list_says_the_whole_state() {
        show(Tab.Settings)
        whole("Control needs accessibility permission")
    }

    @Test
    fun the_touchpad_buttons_hold_their_words() {
        org.robolectric.Robolectric.buildActivity(dev.phonebridge.app.TouchpadActivity::class.java).setup()
        repeat(2) { compose.mainClock.advanceTimeBy(2_000) }
        whole("Left")
        whole("Right")
    }

    @Test
    fun the_picker_says_a_long_pc_name_in_full() {
        org.robolectric.Shadows.shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        val name = "Living room laptop with a long name"
        compose.setContent { RelayTheme { DevicePickerSheet(listOf(PickerRow("a", name, "Not connected", false, false)), {}, {}) } }
        compose.waitForIdle()
        whole(name)
    }

    /** Three things wrong at once: the last "Fix" must still be within reach. */
    private fun every_problem_can_be_reached() {
        Prefs(app).apply { notifyToPc = true; shareScreenshots = true }
        org.robolectric.Shadows.shadowOf(app.getSystemService(android.app.NotificationManager::class.java)).setNotificationsEnabled(false)
        show(Tab.Home)
        fun buttons() = compose.onAllNodes(androidx.compose.ui.test.hasText("Fix") and androidx.compose.ui.test.hasClickAction())
        repeat(20) {
            if (buttons().fetchSemanticsNodes().size < 3) {
                Thread.sleep(100)
                compose.mainClock.advanceTimeBy(2_000)
            }
        }
        // A finger on the problems, as a person would scroll them (performScrollTo never returns with the clock held).
        repeat(4) {
            buttons()[0].performTouchInput { swipeUp(startY = centerY, endY = centerY - 600f) }
            compose.mainClock.advanceTimeBy(2_000)
        }
        val last = buttons()[2]
        repeat(2) { compose.mainClock.advanceTimeBy(2_000) }
        val at = last.fetchSemanticsNode()
        // The hint's own words: "Message" alone where the PC's name would not fit.
        val hint = androidx.compose.ui.test.hasText("Message", substring = true) and androidx.compose.ui.test.hasAnyAncestor(androidx.compose.ui.test.hasSetTextAction())
        val box = compose.onNode(hint, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertEquals("cut off", at.size.height.toFloat(), at.boundsInRoot.height, 1f)
        assertTrue("under the message box: ${at.boundsInRoot} $box", at.boundsInRoot.bottom <= box.top)
        Prefs(app).shareScreenshots = false
    }

    @Test
    fun with_large_text_every_problem_can_be_reached() = every_problem_can_be_reached()

    @Test
    @Config(sdk = [34], qualifiers = "w900dp-h412dp-land-xhdpi")
    fun on_its_side_every_problem_can_be_reached() {
        RuntimeEnvironment.setFontScale(1f)
        every_problem_can_be_reached()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w412dp-h3200dp-xhdpi")
    fun native_recent_rows_keep_the_pc_and_the_time() {
        val at = java.time.LocalDate.now().minusDays(1).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        Timeline.add(TlEntry(TlKind.File, TlDir.ToPc, "Studio PC", at, "IMG_2041.jpg", 2_100_000))
        show(Tab.Home, look = 0)
        whole("Studio PC")
        val time = compose.onNodeWithText("Yesterday", substring = true, useUnmergedTree = true).fetchSemanticsNode()
        whole(time.config[androidx.compose.ui.semantics.SemanticsProperties.Text].single().text)
    }

    @Test
    fun native_quick_tiles_keep_their_words() {
        show(Tab.Home, look = 0)
        whole("Send clipboard")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w900dp-h412dp-land-xhdpi")
    fun the_empty_home_card_can_be_read_on_its_side() {
        RuntimeEnvironment.setFontScale(1f)
        show(Tab.Home)
        val words = compose.onNodeWithText("Nothing yet", useUnmergedTree = true)
        val node = words.fetchSemanticsNode()
        assertEquals("cut off", node.size.height.toFloat(), node.boundsInRoot.height, 1f)
        // Nor past the end of the list it stands in, where rows are not drawn.
        val list = compose.onAllNodes(androidx.compose.ui.test.hasScrollToIndexAction()).fetchSemanticsNodes().single().boundsInRoot
        assertTrue("past the list: ${node.boundsInRoot} $list", node.boundsInRoot.bottom <= list.bottom && node.boundsInRoot.top >= list.top)
    }

    /** The PC's name stands in the head above the box, so the hint may drop it rather than be cut. */
    @Test
    fun the_message_hint_is_not_cut() {
        show(Tab.Home)
        whole("Message")
    }
}
