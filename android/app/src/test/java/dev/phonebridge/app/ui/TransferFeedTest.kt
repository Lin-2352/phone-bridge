package dev.phonebridge.app.ui

import androidx.compose.runtime.snapshots.Snapshot
import org.junit.Assert.assertEquals
import org.junit.Test

class TransferFeedTest {
    private fun progress(done: Long, total: Long = 10, incoming: Boolean = true, name: String = "a.bin", peer: String = "p") =
        TransferSignal.Progress(peer, "Pixel", name, done, total, incoming)

    private fun ended(state: TransferState = TransferState.Done, name: String = "a.bin", peer: String = "p", incoming: Boolean = true) =
        TransferSignal.Ended(peer, name, incoming, state)

    @Test
    fun progress_creates_a_running_row_then_updates_it() {
        var list = applyTransferSignal(emptyList(), progress(2))
        list = applyTransferSignal(list, progress(5))
        assertEquals(1, list.size)
        assertEquals(TransferState.Running, list.single().state)
        assertEquals(5L, list.single().done)
        // The screen shows what the phone does: an incoming file is "from" the PC, so not outgoing.
        assertEquals(false, list.single().outgoing)
    }

    @Test
    fun the_last_byte_is_not_the_end_of_a_transfer() {
        // The check after it can still fail: the row must not say Done and then be out of reach.
        val full = applyTransferSignal(applyTransferSignal(emptyList(), progress(5)), progress(10))
        assertEquals(TransferState.Running, full.single().state)
        assertEquals(TransferState.Failed, applyTransferSignal(full, ended(TransferState.Failed)).single().state)
        assertEquals(TransferState.Done, applyTransferSignal(full, ended()).single().state)
    }

    @Test
    fun a_finished_name_sent_again_gets_a_new_row() {
        var list = applyTransferSignal(applyTransferSignal(emptyList(), progress(10)), ended())
        list = applyTransferSignal(list, progress(1))
        assertEquals(2, list.size)
    }

    @Test
    fun an_end_touches_only_its_own_file_and_direction() {
        var list = applyTransferSignal(emptyList(), progress(2, peer = "p"))
        list = applyTransferSignal(list, progress(2, peer = "q", name = "b.bin"))
        list = applyTransferSignal(list, progress(2, peer = "p", incoming = false))
        list = applyTransferSignal(list, ended(TransferState.Failed))
        assertEquals(listOf(TransferState.Failed, TransferState.Running, TransferState.Running), list.map { it.state })
        list = applyTransferSignal(list, ended(TransferState.Cancelled, peer = "q", name = "b.bin"))
        assertEquals(listOf(TransferState.Failed, TransferState.Cancelled, TransferState.Running), list.map { it.state })
        assertEquals("an end nobody saw start adds no row", list, applyTransferSignal(list, ended(name = "other.bin")))
    }

    @Test
    fun the_list_keeps_the_newest_fifty_and_never_drops_a_running_row() {
        var list = emptyList<TransferItem>()
        for (i in 1..60) list = applyTransferSignal(applyTransferSignal(list, progress(10, name = "f$i")), ended(name = "f$i"))
        list = applyTransferSignal(list, progress(1, name = "live"))
        assertEquals(MAX_TRANSFERS, list.size)
        assertEquals(true, list.any { it.name == "live" && it.state == TransferState.Running })
        assertEquals(false, list.any { it.name == "f1" })
    }

    /** The screen may draw between any two writes: a step of the progress must never show it an empty list. */
    @Test
    fun a_screen_never_sees_the_list_half_written() {
        Transfers.items.clear()
        Transfers.feed(progress(1))
        val done = java.util.concurrent.atomic.AtomicBoolean()
        var fewest = Int.MAX_VALUE
        // As Compose reads while it builds a screen: from a snapshot of all state.
        val screen = Thread {
            while (!done.get()) {
                val shot = Snapshot.takeSnapshot()
                shot.enter { fewest = minOf(fewest, Transfers.items.size) }
                shot.dispose()
            }
        }.apply { start() }
        repeat(20_000) { Transfers.feed(progress(2L + it, total = 1_000_000)) }
        done.set(true)
        screen.join()
        Transfers.items.clear()
        assertEquals(1, fewest)
    }
}
