package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import dev.phonebridge.app.ui.TransferSignal
import dev.phonebridge.app.ui.TransferState
import dev.phonebridge.app.ui.Transfers
import dev.phonebridge.app.ui.progressNote
import uniffi.pb_ffi.PbEvent

/** On an intent for [MainActivity]: open the Transfers screen. */
const val SHOW_TRANSFERS = "transfers"

/** An action button does not clear its notice by itself: Open names the one to take away. */
fun cancelFilesNote(ctx: Context, intent: Intent) {
    val tag = intent.getStringExtra(FILES_NOTE_TAG) ?: return
    ctx.getSystemService(NotificationManager::class.java).cancel(tag, FILES_ID)
}

private const val FILES_NOTE_TAG = "files_note"

/** The quiet progress notification of each direction: what the Transfers list says, in one line. */
object TransferNotes {
    /** Draws the list as it is now, so two files at once and a retry read right, and an ended one leaves. */
    @Synchronized
    fun show(ctx: Context, incoming: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val id = if (incoming) PROGRESS_IN_ID else PROGRESS_OUT_ID
        val note = progressNote(Transfers.items.toList(), incoming, SystemClock.elapsedRealtime()) ?: return nm.cancel(id)
        val stop = PendingIntent.getBroadcast(
            ctx, if (incoming) 61 else 60,
            Intent(ctx, TransferReceiver::class.java).setAction("cancel").putExtra("do", "cancel").putExtra("incoming", incoming),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        nm.notify(
            id,
            Notification.Builder(ctx, CH_PROGRESS)
                .setSmallIcon(R.drawable.ic_stat_bridge)
                .setContentTitle(note.title)
                .setContentText(note.text)
                .setContentIntent(open(ctx))
                .addAction(Notification.Action.Builder(null, "Cancel", stop).build())
                .setProgress(100, note.percent ?: 0, note.percent == null)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                // A batch's notice stays up between two files: it goes by itself if no next one comes.
                .apply { if (incoming && Transfers.items.any { !it.outgoing && it.of > 1 }) setTimeoutAfter(60_000) }
                .build(),
        )
    }

    /** A step of a file, either way. */
    fun progress(ctx: Context, e: PbEvent.TransferProgress) {
        val pc = Bridge.pcs.value.name(e.peerId) ?: e.peerName
        val of = e.batchCount.toInt()
        val part = if (of > 0) e.batchIndex.toInt() + 1 else 0
        Transfers.feed(TransferSignal.Progress(e.transfer.toLong(), e.peerId, pc, e.name, e.done.toLong(), e.total.toLong(), e.incoming, SystemClock.elapsedRealtime(), part, of))
        show(ctx, e.incoming)
    }

    /** A file this phone was receiving is over. */
    fun received(ctx: Context, e: PbEvent.TransferEnded) {
        val state = e.failed?.let { if (isCancelled(it)) TransferState.Cancelled else TransferState.Failed } ?: TransferState.Done
        val row = Transfers.items.firstOrNull { !it.outgoing && it.transfer == e.transfer.toLong() }
        Transfers.feed(TransferSignal.Ended(e.transfer.toLong(), incoming = true, state, e.failed?.let(::receiveProblem)))
        // More of its batch is coming: the notice is not taken down and put up again for every file.
        if (state == TransferState.Done && row != null && row.part < row.of && progressNote(Transfers.items.toList(), true, 0) == null) return
        show(ctx, incoming = true)
    }

    /** Relay with its Transfers screen open; [filesTag] is the files notice that goes then. */
    fun open(ctx: Context, filesTag: String? = null): PendingIntent = PendingIntent.getActivity(
        // A request code of its own for each PC, or one PC's extra would overwrite another's.
        ctx, filesTag?.hashCode() ?: 62,
        Intent(ctx, MainActivity::class.java).putExtra(SHOW_TRANSFERS, true).putExtra(FILES_NOTE_TAG, filesTag)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
}
