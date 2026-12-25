package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AutoPullTest {
    private val now = 1_000_000L

    private fun verdict(copyTs: Long, lastSent: Long = 0, pcChangedAgo: Long = 0) =
        autoPullVerdict(copyTs, now, lastSent, pcChangedAgo)

    @Test
    fun nothing_copied_sends_nothing() {
        assertEquals(AutoVerdict.NOTHING, verdict(copyTs = 0))
    }

    @Test
    fun a_fresh_copy_is_sent() {
        assertEquals(AutoVerdict.SEND, verdict(copyTs = now - 5_000))
    }

    @Test
    fun a_copy_already_sent_is_not_sent_again() {
        assertEquals(AutoVerdict.UNCHANGED, verdict(copyTs = now - 5_000, lastSent = now - 5_000))
    }

    @Test
    fun a_newer_copy_than_the_last_sent_is_sent() {
        assertEquals(AutoVerdict.SEND, verdict(copyTs = now - 2_000, lastSent = now - 9_000))
    }

    /** The PC copied 3 s ago; the phone's clip is 10 s old: the PC holds the newer one. */
    @Test
    fun a_clip_older_than_the_pcs_own_copy_is_not_sent() {
        assertEquals(AutoVerdict.UNCHANGED, verdict(copyTs = now - 10_000, pcChangedAgo = 3_000))
    }

    @Test
    fun a_clip_newer_than_the_pcs_own_copy_is_sent() {
        assertEquals(AutoVerdict.SEND, verdict(copyTs = now - 1_000, pcChangedAgo = 3_000))
    }

    @Test
    fun an_unknown_pc_copy_age_never_blocks() {
        assertEquals(AutoVerdict.SEND, verdict(copyTs = now - 60_000, pcChangedAgo = 0))
    }

    @Test
    fun a_clip_copied_at_the_same_moment_as_the_pcs_is_the_pcs() {
        assertEquals(AutoVerdict.UNCHANGED, verdict(copyTs = now - 3_000, pcChangedAgo = 3_000))
    }

    /** The clock was set back: a mark from the "future" must not hold every new copy back. */
    @Test
    fun a_mark_in_the_future_is_ignored() {
        assertEquals(AutoVerdict.SEND, verdict(copyTs = now - 1_000, lastSent = now + 3_600_000))
        val marks = CopyMarks()
        marks.mark("desk", now + 3_600_000)
        assertEquals(0L, marks.last("desk", now + 3_600_000, now))
    }

    /** Copied and sent before the clock went back: copy and mark are both ahead, and it is not sent again. */
    @Test
    fun a_copy_from_before_the_clock_went_back_is_not_sent_again() {
        val ts = now + 3_600_000
        assertEquals(AutoVerdict.UNCHANGED, verdict(copyTs = ts, lastSent = ts))
        val marks = CopyMarks()
        marks.mark("desk", ts)
        assertEquals(AutoVerdict.UNCHANGED, autoPullVerdict(ts, System.currentTimeMillis(), marks.last("desk", 0, copyTs = System.currentTimeMillis() + 3_600_000), 0))
        val later = System.currentTimeMillis() + 3_600_000
        marks.mark("desk", later)
        assertTrue(marks.allHave(listOf("desk"), later))
    }

    /** A picture the PC just put on this clipboard is stamped a moment after the PC copied it: never hand it back. */
    @Test
    fun a_picture_the_pc_just_delivered_is_not_sent_back() {
        val delivered = now - 3_000
        val guard = receivedClipGuardTs(delivered)
        assertEquals(AutoVerdict.UNCHANGED, verdict(copyTs = delivered + 800, lastSent = guard, pcChangedAgo = 0))
        assertEquals(AutoVerdict.SEND, verdict(copyTs = delivered + RECEIVED_GUARD_MS + 1, lastSent = guard))
    }
}
