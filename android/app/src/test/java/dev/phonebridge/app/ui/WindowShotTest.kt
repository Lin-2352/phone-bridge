package dev.phonebridge.app.ui

import android.app.Activity
import android.app.Application
import android.content.Intent
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ApplicationProvider
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.phonebridge.app.AudioConsentActivity
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.CameraConsentActivity
import dev.phonebridge.app.ChoosePcActivity
import dev.phonebridge.app.ControlRequestActivity
import dev.phonebridge.app.Group
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.MainActivity
import dev.phonebridge.app.PcLink
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.ProcessTextActivity
import dev.phonebridge.app.QuickPanelActivity
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.ScreenConsentActivity
import dev.phonebridge.app.ShareActivity
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.TouchpadActivity
import dev.phonebridge.app.groupTitle
import dev.phonebridge.app.ui.pairing.PairPhase
import dev.phonebridge.app.ui.pairing.PairingFlow
import java.time.LocalDate
import java.time.ZoneId
import org.junit.After
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/**
 * Review pictures of the windows [ShotTest] cannot show: settings pages, questions, the share sheet, the scanner, the
 * quick panel, the touchpad. Real activities and the whole screen, so dialogs and sheets are in the picture. Written
 * only when `RELAY_SHOTS` names a folder.
 */
@OptIn(ExperimentalRoborazziApi::class, ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class WindowShotTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val dir get() = System.getenv("RELAY_SHOTS")
    private val at = LocalDate.now().minusDays(1).atTime(12, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()

    @Before
    fun a_phone_paired_with_two_pcs() {
        assumeTrue(dir != null)
        val info = android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 }
        shadowOf(app.getSystemService(android.app.ActivityManager::class.java)).setMemoryInfo(info)
        shadowOf(app).grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS, android.Manifest.permission.HIDE_OVERLAY_WINDOWS)
        // Before the node is there: a changed switch is handed to it at once.
        Prefs(app).themeLook = 1
        Prefs(app).notifyToPc = false
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer(PC, "Studio PC", "4f2a 91c0"), PbPeer(LAPTOP, "Laptop", "b81d 07e3"))
            override fun peerChanged(peerId: String) = false
            override fun controlRefusedAt() = 0uL
            override fun discoveryActive() = true
            // Each window declines when it is closed.
            override fun answerScreen(id: ULong, accept: uniffi.pb_ffi.PbScreenAccept?): uniffi.pb_ffi.PbScreen? = null
            override fun answerCamera(id: ULong, accept: uniffi.pb_ffi.PbCameraAccept?): uniffi.pb_ffi.PbScreen? = null
            override fun answerOffer(id: ULong, accept: Boolean) {}
            override fun answerAudioRefuse(id: ULong, reason: UByte) {}
        }
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.pcsChanged(ApplicationProvider.getApplicationContext())
        Bridge.links.value = mapOf(PC to PcLink(LinkState.Connected), LAPTOP to PcLink(LinkState.Away))
        compose.mainClock.autoAdvance = false
    }

    @After
    fun forget() {
        Bridge.node = null
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.pcsChanged(ApplicationProvider.getApplicationContext())
        Bridge.links.value = emptyMap()
        Bridge.sas.value = null
        PairingFlow.phase.value = PairPhase.Idle
        Timeline.clear()
    }

    private fun settle(ms: Long = 1_500) {
        shadowOf(android.os.Looper.getMainLooper()).idle()
        compose.mainClock.advanceTimeBy(ms)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        compose.mainClock.advanceTimeBy(100)
    }

    /** Opens [cls] in light and in dark, lets [act] bring it to the state to show, and takes the whole screen. */
    private fun <A : Activity> shot(name: String, cls: Class<A>, intent: Intent = Intent(app, cls), act: () -> Unit = {}) {
        for ((mode, theme) in listOf(1 to "light", 2 to "dark")) {
            Prefs(app).theme = mode
            val a = Robolectric.buildActivity(cls, intent).setup()
            settle()
            act()
            // Twice: a tap, then the sheet or menu it opens.
            settle()
            settle()
            captureScreenRoboImage("$dir/win-$name-$theme.png")
            a.pause().stop().destroy()
            settle(200)
        }
    }

    /** A menu, a sheet or a list read in the background: there when it is there, not after a fixed time. */
    private fun await(there: () -> Boolean) {
        repeat(40) { if (there()) return; Thread.sleep(25); settle(100) }
        throw AssertionError("not on the screen in time")
    }

    private fun main(tab: String = "home") = Intent(app, MainActivity::class.java).putExtra(TAB_EXTRA, tab)
    private fun shows(text: String) = compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
    private fun tap(text: String) { await { shows(text) }; compose.onNodeWithText(text).performClick() }
    private fun tapNamed(description: String) {
        await { compose.onAllNodesWithContentDescription(description, substring = true).fetchSemanticsNodes().isNotEmpty() }
        compose.onAllNodesWithContentDescription(description, substring = true).onFirst().performClick()
    }
    private fun openGroup(g: Group) {
        val row = compose.onNode(hasContentDescription("${groupTitle(g)}. ", substring = true))
        // A scroll is an animation: it never ends while the clock stands still.
        compose.mainClock.autoAdvance = true
        row.performScrollTo()
        compose.mainClock.autoAdvance = false
        // The scroll ends at the page's foot, where the glass bar still lies over the row: a touch there meets a tab.
        row.performSemanticsAction(SemanticsActions.OnClick)
        await { !shows("Search settings") }
    }

    private fun asks(cls: Class<out Activity>) = Intent(app, cls)
        .putExtra("id", 7L).putExtra("peer", "Studio PC").putExtra("peerId", PC)
        .putExtra("at", android.os.SystemClock.elapsedRealtime())

    @Test
    fun settings_pages() {
        for (g in Group.entries) shot("settings-${g.name.lowercase()}", MainActivity::class.java, main("settings")) { openGroup(g) }
    }

    /** The long pages in one picture each. */
    @Test
    @Config(sdk = [34], qualifiers = "w412dp-h2700dp-xhdpi")
    fun settings_pages_whole() {
        for (g in listOf(Group.Clipboard, Group.Audio)) shot("settings-${g.name.lowercase()}-whole", MainActivity::class.java, main("settings")) { openGroup(g) }
    }

    @Test
    fun settings_search_and_dialogs() {
        shot("settings-search", MainActivity::class.java, main("settings")) { compose.onNodeWithText("Search settings").performTextInput("clip") }
        val pc = { name: String -> openGroup(Group.Connection); settle(); tap(name); await { shows("Rename") } }
        shot("pc-page", MainActivity::class.java, main("settings")) { pc("Laptop") }
        shot("pc-answer", MainActivity::class.java, main("settings")) { pc("Studio PC"); settle(); tap("See the screen"); await { shows("Never") } }
        shot("pc-rename", MainActivity::class.java, main("settings")) { pc("Laptop"); settle(); tap("Rename") }
        shot("pc-remove", MainActivity::class.java, main("settings")) { pc("Laptop"); settle(); tap("Remove") }
        shot("settings-found", MainActivity::class.java, main("settings")) {
            compose.onNodeWithText("Search settings").performTextInput("screenshots"); settle(); tapNamed("Send new screenshots to PC. "); await { shows("Pictures") }
        }
    }

    @Test
    fun questions_from_a_pc() {
        shot("ask-screen", ScreenConsentActivity::class.java, asks(ScreenConsentActivity::class.java))
        shot("ask-camera", CameraConsentActivity::class.java, asks(CameraConsentActivity::class.java))
        shot("ask-control", ControlRequestActivity::class.java, asks(ControlRequestActivity::class.java))
        shot("ask-audio", AudioConsentActivity::class.java, asks(AudioConsentActivity::class.java))
        shot("ask-microphone", AudioConsentActivity::class.java, asks(AudioConsentActivity::class.java).putExtra("source", 1))
    }

    @Test
    fun sharing_from_another_app() {
        val text = Intent(app, ShareActivity::class.java).setAction(Intent.ACTION_SEND).setType("text/plain")
            .putExtra(Intent.EXTRA_TEXT, "Meeting moved to 15:30, room 2")
        shot("share-text", ShareActivity::class.java, text)
        shot("share-pick", ShareActivity::class.java, text) { tap("Change PC"); await { shows("Laptop") } }
        shot("share-selection", ProcessTextActivity::class.java, Intent(app, ProcessTextActivity::class.java).putExtra(Intent.EXTRA_PROCESS_TEXT, "Meeting moved to 15:30"))
        shot("pick-default", ChoosePcActivity::class.java)
    }

    @Test
    fun scanner_panel_and_touchpad() {
        shot("scan-explain", ScanActivity::class.java)
        shot("quick-panel", QuickPanelActivity::class.java)
        shot("touchpad", TouchpadActivity::class.java)
        shot("remote", MainActivity::class.java, main("remote"))
        Bridge.running.value = false
        shot("quick-panel-off", QuickPanelActivity::class.java)
        shot("remote-off", MainActivity::class.java, main("remote"))
    }

    @Test
    fun pairing() {
        Bridge.sas.value = "482913"
        shot("pair-code", MainActivity::class.java, main())
        Bridge.sas.value = null
        PairingFlow.phase.value = PairPhase.Joining(android.os.SystemClock.elapsedRealtime())
        shot("pair-joining", MainActivity::class.java, main())
        PairingFlow.phase.value = PairPhase.Confirming
        shot("pair-confirm", MainActivity::class.java, main())
        PairingFlow.phase.value = PairPhase.Failed("The code has expired. On your PC, choose Pair a phone again.")
        shot("pair-failed", MainActivity::class.java, main())
    }

    @Test
    fun history_with_rows() {
        Timeline.init(app)
        Timeline.add(TlEntry(TlKind.File, TlDir.ToPhone, "Studio PC", at - 90_000_000, "Budget 2026.xlsx", 88_000))
        Timeline.add(TlEntry(TlKind.Link, TlDir.ToPhone, "Laptop", at - 86_000_000, "https://example.com/trains"))
        Timeline.add(TlEntry(TlKind.File, TlDir.ToPhone, "Studio PC", at - 3_600_000, "Invoice-October.pdf", 340_000))
        Timeline.add(TlEntry(TlKind.ClipText, TlDir.ToPc, "Studio PC", at - 600_000, chars = 14))
        Timeline.add(TlEntry(TlKind.ClipImage, TlDir.ToPhone, "Studio PC", at - 500_000))
        Timeline.add(TlEntry(TlKind.File, TlDir.ToPc, "Studio PC", at - 60_000, "IMG_2041.jpg", 2_100_000))
        shot("history", MainActivity::class.java, main("timeline"))
        shot("history-menu", MainActivity::class.java, main("timeline")) { tapNamed("Actions for IMG_2041.jpg"); await { shows("Details") } }
        shot("history-details", MainActivity::class.java, main("timeline")) { tap("IMG_2041.jpg, 2.1 MB"); await { shows("Close") } }
        shot("history-more", MainActivity::class.java, main("timeline")) { compose.onNodeWithContentDescription("More").performClick(); await { shows("Clear history") } }
        shot("history-clear", MainActivity::class.java, main("timeline")) { compose.onNodeWithContentDescription("More").performClick(); tap("Clear history") }
    }

    @Test
    fun just_paired() {
        PairingFlow.added.value = LAPTOP
        shot("pair-share", MainActivity::class.java, main())
        PairingFlow.added.value = null
    }

    private companion object {
        val PC = "a".repeat(64)
        val LAPTOP = "b".repeat(64)
    }
}
