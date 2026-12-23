package dev.phonebridge.app

import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.os.Handler
import android.view.Surface
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadow.api.Shadow
import org.robolectric.shadows.ShadowCameraCharacteristics
import org.robolectric.shadows.ShadowCameraManager
import org.robolectric.util.ReflectionHelpers

/** Something that answers late, after it was stopped or replaced, changes nothing. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class LateAnswersTest {
    private val app = RuntimeEnvironment.getApplication()

    @After fun clean() {
        PbService.instance = null
        Bridge.running.value = false
    }

    /** Between the Stop and the service's end, a late event asked for a redraw by starting the service: Relay came back. */
    @Test fun a_late_redraw_does_not_start_relay_again() {
        PbService.instance = Robolectric.buildService(PbService::class.java).get()
        Bridge.running.value = true
        Prefs(app).enabled = false
        PbService.refresh()
        kotlinx.coroutines.runBlocking { kotlinx.coroutines.delay(300) }
        assertNull(shadowOf(app).nextStartedService)
    }

    /** Two quick lens switches: the first camera opens after the second was asked for, and must not stay on. */
    @Test fun only_the_lens_asked_for_last_stays_open() {
        val manager = app.getSystemService(CameraManager::class.java)
        val cams = shadowOf(manager)
        for ((id, facing) in listOf("0" to CameraCharacteristics.LENS_FACING_BACK, "1" to CameraCharacteristics.LENS_FACING_FRONT)) {
            val ch = ShadowCameraCharacteristics.newCameraCharacteristics()
            shadowOf(ch).set(CameraCharacteristics.LENS_FACING, facing)
            shadowOf(ch).set(CameraCharacteristics.SENSOR_ORIENTATION, 90)
            cams.addCamera(id, ch)
        }
        shadowOf(app).grantPermissions(android.Manifest.permission.CAMERA)
        val c = CameraCapture(app, CameraAsk(1u, "Studio", 0, 1920, 1080, listOf(1)))
        ReflectionHelpers.setField(c, "inputSurface", Surface(SurfaceTexture(0)))
        val handler = ReflectionHelpers.getField<Handler>(c, "handler")
        // Both asked for before either has opened.
        handler.post {
            ReflectionHelpers.callInstanceMethod<Any>(c, "openCamera", ReflectionHelpers.ClassParameter.from(Int::class.java, 0))
            ReflectionHelpers.callInstanceMethod<Any>(c, "closeCamera")
            ReflectionHelpers.setField(c, "lens", 1)
            ReflectionHelpers.callInstanceMethod<Any>(c, "openCamera", ReflectionHelpers.ClassParameter.from(Int::class.java, 0))
        }
        shadowOf(handler.looper).idle()
        assertEquals("1", ReflectionHelpers.getField<CameraDevice?>(c, "device")?.id)
        val open = ReflectionHelpers.getStaticField<Set<CameraDevice>>(ShadowCameraManager::class.java, "createdCameras")
            .filterNot { ReflectionHelpers.getField(Shadow.extract<Any>(it), "closed") }
        assertEquals(listOf("1"), open.map { it.id })
    }
}
