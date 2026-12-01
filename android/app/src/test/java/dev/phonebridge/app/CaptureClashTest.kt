package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * Audit e1 (2026-12-01): Android lets an app hold one capture grant; taking a second ends the first
 * (AOSP android13-release MediaProjectionManagerService.startProjectionLocked stops the existing grant). A screen
 * share and a phone-audio share therefore ended each other, each reporting a false reason.
 */
class CaptureClashTest {
    @Test fun phone_audio_is_refused_while_the_screen_is_shared() {
        assertNotNull(captureClash(Capture.PhoneAudio, screenLive = true, audioCapturing = false))
        assertNull(captureClash(Capture.PhoneAudio, screenLive = false, audioCapturing = false))
    }

    @Test fun the_screen_is_refused_while_phone_audio_is_captured() {
        assertNotNull(captureClash(Capture.Screen, screenLive = false, audioCapturing = true))
        assertNull(captureClash(Capture.Screen, screenLive = false, audioCapturing = false))
    }

    @Test fun the_reason_says_what_to_stop() {
        assertEquals(true, captureClash(Capture.PhoneAudio, true, false)!!.contains("Stop the screen share"))
        assertEquals(true, captureClash(Capture.Screen, false, true)!!.contains("Stop phone audio"))
    }
}
