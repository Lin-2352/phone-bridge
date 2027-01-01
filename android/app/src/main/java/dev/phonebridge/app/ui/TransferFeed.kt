package dev.phonebridge.app.ui

/** The most transfers kept for the Transfers screen; the oldest finished ones go first. */
const val MAX_TRANSFERS = 50

/** A file about to be sent: [transfer] is the number the sender gave it. */
data class QueuedFile(val transfer: Long, val name: String, val size: Long)

/** What this phone learns about a transfer. [Queued] and [Asked] are for files it sends itself. */
sealed interface TransferSignal {
    /** These files go to a PC one after another. A file that is already listed (a retry) goes on in its own row. */
    data class Queued(val peerId: String, val peerName: String, val files: List<QueuedFile>) : TransferSignal

    /** The PC is being asked for this file now. */
    data class Asked(val transfer: Long) : TransferSignal

    /** [at]: when (elapsed ms), for the speed. */
    data class Progress(
        val transfer: Long,
        val peerId: String,
        val peerName: String,
        val name: String,
        val done: Long,
        val total: Long,
        val incoming: Boolean,
        val at: Long,
        /** A received file's place in its batch; 0 of 0 when it came alone. */
        val part: Int = 0,
        val of: Int = 0,
    ) : TransferSignal

    /** That file's transfer is over: [state] is its outcome, [why] the reason to show, [retry] whether Retry is offered. */
    data class Ended(val transfer: Long, val incoming: Boolean, val state: TransferState, val why: String? = null, val retry: Boolean = false) : TransferSignal

    /** A paused file that has no copy on the phone: it is gone if Relay closes. */
    data class NotKept(val transfer: Long) : TransferSignal

    /** A file this phone was to send is taken off the list. */
    data class Removed(val transfer: Long) : TransferSignal

    /** A received file is at [uri] now (see [TransferItem.uri]). */
    data class Saved(val peerId: String, val name: String, val size: Long, val uri: String) : TransferSignal
}

private fun TransferItem.active() = state == TransferState.Running || state == TransferState.Waiting

/**
 * The list after a signal. A file is its number and direction. Progress never ends a row: the check after the last byte
 * can still fail, so only [TransferSignal.Ended] does; and a late step never wakes a finished one.
 */
fun applyTransferSignal(items: List<TransferItem>, signal: TransferSignal): List<TransferItem> {
    fun change(transfer: Long, outgoing: Boolean, to: (TransferItem) -> TransferItem) =
        items.map { if (it.transfer == transfer && it.outgoing == outgoing && it.active()) to(it) else it }
    val newest = items.maxOfOrNull { it.id } ?: 0L
    val next = when (signal) {
        is TransferSignal.Queued -> {
            val fresh = signal.files.mapIndexed { i, f ->
                TransferItem(
                    id = items.firstOrNull { it.outgoing && it.transfer == f.transfer }?.id ?: (newest + 1 + i),
                    transfer = f.transfer, peerId = signal.peerId, peerName = signal.peerName, name = f.name, size = f.size,
                    done = 0, outgoing = true, state = TransferState.Waiting,
                    part = if (signal.files.size > 1) i + 1 else 0, of = if (signal.files.size > 1) signal.files.size else 0,
                )
            }
            val byId = fresh.associateBy { it.id }
            items.map { byId[it.id] ?: it } + fresh.filter { it.id > newest }
        }
        is TransferSignal.NotKept -> items.map {
            if (it.outgoing && it.transfer == signal.transfer && it.state == TransferState.Paused) it.copy(why = "Paused \u00b7 no room to keep it if Relay closes") else it
        }
        is TransferSignal.Removed -> items.filterNot { it.outgoing && it.transfer == signal.transfer }
        is TransferSignal.Asked -> change(signal.transfer, outgoing = true) { it.copy(asked = true) }
        is TransferSignal.Progress ->
            if (signal.incoming && items.none { !it.outgoing && it.transfer == signal.transfer }) {
                items + TransferItem(
                    id = newest + 1, transfer = signal.transfer, peerId = signal.peerId, peerName = signal.peerName, name = signal.name,
                    size = signal.total, done = signal.done, outgoing = false, state = TransferState.Running,
                    startedAt = signal.at, startedDone = signal.done, part = signal.part, of = signal.of,
                )
            } else {
                change(signal.transfer, !signal.incoming) {
                    val going = if (it.state == TransferState.Running) it else it.copy(startedAt = signal.at, startedDone = signal.done)
                    going.copy(done = signal.done, size = signal.total, state = TransferState.Running)
                }
            }
        is TransferSignal.Saved -> {
            // The save knows no transfer number: the newest row of that file still without a saved copy.
            val row = items.lastOrNull {
                !it.outgoing && it.peerId == signal.peerId && it.name == signal.name && it.size == signal.size && it.uri?.startsWith("content:") != true
            }
            items.map { if (it === row) it.copy(uri = signal.uri) else it }
        }
        is TransferSignal.Ended -> change(signal.transfer, !signal.incoming) { it.copy(state = signal.state, why = signal.why, retry = signal.retry) }
    }
    if (next.size <= MAX_TRANSFERS) return next
    // Drop the oldest finished rows first; never one still on its way, or paused.
    val drop = next.filterNot { it.active() || it.state == TransferState.Paused }.sortedBy { it.id }.take(next.size - MAX_TRANSFERS).map { it.id }.toSet()
    return next.filter { it.id !in drop }
}
