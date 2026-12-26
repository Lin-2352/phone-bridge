package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TransferTextTest {
    @Test fun cancelReasonsAreRecognised() {
        assertTrue(isCancelled("transfer cancelled"))
        assertTrue(isCancelled("the other device cancelled the transfer"))
        assertTrue("a send", isCancelled(uniffi.pb_ffi.PbException.Failed("transfer cancelled").message))
        assertFalse(isCancelled("connection lost"))
        assertFalse("a file's name says nothing about it", isCancelled("cancelled-invoice.zip is over the 4 GB limit"))
    }

    @Test fun speedAndTimeLeftNeedAMomentOfData() {
        assertEquals("12 MB/s \u00b7 30 s left", transferLine(46_000_000, 400_000_000, 4_000))
        assertNull(transferLine(0, 10_000_000, 100))
        assertNull(transferLine(10, 10_000_000, 999))
    }

    private fun why(reason: String, net: LanFact = LanFact.Ok) = sendProblem("reason=$reason", "ROG", "a.zip", net)

    @Test fun a_send_that_failed_says_what_really_happened() {
        assertEquals("ROG declined it", why("the other device declined").text)
        assertTrue("too large" in why("too large to send").text)
        assertEquals("Cancelled on ROG", why("the other device cancelled the transfer").text)
        assertEquals("Nobody answered on ROG", why("timed out").text)
        assertTrue("again" in why("the other device is busy with too many requests from this one; try again in a moment").text)
        assertTrue("damaged" in why("file was corrupted in transit (hash mismatch); nothing was saved").text)
        assertTrue("read" in why("file error: gone").text)
        assertTrue("Pair" in why("no such paired peer").text)
        assertTrue("Pair" in why("peer is not paired with this device").text)
        assertTrue("Pair" in why("another device answers for this peer: if it was reinstalled or reset, remove it and pair again").text)
        for (r in listOf("the other device declined", "too large to send", "timed out")) assertFalse(r, "running there" in why(r).text)
        assertEquals(notReceivedText("ROG", "a.zip", LanFact.NoLan), why("could not be reached", LanFact.NoLan).text)
        assertEquals(notReceivedText("ROG", "a.zip", LanFact.Ok), why("transport error: lost").text)
    }

    @Test fun a_full_pc_is_said_and_not_tried_again() {
        val p = why("there is no room for the file")
        assertEquals("ROG has no room for it", p.text)
        assertFalse(p.retry)
        assertTrue(p.reached)
    }

    @Test fun only_a_pc_that_never_answered_counts_as_not_reached() {
        assertFalse(why("could not be reached").reached)
        assertFalse(why("connection closed").reached)
        assertTrue(why("the other device declined").reached)
        assertTrue(why("too large to send").reached)
    }

    @Test fun a_retry_is_offered_where_it_can_help() {
        assertTrue(why("the other device declined").retry)
        assertTrue(why("could not be reached").retry)
        assertFalse(why("the other device runs an older version of Relay: update Relay there").retry)
        assertFalse(why("no such paired peer").retry)
    }

    @Test fun a_batch_that_failed_is_told_once() {
        assertEquals("Couldn't send a.zip" to "ROG declined it", batchNote(1, listOf("a.zip" to "ROG declined it"), allCancelled = false, pc = "ROG"))
        assertEquals("Couldn't send 2 of 10 files" to "ROG declined it", batchNote(10, listOf("a" to "ROG declined it", "b" to "ROG declined it"), allCancelled = false, pc = "ROG"))
        assertEquals("Couldn't send 2 of 2 files" to "Transfers in Relay says why for each", batchNote(2, listOf("a" to "x", "b" to "y"), allCancelled = false, pc = "ROG"))
        assertEquals("Sending cancelled" to "a.zip was not sent to ROG", batchNote(1, listOf("a.zip" to "Cancelled"), allCancelled = true, pc = "ROG"))
        assertEquals("Sending cancelled" to "3 of 5 files were not sent to ROG", batchNote(5, List(3) { "f$it" to "Cancelled" }, allCancelled = true, pc = "ROG"))
    }

    private val path = "/data/user/0/app/files/incoming/report.pdf"
    private val fileUri = "file://$path"

    @Test fun a_file_that_could_not_be_saved_is_kept_not_deleted() {
        val kept = afterSave("report.pdf", savedUri = null, receivedPath = path, receivedUri = fileUri, kept = emptySet())
        assertFalse(kept.deleteReceived)
        assertEquals(fileUri, kept.rowUri)
        assertEquals("Couldn't save report.pdf to Downloads" to "Check the phone's storage, then save it again. Until then Relay keeps it.", kept.notice)
        assertEquals(setOf(path), kept.kept)
        // Saved: the received copy goes, the row points at the saved file, and the usual "sent" note tells the person.
        val saved = afterSave("report.pdf", savedUri = "content://media/downloads/7", receivedPath = path, receivedUri = fileUri, kept = emptySet())
        assertTrue(saved.deleteReceived)
        assertEquals("content://media/downloads/7", saved.rowUri)
        assertNull(saved.notice)
    }

    @Test fun a_kept_file_offered_again_at_start_adds_no_second_row_or_notice() {
        // Relay starts again and the node offers the kept file once more; the save fails again: silent, still kept.
        val again = afterSave("report.pdf", savedUri = null, receivedPath = path, receivedUri = fileUri, kept = setOf(path, "/other"))
        assertFalse(again.deleteReceived)
        assertNull(again.rowUri)
        assertNull(again.notice)
        assertEquals(setOf(path, "/other"), again.kept)
        // This time it saves: it leaves the kept list and the received copy goes.
        val saved = afterSave("report.pdf", savedUri = "content://media/downloads/8", receivedPath = path, receivedUri = fileUri, kept = setOf(path, "/other"))
        assertTrue(saved.deleteReceived)
        assertEquals(setOf("/other"), saved.kept)
    }

    @Test fun retryStoreKeepsTheNewestAndReturnsEvicted() {
        val s = RetryStore<String>(2)
        assertTrue(s.put(1, "a").isEmpty())
        assertTrue(s.put(2, "b").isEmpty())
        assertEquals(listOf("a"), s.put(3, "c"))
        assertNull(s.take(1))
        assertEquals("b", s.take(2))
        assertNull(s.take(2))
    }
}
