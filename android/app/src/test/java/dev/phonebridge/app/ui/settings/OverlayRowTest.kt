package dev.phonebridge.app.ui.settings

import android.app.Application
import android.os.Looper
import android.provider.Settings
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.MainActivity
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.TouchWatch
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.RelayTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowSettings

/** Coming back from Android's "Display over other apps" page, the row that sent you there says what you did. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class OverlayRowTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun the_row_reads_the_permission_again_on_return() {
        ShadowSettings.setCanDrawOverlays(false)
        val resumed = mutableIntStateOf(0)
        compose.setContent {
            CompositionLocalProvider(LocalResumeCount provides resumed.intValue) { RelayTheme { AudioToPc() } }
        }
        // Whatever the capture permission reads, this is how the row starts while the other one is missing.
        fun asks() = compose.onAllNodesWithText("Tap to allow Display over other apps", substring = true, useUnmergedTree = true)
        asks().assertCountEquals(1)
        ShadowSettings.setCanDrawOverlays(true)
        compose.runOnUiThread { resumed.intValue++ }
        compose.waitForIdle()
        asks().assertCountEquals(0)
    }

    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    /** A paired PC that shares the clipboard, with "Send copies right away" already on. */
    private fun copiesRightAway() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("a".repeat(64), "Studio PC", "4f2a 91c0"))
            override fun peerChanged(peerId: String) = false
            override fun setClipboardPeers(peerIds: List<String>) = Unit
            override fun setClipboardSync(on: Boolean) = Unit
            override fun setNotifyPeers(peerIds: List<String>) = Unit
            override fun setAutoAcceptPeers(peerIds: List<String>) = Unit
        }
        Bridge.pcsChanged(app)
        Prefs(app).apply { clipboardSync = true; clipboardTouchPush = true }
    }

    @After
    fun forget() {
        Bridge.node = null
        Bridge.pcsChanged(app)
    }

    /** P5: on without the permission does nothing, so the row says so and turning it on asks. */
    @Test
    fun copies_right_away_asks_for_the_permission_at_the_switch() {
        copiesRightAway()
        ShadowSettings.setCanDrawOverlays(false)
        val resumed = mutableIntStateOf(0)
        compose.setContent {
            CompositionLocalProvider(LocalResumeCount provides resumed.intValue) { RelayTheme { androidx.compose.foundation.layout.Column { ClipboardPage { _, _, _ -> } } } }
        }
        fun needs() = compose.onAllNodesWithText("Needs Display over other apps", substring = true, useUnmergedTree = true)
        needs().assertCountEquals(1)
        compose.onNodeWithText("Send copies right away").performClick() // off
        compose.onNodeWithText("Send copies right away").performClick() // on: asks
        compose.waitForIdle()
        val started = generateSequence { shadowOf(app).nextStartedActivity }.map { it.action }.toList()
        assertEquals(started.toString(), Settings.ACTION_MANAGE_OVERLAY_PERMISSION, started.lastOrNull())
        ShadowSettings.setCanDrawOverlays(true)
        compose.runOnUiThread { resumed.intValue++ }
        compose.waitForIdle()
        needs().assertCountEquals(0)
    }

    /** P5: back from Android's page, the touch window goes up without a visit to the switch. */
    @Test
    fun coming_back_to_relay_puts_the_touch_window_up() {
        copiesRightAway()
        ShadowSettings.setCanDrawOverlays(false)
        fun window() = TouchWatch::class.java.getDeclaredField("view").apply { isAccessible = true }.get(TouchWatch)
        val a = Robolectric.buildActivity(MainActivity::class.java).setup()
        shadowOf(Looper.getMainLooper()).idle()
        assertNull(window())
        ShadowSettings.setCanDrawOverlays(true)
        a.pause().resume()
        shadowOf(Looper.getMainLooper()).idle()
        assertNotNull(window())
        TouchWatch.stop(app)
        shadowOf(Looper.getMainLooper()).idle()
        a.pause().stop().destroy()
    }

    /** P9: the log folder and the app names are read away from the drawing thread. */
    @Test
    fun log_size_and_app_names_are_not_read_on_the_main_thread() {
        val (stats, label) = logStats to appLabel
        val onMain = java.util.concurrent.atomic.AtomicInteger()
        fun count() { if (Looper.myLooper() == Looper.getMainLooper()) onMain.incrementAndGet() }
        logStats = { count(); 2_000L to 3 }
        appLabel = { _, pkg -> count(); "Chat $pkg" }
        try {
            var rows: List<AppRow>? = null
            compose.setContent {
                RelayTheme { androidx.compose.foundation.layout.Column { LogRows { _, _, _ -> }; rows = rememberAppRows(listOf("a.b")) } }
            }
            compose.waitUntil(5_000) { compose.onAllNodesWithText("in 3 days", substring = true).fetchSemanticsNodes().isNotEmpty() }
            compose.waitUntil(5_000) { rows?.singleOrNull()?.label == "Chat a.b" }
            assertEquals(0, onMain.get())
        } finally {
            logStats = stats
            appLabel = label
        }
    }
}
