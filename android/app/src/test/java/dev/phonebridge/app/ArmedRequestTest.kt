package dev.phonebridge.app

import android.Manifest
import android.app.Activity
import android.app.KeyguardManager
import android.content.Intent
import android.os.Looper
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.tapAnswers
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** A request the person's own tap asked for (`armed`) skips Relay's question and nothing else. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ArmedRequestTest {
    private val app = RuntimeEnvironment.getApplication()
    private val keyguard get() = shadowOf(app.getSystemService(KeyguardManager::class.java))
    private val answers = ArrayList<String>()

    @Before fun a_paired_pc() {
        shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("pc", "Desk PC", "f1"))
            override fun answerScreen(id: ULong, accept: uniffi.pb_ffi.PbScreenAccept?): uniffi.pb_ffi.PbScreen? { answers += "screen"; return null }
            override fun answerCamera(id: ULong, accept: uniffi.pb_ffi.PbCameraAccept?): uniffi.pb_ffi.PbScreen? { answers += "camera"; return null }
        }
        Prefs(app).unlockGate = false
    }

    @After fun off() { Bridge.node = null }

    private fun <A : Activity> open(c: Class<A>, armed: Boolean): A {
        val a = Robolectric.buildActivity(
            c, Intent(app, c).putExtra("id", 7L).putExtra("peer", "Desk PC").putExtra("peerId", "pc")
                .putExtra("at", android.os.SystemClock.elapsedRealtime()).putExtra("armed", armed),
        ).setup().get()
        shadowOf(Looper.getMainLooper()).idle()
        return a
    }

    private fun androidAsks(a: Activity) = shadowOf(a).nextStartedActivityForResult

    @Test fun never_beats_a_tap_and_a_locked_phone_asks() {
        assertTrue(tapAnswers(Allow.Ask, keyguardLocked = false, armed = true))
        assertFalse(tapAnswers(Allow.Never, keyguardLocked = false, armed = true))
        assertFalse(tapAnswers(Allow.Ask, keyguardLocked = true, armed = true))
        assertFalse(tapAnswers(Allow.Ask, keyguardLocked = false, armed = false))
    }

    @Test fun an_armed_screen_request_goes_straight_to_androids_prompt() {
        assertNotNull(androidAsks(open(ScreenConsentActivity::class.java, armed = true)))
        assertEquals("nothing is stored", Allow.Ask, Prefs(app).pcAllow("pc", ConsentKind.Screen))
    }

    @Test fun a_screen_request_nobody_tapped_for_asks() =
        assertNull(androidAsks(open(ScreenConsentActivity::class.java, armed = false)))

    @Test fun a_locked_phone_asks_even_when_armed() {
        keyguard.setKeyguardLocked(true)
        assertNull(androidAsks(open(ScreenConsentActivity::class.java, armed = true)))
        assertNull(shadowOf(open(CameraConsentActivity::class.java, armed = true)).lastRequestedPermission)
    }

    @Test fun the_unlock_gate_stays() {
        Prefs(app).unlockGate = true
        keyguard.setIsDeviceSecure(true)
        dev.phonebridge.app.security.GateState.grace.reset()
        assertNull(androidAsks(open(ScreenConsentActivity::class.java, armed = true)))
        assertEquals(emptyList<String>(), answers)
        // Robolectric never answers the unlock prompt: free the one-prompt guard, which outlives this test.
        dev.phonebridge.app.security.GateState.onePrompt.end()
        // Unlocked a moment ago: the same request goes on.
        dev.phonebridge.app.security.GateState.grace.passed()
        assertNotNull(androidAsks(open(ScreenConsentActivity::class.java, armed = true)))
        dev.phonebridge.app.security.GateState.grace.reset()
    }

    @Test fun an_armed_camera_request_still_needs_androids_permission() {
        assertNotNull(shadowOf(open(CameraConsentActivity::class.java, armed = true)).lastRequestedPermission)
        assertNull(shadowOf(open(CameraConsentActivity::class.java, armed = false)).lastRequestedPermission)
    }

    @Test fun an_armed_phone_audio_request_still_gets_androids_prompt() {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        assertNotNull(androidAsks(open(AudioConsentActivity::class.java, armed = true)))
        assertNull(androidAsks(open(AudioConsentActivity::class.java, armed = false)))
    }

    @Test fun the_window_hears_of_the_tap_only_while_the_phone_is_unlocked() {
        val service = Robolectric.buildService(PbService::class.java).get()
        fun armedExtra(id: ULong): Boolean {
            service.handle(PbEvent.ScreenRequest(id, "Desk PC", "pc", 1920u, true, false, byteArrayOf(3), false, armed = true), 0)
            return shadowOf(app).nextStartedActivity.getBooleanExtra("armed", false)
        }
        assertTrue(armedExtra(1u))
        keyguard.setKeyguardLocked(true)
        assertFalse(armedExtra(2u))
    }
}
