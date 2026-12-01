package dev.phonebridge.app.audio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioGraceTest {
    /** D5 (2026-11-15): the link died for 50 s and the owner had to start the share again by hand. */
    @Test
    fun only_a_dead_link_keeps_the_capture_and_only_while_one_runs() {
        assertTrue(keepsCapture(EndCause.LINK_DOWN, capturing = true))
        assertFalse(keepsCapture(EndCause.LINK_DOWN, capturing = false))
        for (c in EndCause.entries.filter { it != EndCause.LINK_DOWN }) {
            assertFalse("$c", keepsCapture(c, capturing = true))
        }
    }

    @Test
    fun the_capture_ending_by_itself_during_a_dead_link_is_not_kept() {
        assertEquals(EndCause.SOURCE_ENDED, resolveEnd(EndCause.LINK_DOWN, EndCause.SOURCE_ENDED))
    }

    @Test
    fun a_resume_takes_only_a_kept_capture_of_the_same_format() {
        val kept = KeptFormat(48_000, 2)
        assertTrue(canResume(kept, 48_000, 2))
        assertFalse(canResume(kept, 44_100, 2))
        assertFalse(canResume(kept, 48_000, 1))
        assertFalse(canResume(null, 48_000, 2))
    }

    @Test
    fun keeping_the_capture_is_silent_and_the_grace_is_the_libraries() {
        // The notice comes only if the grace runs out (as a lost link), never while the PC may still come back.
        assertNull(endNotice(EndCause.LINK_DOWN, AudioDirection.PHONE_TO_PC))
        assertEquals(150_000L, AUDIO_GRACE_MS) // pb-ffi AUDIO_RESUME_GRACE
    }

    /** Fable review C1: the session closes a moment before the phone holds; a send then must not end the capture. */
    @Test
    fun a_send_on_a_closed_session_drops_the_sink_and_keeps_capturing() {
        var dropped: String? = null
        val sent = forwardFrame("old", send = { throw IllegalStateException("Closed") }, closed = { true }, drop = { dropped = it })
        assertFalse(sent)
        assertEquals("old", dropped)
        var got: String? = null
        assertTrue(forwardFrame("live", send = { got = it }, closed = { false }, drop = { dropped = "wrong" }))
        assertEquals("live", got)
        assertFalse("nothing to send to", forwardFrame<String>(null, send = { got = "wrong" }, closed = { false }, drop = { }))
    }

    /** Advisor: any other failure (encoder, format) on a live session still ends the capture, as before. */
    @Test(expected = IllegalStateException::class)
    fun a_send_that_fails_on_a_live_session_still_ends_the_capture() {
        forwardFrame("live", send = { throw IllegalStateException("bad frame") }, closed = { false }, drop = { })
    }

    /** Only phone-to-PC is kept for a retry: PC audio that died on a dead link must still say so here. */
    @Test
    fun pc_audio_lost_on_a_dead_link_still_says_so() {
        assertTrue(endNotice(EndCause.LINK_DOWN, AudioDirection.PC_TO_PHONE)!!.contains("connection to the PC was lost"))
    }

    /** Adversarial pass I1: a PC set to Never during the hold is not resumed either. */
    @Test
    fun a_resume_is_refused_for_a_pc_set_to_never() {
        val kept = KeptFormat(48_000, 2)
        assertFalse(resumeAllowed(blockedByNever = true, kept = kept, sampleRate = 48_000, channels = 2))
        assertTrue(resumeAllowed(blockedByNever = false, kept = kept, sampleRate = 48_000, channels = 2))
        assertFalse(resumeAllowed(blockedByNever = false, kept = null, sampleRate = 48_000, channels = 2))
    }

    /**
     * Part 5 B4: a resume the kept capture cannot serve (another format, a PC set to Never, no encoder) is refused AND
     * releases the capture: the PC's retries would all fail the same way and the phone would stay muted for 150 s.
     */
    @Test
    fun a_refused_resume_releases_the_kept_capture() {
        val kept = KeptFormat(48_000, 2)
        assertEquals(ResumeStep.Accept, resumeStep(false, kept, 48_000, 2, encoderReady = true))
        assertEquals(ResumeStep.RefuseAndRelease, resumeStep(false, kept, 44_100, 2, encoderReady = true))
        assertEquals(ResumeStep.RefuseAndRelease, resumeStep(false, kept, 48_000, 1, encoderReady = true))
        assertEquals(ResumeStep.RefuseAndRelease, resumeStep(true, kept, 48_000, 2, encoderReady = true))
        assertEquals(ResumeStep.RefuseAndRelease, resumeStep(false, kept, 48_000, 2, encoderReady = false))
        assertEquals(ResumeStep.RefuseAndRelease, resumeStep(false, null, 48_000, 2, encoderReady = true))
    }

    /** Part 5 B5: the wake and Wi-Fi locks stay while a capture is kept, even when no direction is live. */
    @Test
    fun the_locks_stay_while_a_capture_is_kept() {
        assertTrue(audioLocksNeeded(sharing = false, playing = false, kept = true))
        assertTrue(audioLocksNeeded(sharing = true, playing = false, kept = false))
        assertTrue(audioLocksNeeded(sharing = false, playing = true, kept = false))
        assertFalse(audioLocksNeeded(sharing = false, playing = false, kept = false))
    }

    /** Audit e2: a fresh request from another PC must not drop the share held for the PC whose link died. */
    @Test fun a_fresh_request_from_another_pc_leaves_the_hold_alone() {
        assertFalse(freshRequestTakesHold(heldForId = idDesk, requesterId = idLaptop))
        assertTrue(freshRequestTakesHold(heldForId = idDesk, requesterId = idDesk))
        assertTrue(freshRequestTakesHold(heldForId = null, requesterId = idLaptop))
    }

    /** M10: PCs are told apart by id, never by name: two PCs may share a name, and an unknown id matches nothing. */
    @Test fun the_hold_is_matched_by_pc_id_not_by_name() {
        assertFalse("an unknown requester never takes the hold", freshRequestTakesHold(heldForId = "", requesterId = ""))
        assertFalse(freshRequestTakesHold(heldForId = idDesk, requesterId = ""))
        assertFalse("held for a PC whose id was unknown", freshRequestTakesHold(heldForId = "", requesterId = idDesk))
    }

    private val idDesk = "d".repeat(64)
    private val idLaptop = "1".repeat(64)
}
