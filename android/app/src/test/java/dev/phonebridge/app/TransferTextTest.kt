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

    @Test fun progressLineHasSizesSpeedAndEta() {
        assertEquals("46 MB of 400 MB \u00b7 12 MB/s \u00b7 30 s left", transferLine(46_000_000, 400_000_000, 4_000))
    }

    @Test fun progressLineWithoutSpeedYet() {
        assertEquals("0 B of 10 MB", transferLine(0, 10_000_000, 100))
    }

    @Test fun failureWordingOffersRetryOnlyWhenPossible() {
        assertEquals("Sending cancelled", failureTitle("a.zip", cancelled = true, outgoing = true))
        assertEquals("Couldn't send a.zip", failureTitle("a.zip", cancelled = false, outgoing = true))
        assertEquals("Receiving a.zip cancelled", failureTitle("a.zip", cancelled = true, outgoing = false))
    }

    private val path = "/data/user/0/app/files/incoming/report.pdf"
    private val fileUri = "file://$path"

    @Test fun a_file_that_could_not_be_saved_is_kept_not_deleted() {
        val kept = afterSave("report.pdf", savedUri = null, receivedPath = path, receivedUri = fileUri, kept = emptySet())
        assertFalse(kept.deleteReceived)
        assertEquals(fileUri, kept.rowUri)
        assertEquals("Couldn't save report.pdf to Downloads" to "It is kept in Relay's files.", kept.notice)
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
