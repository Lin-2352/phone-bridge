package dev.phonebridge.app.ui

import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.snapshots.Snapshot
import dev.phonebridge.app.sizeText
import dev.phonebridge.app.transferLine

/** Where a transfer is. */
enum class TransferState { Waiting, Running, Paused, Done, Failed, Cancelled }

/** One file moving between this phone and a PC (what the Transfers screen shows). */
data class TransferItem(
    /** The row's own key; it grows, so newer rows sort first once done. */
    val id: Long,
    /** The number the transfer has in its direction: what Cancel and Retry name. */
    val transfer: Long,
    val peerId: String,
    val peerName: String,
    val name: String,
    val size: Long,
    val done: Long,
    val outgoing: Boolean,
    val state: TransferState,
    /** Its place in a batch; 0 of 0 when it goes alone. */
    val part: Int = 0,
    val of: Int = 0,
    /** While waiting: the PC has been asked for it. */
    val asked: Boolean = false,
    /** When its first progress came (elapsed ms), and how much was there by then. */
    val startedAt: Long = 0,
    val startedDone: Long = 0,
    /** Why it did not arrive. */
    val why: String? = null,
    val retry: Boolean = false,
    /** Where a received file went: a content uri, or, while it could not be saved, the copy Relay keeps. */
    val uri: String? = null,
)

/** Received, and still waiting for a save that works. */
val TransferItem.unsaved get() = !outgoing && state == TransferState.Done && uri?.startsWith("file:") == true

/** A transfer as its row shows it. */
data class TransferListRow(val id: Long, val title: String, val status: String, val state: TransferState)

/** The transfers this process knows about: the Transfers screen, Home and the progress notification all read this. */
object Transfers {
    val items = mutableStateListOf<TransferItem>()

    /** Applies a signal; safe from any thread. */
    @Synchronized
    fun feed(signal: TransferSignal) {
        val next = applyTransferSignal(items.toList(), signal)
        // Only what differs is written, and the list is never emptied on the way: a screen may be reading it.
        Snapshot.withMutableSnapshot {
            next.forEachIndexed { i, row -> if (i >= items.size) items.add(row) else if (items[i] != row) items[i] = row }
            while (items.size > next.size) items.removeAt(items.lastIndex)
        }
    }
}

/** Running first, then waiting, then everything finished with the newest first. */
fun transferRows(items: List<TransferItem>): List<TransferItem> {
    val rank = { s: TransferState ->
        when (s) {
            TransferState.Running -> 0
            TransferState.Waiting -> 1
            TransferState.Paused -> 2
            else -> 3
        }
    }
    return items.sortedWith(compareBy<TransferItem>({ rank(it.state) }, { if (rank(it.state) == 3) -it.id else it.id }))
}

private fun percent(done: Long, size: Long) = if (size <= 0L) 0 else Math.round(done * 100.0 / size).toInt()

private fun speed(t: TransferItem, now: Long): String? =
    transferLine(t.done - t.startedDone, t.size - t.startedDone, now - t.startedAt)

fun transferRow(t: TransferItem, now: Long): TransferListRow = TransferListRow(id = t.id, title = t.name, status = batchPlace(t) + statusText(t, now), state = t.state)

/** "3 of 10 · " while a file of a batch is on its way or waiting. */
private fun batchPlace(t: TransferItem) = if (t.of > 1 && (t.state == TransferState.Running || t.state == TransferState.Waiting)) "${t.part} of ${t.of} \u00b7 " else ""

private fun statusText(t: TransferItem, now: Long): String = when (t.state) {
    TransferState.Waiting -> if (t.asked) "Waiting for ${t.peerName} to accept" else "Waiting its turn"
    TransferState.Running -> listOfNotNull("${percent(t.done, t.size)}%", speed(t, now)).joinToString(" \u00b7 ")
    TransferState.Done -> if (t.unsaved) "Not saved yet \u00b7 ${sizeText(t.size)}" else "${if (t.outgoing) "Sent to" else "Received from"} ${t.peerName} \u00b7 ${sizeText(t.size)}"
    TransferState.Failed -> t.why ?: "Did not arrive on ${if (t.outgoing) t.peerName else "this phone"}"
    TransferState.Cancelled -> "Cancelled"
    TransferState.Paused -> t.why ?: listOfNotNull("Paused", if (t.done > 0) "${percent(t.done, t.size)}%" else null).joinToString(" \u00b7 ")
}

/** The progress notification of one direction; [percent] null: nothing has moved yet. */
data class ProgressNote(val title: String, val text: String, val percent: Int?)

/** What that notification says about everything on its way in this direction; null when nothing is. */
fun progressNote(items: List<TransferItem>, incoming: Boolean, now: Long): ProgressNote? {
    val live = items.filter { it.outgoing != incoming && (it.state == TransferState.Running || it.state == TransferState.Waiting && it.asked) }
    val first = live.firstOrNull() ?: return null
    val verb = if (incoming) "Receiving" else "Sending"
    val title = when {
        live.size > 1 -> "$verb ${live.size} files"
        first.of > 1 -> "$verb ${first.part} of ${first.of} \u00b7 ${first.name}"
        else -> "$verb ${first.name}"
    }
    val running = live.filter { it.state == TransferState.Running }
    if (running.isEmpty()) return ProgressNote(title, statusText(first, now), null)
    // One bar for a batch: the files before this one and its own part, so it does not start over at every file.
    val alone = running.singleOrNull()?.takeIf { it.of > 1 && it.size > 0 }
    val pct = if (alone != null) ((alone.part - 1 + alone.done.toDouble() / alone.size) * 100 / alone.of).toInt()
    else percent(running.sumOf { it.done }, running.sumOf { it.size })
    val who = running.map { it.peerName }.distinct().singleOrNull()?.let { "${if (incoming) "From" else "To"} $it" }
    return ProgressNote(title, listOfNotNull(who, "$pct%", running.singleOrNull()?.let { speed(it, now) }).joinToString(" \u00b7 "), pct)
}

/** What an empty Transfers screen says. */
fun emptyTransfersText(): String = "Nothing on its way. Finished files are in History"
