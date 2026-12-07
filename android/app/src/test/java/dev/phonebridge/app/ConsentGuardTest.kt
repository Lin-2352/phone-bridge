package dev.phonebridge.app

import android.view.MotionEvent
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class ConsentGuardTest {
    @Before fun clear() = ConsentGuard.clearForTest()

    /** The camera window stays after its answer: screen off and on again must not pause the PC's input anew. */
    @Test fun anAnsweredPromptNeverPausesInputAgain() {
        val owner = object : androidx.lifecycle.LifecycleOwner {
            override val lifecycle: androidx.lifecycle.Lifecycle get() = error("unused")
        }
        val prompt = ConsentGuard.Prompt("camera") { 2L }
        ConsentGuard.begin("camera", 0)
        prompt.answered()
        assertFalse(ConsentGuard.active(1))
        prompt.onStop(owner)
        prompt.onStart(owner)
        assertFalse(ConsentGuard.active(2))
    }

    @Test fun guardIsActiveUntilEveryPromptEnds() {
        ConsentGuard.begin("control", 0)
        ConsentGuard.begin("capture", 1)
        assertTrue(ConsentGuard.active(2))
        ConsentGuard.end("control")
        assertTrue("a second prompt is still up", ConsentGuard.active(3))
        ConsentGuard.end("capture")
        assertFalse(ConsentGuard.active(4))
    }

    /** A prompt killed without reporting back must not pause remote input forever. */
    @Test fun guardExpiresAfter120s() {
        ConsentGuard.begin("control", 0)
        assertTrue(ConsentGuard.active(119_999))
        assertFalse(ConsentGuard.active(120_000))
    }

    /** AND-2: below Android 12 a screen dimmer cannot be hidden; a covered tap may still say no. */
    @Test fun a_covered_cancel_still_cancels_before_android_12() {
        assertTrue(honoursCoveredTap(TapKind.Safe, 29))
        assertTrue(honoursCoveredTap(TapKind.Safe, 30))
    }

    @Test fun a_covered_send_never_sends() {
        for (sdk in listOf(29, 30, 31, 34, 36)) assertFalse("sdk $sdk", honoursCoveredTap(TapKind.Grant, sdk))
    }

    /** From Android 12 Relay's windows hide other apps' overlays: a covered tap is dropped, whatever it would do. */
    @Test fun android_12_and_later_drop_covered_taps_as_today() {
        for (sdk in listOf(31, 32, 34, 36)) assertFalse("sdk $sdk", honoursCoveredTap(TapKind.Safe, sdk))
    }

    @Test fun obscuredFlagsAreDetected() {
        assertTrue(isObscured(MotionEvent.FLAG_WINDOW_IS_OBSCURED))
        assertTrue(isObscured(MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED))
        assertFalse(isObscured(0))
    }
}
