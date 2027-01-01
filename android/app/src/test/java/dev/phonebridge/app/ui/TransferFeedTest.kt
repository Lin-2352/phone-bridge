package dev.phonebridge.app.ui

import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Test

class TransferFeedTest {
    private fun progress(done: Long, total: Long = 10, n: Long = 1, incoming: Boolean = true, name: String = "a.bin", at: Long = 0) =
        TransferSignal.Progress(n, "p", "Pixel", name, done, total, incoming, at)

    private fun ended(state: TransferState = TransferState.Done, n: Long = 1, incoming: Boolean = true) =
        TransferSignal.Ended(n, incoming, state)

    private fun queued(vararg n: Long) = TransferSignal.Queued("p", "Studio", n.map { QueuedFile(it, "f$it", 10) })

    private fun after(vararg s: TransferSignal) = s.fold(emptyList(), ::applyTransferSignal)

    @Test
    fun progress_creates_a_running_row_then_updates_it() {
        val row = after(progress(2), progress(5)).single()
        assertEquals(TransferState.Running, row.state)
        assertEquals(5L, row.done)
        // The screen shows what the phone does: an incoming file is "from" the PC, so not outgoing.
        assertEquals(false, row.outgoing)
    }

    @Test
    fun the_last_byte_is_not_the_end_of_a_transfer() {
        // The check after it can still fail: the row must not say Done and then be out of reach.
        val full = after(progress(5), progress(10))
        assertEquals(TransferState.Running, full.single().state)
        assertEquals(TransferState.Failed, applyTransferSignal(full, ended(TransferState.Failed)).single().state)
        assertEquals(TransferState.Done, applyTransferSignal(full, ended()).single().state)
    }

    @Test
    fun a_file_is_seen_before_its_first_byte_and_can_be_cancelled_there() {
        val list = after(queued(7, 8), TransferSignal.Asked(7))
        assertEquals(listOf("1 of 2 \u00b7 Waiting for Studio to accept", "2 of 2 \u00b7 Waiting its turn"), list.map { transferRow(it, 0).status })
        assertEquals(listOf(1 to 2, 2 to 2), list.map { it.part to it.of })
        val cancelled = applyTransferSignal(list, ended(TransferState.Cancelled, n = 8, incoming = false))
        assertEquals(listOf(TransferState.Waiting, TransferState.Cancelled), cancelled.map { it.state })
    }

    /** Where a received file went comes from the save, which may run before or after the transfer's end. */
    @Test
    fun a_received_file_learns_where_it_went() {
        val done = after(progress(10, n = 1, name = "a.pdf"), ended(n = 1))
        val saved = applyTransferSignal(done, TransferSignal.Saved("p", "a.pdf", 10, "content://d/1"))
        assertEquals("content://d/1", saved.single().uri)
        assertEquals("Received from Pixel \u00b7 10 B", transferRow(saved.single(), 0).status)
        val early = after(progress(10, n = 1, name = "a.pdf"), TransferSignal.Saved("p", "a.pdf", 10, "content://d/1"), ended(n = 1))
        assertEquals("content://d/1", early.single().uri)
        val failed = applyTransferSignal(done, TransferSignal.Saved("p", "a.pdf", 10, "file:///data/incoming/a.pdf"))
        assertEquals("Not saved yet \u00b7 10 B", transferRow(failed.single(), 0).status)
        // "Save again" worked: the same row takes the new place.
        assertEquals("content://d/2", applyTransferSignal(failed, TransferSignal.Saved("p", "a.pdf", 10, "content://d/2")).single().uri)
        assertEquals("another PC's file is not this one", null, applyTransferSignal(done, TransferSignal.Saved("q", "a.pdf", 10, "content://d/1")).single().uri)
    }

    @Test
    fun two_files_of_one_name_keep_their_own_rows() {
        val list = after(progress(1, n = 1), progress(2, n = 2), progress(3, n = 1), ended(n = 1))
        assertEquals(listOf(TransferState.Done to 3L, TransferState.Running to 2L), list.map { it.state to it.done })
    }

    @Test
    fun the_same_number_in_the_other_direction_is_another_file() {
        val list = after(queued(1), progress(4, n = 1, incoming = true), ended(TransferState.Failed, n = 1, incoming = true))
        assertEquals(listOf(TransferState.Waiting, TransferState.Failed), list.map { it.state })
        assertEquals("rows never share a key", 2, list.map { it.id }.toSet().size)
    }

    @Test
    fun a_late_step_does_not_wake_a_finished_file() {
        val list = after(queued(1), progress(9, incoming = false), ended(TransferState.Cancelled, incoming = false))
        assertEquals(list, applyTransferSignal(list, progress(10, incoming = false)))
        val got = after(progress(9), ended())
        assertEquals(got, applyTransferSignal(got, progress(10)))
        assertEquals("a file this phone never queued", emptyList<TransferItem>(), after(progress(1, incoming = false)))
        assertEquals("an end nobody saw start adds no row", got, applyTransferSignal(got, ended(n = 99)))
    }

    @Test
    fun a_retry_goes_on_in_the_files_own_row() {
        val failed = after(queued(1, 2), TransferSignal.Ended(1, false, TransferState.Failed, "Studio declined it", retry = true))
        assertEquals("Studio declined it", transferRow(failed[0], 0).status)
        assertEquals(true, failed[0].retry)
        val again = applyTransferSignal(failed, queued(1))
        assertEquals(2, again.size)
        val row = again.first { it.transfer == 1L }
        assertEquals(TransferState.Waiting, row.state)
        assertEquals(false, row.retry)
        assertEquals(null, row.why)
        assertEquals(0, row.of)
    }

    @Test
    fun the_list_keeps_the_newest_fifty_and_never_drops_a_running_row() {
        var list = after(progress(1, n = 1, name = "live"))
        for (i in 2L..60) list = applyTransferSignal(applyTransferSignal(list, progress(10, n = i, name = "f$i")), ended(n = i))
        assertEquals(MAX_TRANSFERS, list.size)
        assertEquals(true, list.any { it.name == "live" && it.state == TransferState.Running })
        assertEquals(false, list.any { it.name == "f2" })
    }

    @Test
    fun the_speed_counts_from_where_the_file_went_on() {
        // A resumed file starts at 40 MB: two seconds later 60 MB are there, so 10 MB/s.
        val row = after(progress(40_000_000, 100_000_000, at = 1_000), progress(60_000_000, 100_000_000, at = 3_000)).single()
        assertEquals("60% · 10 MB/s · 4 s left", transferRow(row, 3_000).status)
    }

    @Test
    fun the_notification_speaks_of_everything_on_its_way() {
        assertEquals(null, progressNote(after(progress(1), ended()), incoming = true, now = 0))
        val one = progressNote(after(progress(41, 100)), incoming = true, now = 0)!!
        assertEquals("Receiving a.bin" to "From Pixel · 41%", one.title to one.text)
        assertEquals(41, one.percent)
        // Two at once: both counted, neither named as if it were the only one.
        val two = progressNote(after(progress(10, 100, n = 1), progress(50, 100, n = 2, name = "b.bin")), incoming = true, now = 0)!!
        assertEquals("Receiving 2 files" to "From Pixel · 30%", two.title to two.text)
        // The other direction has its own.
        assertEquals(null, progressNote(after(progress(1)), incoming = false, now = 0))
    }

    @Test
    fun the_notification_counts_a_batch_and_waits_visibly() {
        val asked = after(queued(1, 2, 3), TransferSignal.Asked(1))
        val waiting = progressNote(asked, incoming = false, now = 0)!!
        assertEquals("Sending 1 of 3 · f1" to "Waiting for Studio to accept", waiting.title to waiting.text)
        assertEquals("nothing is known to be done yet", null, waiting.percent)
        val second = asked + emptyList()
        val moving = listOf(ended(n = 1, incoming = false), TransferSignal.Asked(2), progress(5, n = 2, incoming = false)).fold(second, ::applyTransferSignal)
        assertEquals("Sending 2 of 3 · f2", progressNote(moving, incoming = false, now = 0)!!.title)
    }

    /** The screen may draw between any two writes: a step of the progress must never show it an empty list. */
    @Test
    fun a_screen_never_sees_the_list_half_written() {
        Transfers.items.clear()
        Transfers.feed(progress(1))
        val done = java.util.concurrent.atomic.AtomicBoolean()
        var fewest = Int.MAX_VALUE
        // As Compose reads while it builds a screen: from a snapshot of all state.
        val reading = java.util.concurrent.CountDownLatch(1)
        val screen = Thread {
            while (!done.get()) {
                val shot = Snapshot.takeSnapshot()
                shot.enter { fewest = minOf(fewest, Transfers.items.size) }
                shot.dispose()
                reading.countDown()
            }
        }.apply { start() }
        // A thread that is slow to start would see none of the writes.
        reading.await()
        repeat(20_000) { Transfers.feed(progress(2L + it, total = 1_000_000)) }
        done.set(true)
        screen.join()
        Transfers.items.clear()
        assertEquals(1, fewest)
    }

    @Test
    fun a_received_file_of_a_batch_says_its_place() {
        val rows = after(TransferSignal.Progress(1, "p", "Pixel", "a.bin", 1, 10, true, 0, part = 3, of = 12))
        assertEquals("Receiving 3 of 12 \u00b7 a.bin", progressNote(rows, incoming = true, now = 0)!!.title)
    }

    @Test
    fun a_batch_has_one_bar_that_does_not_start_over() {
        val rows = after(TransferSignal.Progress(1, "p", "Pixel", "a.bin", 5, 10, true, 0, part = 3, of = 4))
        assertEquals(62, progressNote(rows, incoming = true, now = 0)!!.percent)
    }
}
