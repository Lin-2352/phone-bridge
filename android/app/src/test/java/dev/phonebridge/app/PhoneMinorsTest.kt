package dev.phonebridge.app

import dev.phonebridge.app.audio.mutesAgain
import dev.phonebridge.app.audio.staleHoldGoesBack
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.pb_ffi.PbEvent

class PhoneMinorsTest {
    /** "X wants to share your screen" appeared after Relay had been turned off, and Allow did nothing. */
    @Test fun a_stopping_relay_asks_nothing_new() {
        assertTrue(dropsWhileStopping(PbEvent.ScreenRequest(1uL, "PC", "id-pc", 1920u, false, false, byteArrayOf(0), false)))
        assertTrue(dropsWhileStopping(PbEvent.CameraRequest(2uL, "PC", "id-pc", 0u, 1920u, 1080u, byteArrayOf(0), false)))
        assertTrue(dropsWhileStopping(PbEvent.AudioRequest(3uL, "PC", "id-pc", 0u, 48000u, 2u, false)))
        assertTrue(dropsWhileStopping(PbEvent.ControlRequest(4uL, "PC", "id-pc")))
        assertFalse("a file that already arrived is still saved", dropsWhileStopping(PbEvent.FileReceived("PC", "id-pc", "/tmp/a", "a.mkv", 1uL)))
    }

    /** The gate was turned on while the notification was up: its Allow button still answered without the unlock. */
    @Test fun a_notification_button_never_answers_past_the_gate() {
        assertFalse(actionMayAnswer(accept = true, gateOn = true))
        assertTrue("saying no needs no unlock", actionMayAnswer(accept = false, gateOn = true))
        assertTrue(actionMayAnswer(accept = true, gateOn = false))
    }

    /** After a crash, a volume the person had set since was raised to the level saved before the share. */
    @Test fun a_volume_set_since_a_crash_is_left_alone() {
        assertTrue("as Relay left it", staleHoldGoesBack(wasMuted = true, indexAfterUnmute = 1, held = 1))
        assertFalse("the keys unmuted it", staleHoldGoesBack(wasMuted = false, indexAfterUnmute = 1, held = 1))
        assertFalse("moved while muted", staleHoldGoesBack(wasMuted = true, indexAfterUnmute = 4, held = 1))
    }

    /** Relay killed during sound sharing with the phone's own bar at the PC's level: the phone stayed that loud. */
    @Test fun the_step_relay_set_last_is_walked_back() {
        assertTrue(staleHoldGoesBack(wasMuted = false, indexAfterUnmute = 12, held = 1, lastSet = 12))
        assertFalse("muted since, keeping the step: the mute is theirs", staleHoldGoesBack(wasMuted = true, indexAfterUnmute = 12, held = 1, lastSet = 12))
        assertFalse("set since by someone else", staleHoldGoesBack(wasMuted = false, indexAfterUnmute = 9, held = 1, lastSet = 12))
    }

    /** The unmute was only to read the step: a stream left alone stays muted, or the phone gets louder than they chose. */
    @Test fun a_volume_left_alone_keeps_its_mute() {
        assertTrue(mutesAgain(wasMuted = true, walkedBack = false))
        assertFalse(mutesAgain(wasMuted = false, walkedBack = false))
        assertFalse(mutesAgain(wasMuted = true, walkedBack = true))
    }

    /** With the link down the camera notice still read as if the PC were getting video. */
    @Test fun the_camera_notice_says_when_it_is_reconnecting() {
        assertEquals("Camera in use by ROG", cameraShareTitle("ROG", reconnecting = false))
        assertEquals("Reconnecting the camera to ROG", cameraShareTitle("ROG", reconnecting = true))
    }

    /** A scheduled dark mode or an unfolded screen rebuilt the question: audio was declined, the camera asked again. */
    @Test fun a_theme_change_or_unfold_does_not_recreate_a_consent_window() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        for (name in listOf("ControlRequestActivity", "ScreenConsentActivity", "AudioConsentActivity", "CameraConsentActivity")) {
            val tag = Regex("<activity[^>]*android:name=\"\\.$name\"[^>]*>").find(manifest)?.value ?: error("$name not in the manifest")
            val handled = Regex("android:configChanges=\"([^\"]*)\"").find(tag)?.groupValues?.get(1).orEmpty().split("|")
            for (c in listOf("uiMode", "smallestScreenSize", "density")) assertTrue("$name recreates on $c", c in handled)
        }
    }

    /** A notification could wait on a sleeping CPU: the lock is held before the send is queued, as for a link close. */
    @Test fun a_wake_lock_is_taken_before_a_notification_is_queued() {
        val src = File("src/main/java/dev/phonebridge/app/NotifyListener.kt").readText()
        val posted = src.substringAfter("val update = live.put(").substringBefore("fun withdrawBlocked()")
        val lock = posted.indexOf("acquire(3_000L)")
        assertTrue("no lock", lock >= 0 && "PARTIAL_WAKE_LOCK" in posted)
        assertTrue("taken before the send is queued", lock < posted.indexOf("bg.execute"))
    }

    /** Whatever else recreates it (language, text size) must not answer for the person. */
    @Test fun a_recreated_audio_question_is_not_declined() {
        val src = File("src/main/java/dev/phonebridge/app/AudioConsentActivity.kt").readText()
        assertTrue(src.substringAfter("override fun onDestroy()").substringBefore("companion object").contains("declineOnClose("))
    }
}
