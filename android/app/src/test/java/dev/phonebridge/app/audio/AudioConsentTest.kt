package dev.phonebridge.app.audio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioConsentTest {
    @Test
    fun a_stop_from_the_pc_is_never_rewritten_by_the_capture_ending_with_it() {
        // The PC pressed Stop and the capture then died with the link: still the PC's stop, and silent.
        assertEquals(EndCause.PEER_STOPPED, resolveEnd(EndCause.PEER_STOPPED, EndCause.SOURCE_ENDED))
        assertEquals(EndCause.PEER_STOPPED, resolveEnd(EndCause.PEER_STOPPED, null))
        assertEquals(null, endNotice(resolveEnd(EndCause.PEER_STOPPED, EndCause.SOURCE_ENDED), AudioDirection.PHONE_TO_PC))
        // Our own capture ended: the stop we then sent is not the user's, the reason stays.
        assertEquals(EndCause.SOURCE_ENDED, resolveEnd(EndCause.LOCAL_STOP, EndCause.SOURCE_ENDED))
        assertEquals(EndCause.LOCAL_STOP, resolveEnd(EndCause.LOCAL_STOP, null))
        assertEquals(EndCause.LINK_LOST, resolveEnd(EndCause.LINK_LOST, null))
    }

    /** G6: phone audio offers the same three answers as every other question; the microphone asks every time. */
    @Test fun playback_offers_always_the_microphone_does_not() {
        assertTrue(audioOffersAlways(AudioSource.PLAYBACK, peerKnown = true))
        assertFalse("an unknown PC cannot be remembered", audioOffersAlways(AudioSource.PLAYBACK, peerKnown = false))
        assertFalse(audioOffersAlways(AudioSource.MICROPHONE, peerKnown = true))
    }

    /** e9: a failed write to the audio output ends PC audio through the normal end path, never silently. */
    @Test fun a_failed_write_while_playing_ends_the_share() {
        assertTrue(playerWriteEnds(written = -1, stillRunning = true))
        assertFalse("a write that worked", playerWriteEnds(written = 1920, stillRunning = true))
        assertFalse("the write that a Stop interrupted", playerWriteEnds(written = -1, stillRunning = false))
    }

    private val relay = ConsentStep.RELAY_DIALOG
    private val record = ConsentStep.RECORD_AUDIO
    private val projection = ConsentStep.PROJECTION

    @Test fun playbackAsksRelayThenPermissionThenTheSystemDialog() {
        assertEquals(listOf(relay, record, projection), consentSteps(AudioSource.PLAYBACK, false, false))
    }

    @Test fun playbackSkipsOnlyRelaysOwnDialogNeverTheProjectionDialog() {
        assertEquals(listOf(projection), consentSteps(AudioSource.PLAYBACK, true, true))
        assertEquals(listOf(record, projection), consentSteps(AudioSource.PLAYBACK, true, false))
    }

    @Test fun playbackWithPermissionHeldDoesNotAskForItAgain() {
        assertEquals(listOf(relay, projection), consentSteps(AudioSource.PLAYBACK, false, true))
    }

    @Test fun microphoneIsAskedEveryTimeWhateverTheSkipSetting() {
        assertEquals(listOf(relay, record), consentSteps(AudioSource.MICROPHONE, false, false))
        assertEquals(listOf(relay, record), consentSteps(AudioSource.MICROPHONE, true, false))
        assertEquals(listOf(relay), consentSteps(AudioSource.MICROPHONE, true, true))
        assertEquals(listOf(relay), consentSteps(AudioSource.MICROPHONE, false, true))
    }

    @Test fun microphoneNeverNeedsTheProjectionDialog() {
        for (skip in listOf(true, false)) for (has in listOf(true, false)) {
            assertFalse(projection in consentSteps(AudioSource.MICROPHONE, skip, has))
            assertTrue(relay in consentSteps(AudioSource.MICROPHONE, skip, has))
        }
    }

    /**
     * One audio share at a time (ruling R12, 2026-12-01): with both on, "Silence this phone" mutes Relay's own player
     * for PC audio while the notification says it plays, and the PC sends the phone's sound back to it.
     */
    @Test fun oneAudioShareAtATime() {
        val s = AudioSessions()
        assertTrue(s.tryBegin(AudioDirection.PHONE_TO_PC))
        assertFalse(s.tryBegin(AudioDirection.PHONE_TO_PC))
        assertFalse("the other direction waits", s.tryBegin(AudioDirection.PC_TO_PHONE))
        assertTrue(s.isActive(AudioDirection.PHONE_TO_PC))
        assertFalse(s.isActive(AudioDirection.PC_TO_PHONE))
        s.end(AudioDirection.PHONE_TO_PC)
        assertTrue("free once the other ended", s.tryBegin(AudioDirection.PC_TO_PHONE))
        assertFalse(s.tryBegin(AudioDirection.PHONE_TO_PC))
    }

    @Test fun endingAnIdleDirectionIsHarmless() {
        val s = AudioSessions()
        s.end(AudioDirection.PC_TO_PHONE)
        assertFalse(s.isActive(AudioDirection.PC_TO_PHONE))
    }

    @Test fun directionsMapToTheWireNumbers() {
        assertEquals(AudioDirection.PHONE_TO_PC, AudioDirection.fromWire(0))
        assertEquals(AudioDirection.PC_TO_PHONE, AudioDirection.fromWire(1))
        assertNull(AudioDirection.fromWire(2))
    }

    @Test fun stoppingOnPurposeOrFromThePcIsSilent() {
        for (d in AudioDirection.entries) {
            assertNull(endNotice(EndCause.LOCAL_STOP, d))
            assertNull(endNotice(EndCause.PEER_STOPPED, d))
        }
    }

    @Test fun failuresTellTheUserWhatHappenedAndWhatToDo() {
        for (c in listOf(EndCause.LINK_LOST, EndCause.VIOLATION, EndCause.WRITE_FAILED, EndCause.SOURCE_ENDED)) {
            for (d in AudioDirection.entries) {
                val t = endNotice(c, d)
                assertTrue("$c $d", t != null && t.length > 20)
            }
        }
        assertTrue(endNotice(EndCause.LINK_LOST, AudioDirection.PHONE_TO_PC)!!.contains("ask again"))
    }

    @Test fun everyRefusalReasonHasADistinctUserMessage() {
        val texts = AudioReason.entries.map { refusalNotice(it, AudioSource.PLAYBACK) }
        assertEquals(texts.size, texts.toSet().size)
        assertTrue(refusalNotice(AudioReason.NO_PERMISSION, AudioSource.MICROPHONE).contains("microphone", ignoreCase = true))
        assertTrue(refusalNotice(AudioReason.NO_PERMISSION, AudioSource.MICROPHONE).contains("Settings"))
        assertTrue(refusalNotice(AudioReason.APP_BLOCKS_CAPTURE, AudioSource.PLAYBACK).contains("another app"))
        assertTrue(refusalNotice(AudioReason.BUSY, AudioSource.PLAYBACK).contains("Stop"))
        assertTrue(refusalNotice(AudioReason.UNAVAILABLE, AudioSource.PLAYBACK).contains("Android 10"))
    }

    /** Busy also means "the screen is shared": the notice must not claim it is the audio. */
    @Test fun a_busy_refusal_names_no_wrong_reason() {
        for (source in AudioSource.entries) {
            assertEquals("This phone is already sharing its screen or sound. Stop that first", refusalNotice(AudioReason.BUSY, source))
        }
    }

    @Test fun microphoneNotificationSaysTheMicrophoneIsShared() {
        assertEquals("Microphone is being shared", sessionNoticeText(AudioDirection.PHONE_TO_PC, AudioSource.MICROPHONE))
        assertFalse(sessionNoticeText(AudioDirection.PHONE_TO_PC, AudioSource.PLAYBACK).contains("Microphone"))
        assertFalse(sessionNoticeText(AudioDirection.PC_TO_PHONE, AudioSource.PLAYBACK).contains("Microphone"))
    }

    /** Bugs 23 and 24: "is playing" and "is being shared" stood there while a call had the sound or the microphone. */
    @Test
    fun a_call_is_said_while_it_has_the_sound_or_the_microphone() {
        assertEquals("PC audio is paused", sessionNoticeText(AudioDirection.PC_TO_PHONE, AudioSource.PLAYBACK, quiet = true))
        assertEquals("It goes on by itself after the call, or when the other app stops", sessionDetail(AudioDirection.PC_TO_PHONE, "Studio", noSound = false, quiet = true))
        assertEquals(
            "A call or another app has the microphone. Studio hears nothing",
            sessionDetail(AudioDirection.PHONE_TO_PC, "Studio", noSound = false, quiet = true),
        )
        assertEquals("Reconnecting to Studio…", sessionDetail(AudioDirection.PHONE_TO_PC, "Studio", noSound = false, linked = false, quiet = true))
    }
}
