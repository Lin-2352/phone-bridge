package dev.phonebridge.app.ui.settings

import android.app.Application
import android.content.Intent
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Group
import dev.phonebridge.app.MainActivity
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.groupTitle
import dev.phonebridge.app.ui.TAB_EXTRA
import dev.phonebridge.app.ui.loadFrom
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** Settings says what is so: before the first pairing, and while a PC uses the phone. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class SettingsTruthTest {
    @get:Rule
    val compose = createEmptyComposeRule()
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val studio = PbPeer("a".repeat(64), "Studio PC", "4f2a 91c0")
    private val laptop = PbPeer("b".repeat(64), "Laptop", "b81d 07e3")
    private var stopped = 0

    private fun node(vararg pcs: PbPeer) {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = pcs.toList()
            override fun stopControl() { stopped++ }
            override fun controlRefusedAt() = 0uL
            override fun discoveryActive() = true
            override fun peerChanged(peerId: String) = false
        }
        Bridge.nodeReady.value = true
        Bridge.pcsChanged(app)
    }

    @After
    fun forget() {
        Bridge.controlledBy.value = null
        Bridge.node = null
        Bridge.nodeReady.value = false
        Bridge.pcsChanged(app)
    }

    @Test
    fun never_ends_the_control_that_pc_has_now_and_no_other() {
        node(studio, laptop)
        Bridge.controlledById = studio.id
        Bridge.controlledBy.value = "Studio PC"
        Bridge.answer(app, laptop, ConsentKind.Control, Allow.Never)
        Bridge.answer(app, studio, ConsentKind.Control, Allow.Ask)
        assertEquals("only a Never, and only this PC's", 0, stopped)
        Bridge.answer(app, studio, ConsentKind.Control, Allow.Never)
        assertEquals(1, stopped)
        assertEquals(Allow.Never, Prefs(app).pcAllow(studio.id, ConsentKind.Control))
    }

    private fun open(g: Group) = compose.onNode(hasContentDescription("${groupTitle(g)}. ", substring = true)).performClick()

    private fun settings() = Robolectric.buildActivity(MainActivity::class.java, Intent(app, MainActivity::class.java).putExtra(TAB_EXTRA, "settings")).setup()

    /** Bug 5: files and notifications start with a stored "on", which no PC has. */
    @Test
    fun before_the_first_pairing_nothing_reads_as_shared() {
        node()
        val a = settings()
        for ((g, title) in listOf(Group.Files to "Accept from my devices automatically", Group.Notifications to "Notifications on PC", Group.Clipboard to "Share clipboard")) {
            open(g)
            compose.waitForIdle()
            val row = compose.onNode(hasText(title) and hasText(PAIR_FIRST)).fetchSemanticsNode()
            assertEquals(title, ToggleableState.Off, row.config[SemanticsProperties.ToggleableState])
            a.get().onBackPressedDispatcher.onBackPressed()
            compose.waitForIdle()
        }
        a.pause().stop().destroy()
    }

    @Test
    fun a_search_hit_brings_its_row_into_view() {
        node(studio)
        val a = settings()
        compose.onNodeWithText("Search settings").performTextInput("passwords")
        compose.onNodeWithText("Passwords and codes").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Passwords and codes").assertIsDisplayed()
        compose.onNodeWithText("Privacy").assertExists()
        a.pause().stop().destroy()
    }

    /** Its row is gone, so a stored "on" must not keep the glass off. */
    @Test
    fun a_stored_reduce_transparency_no_longer_turns_the_glass_off() {
        val p = dev.phonebridge.app.Prefs(app).apply { reduceTransparency = true }
        dev.phonebridge.app.ui.ThemeChoice.loadFrom(p)
        org.junit.Assert.assertFalse(dev.phonebridge.app.ui.ThemeChoice.reduceTransparency.value)
    }

    private fun ink(text: String): androidx.compose.ui.graphics.Color {
        val out = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
        compose.onNodeWithText(text, useUnmergedTree = true).performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult) { it(out) }
        return out.first().layoutInput.style.color
    }

    /** P4: without a screen lock the unlock switch is visibly off limits, and its title is muted like its reason. */
    @Test
    fun the_unlock_switch_without_a_screen_lock_is_disabled_and_looks_it() {
        node(studio)
        val a = settings()
        compose.onNode(hasContentDescription("${groupTitle(Group.Security)}. ", substring = true)).performScrollTo().performClick()
        compose.waitForIdle()
        val title = "Ask for unlock before sensitive actions"
        val row = compose.onNode(hasText(title) and hasText("Set a screen lock first")).fetchSemanticsNode()
        org.junit.Assert.assertTrue("disabled", SemanticsProperties.Disabled in row.config)
        assertEquals("muted title", ink("Set a screen lock first"), ink(title))
        a.pause().stop().destroy()
    }

    /** P4: every row of the quick panel that cannot be used says why. */
    @Test
    fun the_quick_panel_says_why_a_row_cannot_be_used() {
        org.robolectric.Shadows.shadowOf(app).grantPermissions(android.Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Prefs(app).enabled = false
        node(studio)
        Bridge.running.value = false
        Bridge.startingSince = 0L
        val a = Robolectric.buildActivity(dev.phonebridge.app.QuickPanelActivity::class.java).setup()
        compose.waitForIdle()
        for (title in listOf("Share clipboard", "Send clipboard now", "Passwords and codes", "Accept files automatically", "Touchpad and keyboard")) {
            compose.onNode(hasText(title) and hasText("Turn on Relay first")).assertExists()
        }
        a.pause().stop().destroy()
    }

    /** P13: nothing on the quick panel is a button without a name. */
    @Test
    fun every_button_of_the_quick_panel_has_a_name() {
        org.robolectric.Shadows.shadowOf(app).grantPermissions(android.Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Prefs(app).enabled = false
        node(studio)
        val a = Robolectric.buildActivity(dev.phonebridge.app.QuickPanelActivity::class.java).setup()
        compose.waitForIdle()
        val unnamed = compose.onAllNodes(androidx.compose.ui.test.hasClickAction()).fetchSemanticsNodes()
            .filter { SemanticsProperties.Text !in it.config && SemanticsProperties.ContentDescription !in it.config }
        assertEquals(unnamed.map { it.boundsInRoot }.toString(), 0, unnamed.size)
        a.pause().stop().destroy()
    }
}
