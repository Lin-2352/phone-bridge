package dev.phonebridge.app.ui

/** The most transfers kept for the Transfers screen; the oldest finished ones go first. */
const val MAX_TRANSFERS = 50

/** What the service learns about a transfer, in the shape the screen needs. */
sealed interface TransferSignal {
    data class Progress(
        val peerId: String,
        val peerName: String,
        val name: String,
        val done: Long,
        val total: Long,
        val incoming: Boolean,
    ) : TransferSignal

    /** That file's transfer is over, with [state] as its outcome. */
    data class Ended(val peerId: String, val name: String, val incoming: Boolean, val state: TransferState) : TransferSignal
}

/**
 * The list after a signal. Progress finds the row for (peer, file, direction) or adds one, and never ends it: the check
 * after the last byte can still fail. Only [TransferSignal.Ended] ends a row, and only that file's. Ids grow, so newer rows sort first once done.
 */
fun applyTransferSignal(items: List<TransferItem>, signal: TransferSignal): List<TransferItem> {
    val next = when (signal) {
        is TransferSignal.Progress -> {
            val at = items.indexOfFirst {
                it.peerId == signal.peerId && it.name == signal.name && it.outgoing == !signal.incoming &&
                    (it.state == TransferState.Running || it.state == TransferState.Waiting)
            }
            if (at >= 0) {
                items.toMutableList().also { it[at] = it[at].copy(done = signal.done, size = signal.total, state = TransferState.Running) }
            } else {
                items + TransferItem(
                    id = (items.maxOfOrNull { it.id } ?: 0L) + 1,
                    peerId = signal.peerId,
                    peerName = signal.peerName,
                    name = signal.name,
                    size = signal.total,
                    done = signal.done,
                    outgoing = !signal.incoming,
                    state = TransferState.Running,
                )
            }
        }
        is TransferSignal.Ended -> {
            val at = items.indexOfFirst {
                it.peerId == signal.peerId && it.name == signal.name && it.outgoing == !signal.incoming && it.state == TransferState.Running
            }
            items.toMutableList().also { if (at >= 0) it[at] = it[at].copy(state = signal.state) }
        }
    }
    if (next.size <= MAX_TRANSFERS) return next
    // Drop the oldest finished rows first; never a running one.
    val finished = next.filter { it.state != TransferState.Running && it.state != TransferState.Waiting }.sortedBy { it.id }
    val drop = finished.take(next.size - MAX_TRANSFERS).map { it.id }.toSet()
    return next.filter { it.id !in drop }
}
