package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Test

class TransferRowsTest {
    private fun item(id: Long, state: TransferState, done: Long = 0, size: Long = 10) = TransferItem(
        id = id,
        transfer = id,
        peerId = "p",
        peerName = "Pixel",
        name = "file$id.bin",
        size = size,
        done = done,
        outgoing = true,
        state = state,
    )

    @Test
    fun running_before_waiting_before_finished() {
        val rows = transferRows(
            listOf(
                item(1, TransferState.Done),
                item(2, TransferState.Waiting),
                item(3, TransferState.Running, done = 5),
                item(4, TransferState.Failed),
            ),
        )
        // Running, then waiting; then everything finished, newest first.
        assertEquals(listOf(3L, 2L, 4L, 1L), rows.map { it.id })
    }

    @Test
    fun a_row_says_what_happened_in_plain_words() {
        fun said(state: TransferState, outgoing: Boolean) = transferRow(item(1, state, size = 148_000_000).copy(outgoing = outgoing), 0).status
        assertEquals("Sent to Pixel · 148 MB", said(TransferState.Done, true))
        assertEquals("Received from Pixel · 148 MB", said(TransferState.Done, false))
        assertEquals("Cancelled", said(TransferState.Cancelled, true))
        assertEquals("Did not arrive on Pixel", said(TransferState.Failed, true))
        assertEquals("Did not arrive on this phone", said(TransferState.Failed, false))
        assertEquals("33%", transferRow(item(1, TransferState.Running, done = 1, size = 3), 0).status)
        assertEquals("an empty file", "0%", transferRow(item(1, TransferState.Running, size = 0), 0).status)
    }

    @Test
    fun empty_list_text() {
        assertEquals("No transfers yet", emptyTransfersText())
    }
}
