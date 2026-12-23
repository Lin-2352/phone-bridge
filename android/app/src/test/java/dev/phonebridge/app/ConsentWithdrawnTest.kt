package dev.phonebridge.app

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowToast
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** The PC gives up while Android's own prompt covers Relay's window: the person is told, and nothing starts or is stored. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ConsentWithdrawnTest {
    private val app = RuntimeEnvironment.getApplication()
    private val answers = ArrayList<String>()

    @Before fun a_pc_that_may_always() {
        shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("pc", "Studio", "f1"))
            override fun answerScreen(id: ULong, accept: uniffi.pb_ffi.PbScreenAccept?): uniffi.pb_ffi.PbScreen? { answers += "screen"; return null }
            override fun answerCamera(id: ULong, accept: uniffi.pb_ffi.PbCameraAccept?): uniffi.pb_ffi.PbScreen? { answers += "camera"; return null }
        }
        // Allowed before: Relay's own question is skipped, so Android's prompt is up at once.
        for (k in listOf(ConsentKind.Camera, ConsentKind.Screen)) Prefs(app).setPcAllow("pc", k, Allow.Always)
    }

    @After fun off() { Bridge.node = null }

    private fun <A : Activity> asked(c: Class<A>): ActivityController<A> = Robolectric.buildActivity(
        c, Intent(app, c).putExtra("id", 7L).putExtra("peer", "Studio").putExtra("peerId", "pc").putExtra("at", android.os.SystemClock.elapsedRealtime()),
    ).setup()

    private fun gone(a: Activity) {
        shadowOf(android.os.Looper.getMainLooper()).idle()
        assertTrue("the window is closed", a.isFinishing)
        assertEquals("Studio cancelled the request", ShadowToast.getTextOfLatestToast())
        assertEquals("the PC is not answered: it has gone", emptyList<String>(), answers)
    }

    @Test fun the_camera_request_ends_under_androids_prompt() {
        val a = asked(CameraConsentActivity::class.java).get()
        assertFalse(a.isFinishing)
        CameraConsentActivity.withdrawn(7u)
        gone(a)
        // The prompt is still answered with yes: too late to start anything.
        a.onRequestPermissionsResult(shadowOf(a).lastRequestedPermission.requestCode, arrayOf(Manifest.permission.CAMERA), intArrayOf(PackageManager.PERMISSION_GRANTED))
        assertEquals(emptyList<String>(), answers)
    }

    @Test fun the_sound_request_ends_under_androids_prompt() {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        Prefs(app).setPcAllow("pc", ConsentKind.Audio, Allow.Always)
        val a = asked(AudioConsentActivity::class.java).get()
        shadowOf(a).nextStartedActivityForResult.let { assertTrue("Android's prompt is up", it != null) }
        assertFalse(a.isFinishing)
        AudioConsentActivity.closeFor(7u)
        gone(a)
    }

    @Test fun the_screen_request_ends_under_androids_prompt() {
        val a = asked(ScreenConsentActivity::class.java).get()
        val prompt = shadowOf(a).nextStartedActivityForResult
        assertFalse(a.isFinishing)
        ScreenConsentActivity.withdrawn(7u)
        gone(a)
        shadowOf(a).receiveResult(prompt.intent, Activity.RESULT_OK, Intent())
        assertEquals(emptyList<String>(), answers)
    }
}
