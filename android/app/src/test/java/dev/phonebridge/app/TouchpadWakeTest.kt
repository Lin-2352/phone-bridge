package dev.phonebridge.app

import android.app.Application
import android.os.Looper
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.ui.remote.TouchpadPad
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbInput
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/**
 * The touchpad opened from a shortcut while Android has the service stopped starts it, and says so; the screen is
 * held on only while the touchpad really controls a PC.
 */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class TouchpadWakeTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private lateinit var view: View

    @Before
    fun relay_is_on_but_its_service_is_not() {
        Prefs(app).enabled = true
        Bridge.node = null
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.startingSince = 0L
    }

    @After
    fun forget() {
        Bridge.node = null
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.startingSince = 0L
        Bridge.pcsChanged(app)
    }

    private fun paired(start: () -> PbInput) {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("aa".repeat(32), "Studio PC", "4f2a 91c0"))
            override fun peerChanged(peerId: String) = false
            override suspend fun startInput(peerId: String): PbInput = start()
        }
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.pcsChanged(app)
    }

    private fun pad() = compose.setContent {
        view = LocalView.current
        TouchpadPad("Touchpad")
    }

    private fun shows(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun await(what: String, there: () -> Boolean) {
        repeat(80) {
            shadowOf(Looper.getMainLooper()).idle()
            if (there()) return
            Thread.sleep(25)
        }
        throw AssertionError("never happened: $what")
    }

    @Test
    fun a_stopped_service_is_started_and_not_called_off() {
        pad()
        compose.waitForIdle()
        assertFalse("Relay is on: the pad must not say it is off", shows("is off"))
        assertEquals(PbService::class.java.name, shadowOf(app).nextStartedService?.component?.className)
        assertTrue("and every screen reads Starting, not off", Bridge.shownOn())
    }

    @Test
    fun the_screen_stays_on_while_it_controls_a_pc() {
        paired { object : PbInput(NoHandle) { override fun stop() {} } }
        pad()
        await("connected") { shows("Studio PC") && view.keepScreenOn }
    }

    @Test
    fun the_screen_may_sleep_when_there_is_no_connection() {
        paired { throw PbException.Failed("could not be reached") }
        pad()
        await("the failure") { shows("Retry") }
        assertFalse(view.keepScreenOn)
    }
}
