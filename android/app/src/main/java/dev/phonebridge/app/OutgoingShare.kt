package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import dev.phonebridge.app.ui.QueuedFile
import dev.phonebridge.app.ui.TransferSignal
import dev.phonebridge.app.ui.TransferState
import dev.phonebridge.app.ui.Transfers
import java.io.File
import java.io.FileInputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

private const val TAG = "PhoneBridge"

/** Failed files kept open for Retry; more than the Transfers screen lists. */
private const val MAX_KEPT = 200

/**
 * Opens a file another app shared or dropped, while its permission still holds. Reads its provider: never call it on the
 * main thread. A stream without a length (a document made on the fly) is copied first: the PC is told the size before
 * the first byte, and a resume has to read from the start again.
 */
internal fun openForSending(resolver: ContentResolver, uri: Uri, cache: File): OutgoingShare.Out? = try {
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
        ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "file"
    val opened = resolver.openFileDescriptor(uri, "r") ?: error("no file descriptor")
    val file = if (opened.statSize >= 0) opened else opened.use { wholeCopy(it, cache) }
    OutgoingShare.Out(name, file.statSize, resolver.getType(uri) ?: "", file)
} catch (t: Throwable) {
    Log.e(TAG, "SHARE could not open a file: ${t.javaClass.simpleName}")
    null
}

/** Everything [stream] gives, as a file that is gone from the folder already: it lives as long as it is open. */
internal fun wholeCopy(stream: ParcelFileDescriptor, cache: File): ParcelFileDescriptor {
    val tmp = File.createTempFile("send", null, cache)
    try {
        FileInputStream(stream.fileDescriptor).use { from -> tmp.outputStream().use { from.copyTo(it) } }
        return ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY)
    } finally {
        tmp.delete()
    }
}

/** Sending files to a PC: for the share sheet, a drop on a wide window, and Retry. */
object OutgoingShare {
    private val seq = AtomicLong(1)

    /** One opened file. [id] is its number in the Transfers list; [token] names it for the PC, so a retry sends only the rest. */
    class Out(val name: String, val size: Long, val mime: String, val file: ParcelFileDescriptor) {
        val id = seq.getAndIncrement()
        val token = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) }
        fun close() { runCatching { file.close() } }
    }

    private class Kept(val file: Out, val peerId: String, val note: Int)

    private val kept = RetryStore<Kept>(MAX_KEPT)
    private val notes = AtomicLong()

    /** Files whose Cancel was tapped; true: on the notification, which then says what was not sent and offers Retry. */
    private val cancelled = ConcurrentHashMap<Long, Boolean>()

    /** A fresh descriptor at the file's start for each read (a resume reads the start again, then the rest). */
    private class Reopen(private val file: ParcelFileDescriptor) : uniffi.pb_ffi.FileOpener {
        override fun open(): Int = runCatching {
            android.system.Os.lseek(file.fileDescriptor, 0, android.system.OsConstants.SEEK_SET)
            file.dup().detachFd()
        }.getOrDefault(-1)
    }

    fun toast(app: Context, text: String) {
        Handler(Looper.getMainLooper()).post { Toast.makeText(app, text, Toast.LENGTH_LONG).show() }
    }

    /**
     * The running node and the PC a share goes to: [peerId] while it is still paired, or, with none chosen, the default.
     * A chosen PC that is gone is not replaced by another one. Null: the person was told why.
     */
    suspend fun target(app: Context, peerId: String?): Pair<PbNode, PbPeer>? {
        val node = Bridge.awaitNode()
        val peer = if (node == null) null else if (peerId != null) node.peers().firstOrNull { it.id == peerId } else Bridge.defaultPeer(app)
        if (node != null && peer != null) return node to peer
        AppLog.event("events", "share_dropped", "why" to if (node == null) "no_node" else "not_paired")
        Log.e(TAG, "SHARE dropped: ${if (node == null) "$APP_NAME did not start" else "not paired"}")
        toast(app, if (node == null) "$APP_NAME couldn't start. Try again" else "No PC paired. Pair a PC in $APP_NAME first")
        return null
    }

    /** Sends [files] one after another and closes them, except those kept for Retry. What failed is told once, at the end. */
    suspend fun send(app: Context, node: PbNode, peer: PbPeer, files: List<Out>) {
        if (files.isEmpty()) return
        val pc = Bridge.pcs.value.name(peer.id) ?: peer.name
        files.forEach { cancelled.remove(it.id) }
        Transfers.feed(TransferSignal.Queued(peer.id, pc, files.map { QueuedFile(it.id, it.name, it.size) }))
        val note = 300 + Math.floorMod(notes.getAndIncrement(), 20L).toInt()
        val failed = ArrayList<Pair<String, String>>()
        val retryable = ArrayList<Long>()
        var allCancelled = true
        var tell = false
        // Set once the PC could not be reached: the files after that one do not each wait for it again.
        var away: String? = null
        for (f in files) {
            val reason = when {
                cancelled.containsKey(f.id) -> CANCELLED_HERE
                away != null -> away
                else -> {
                    Transfers.feed(TransferSignal.Asked(f.id))
                    TransferNotes.show(app, incoming = false)
                    sendOne(app, node, peer.id, pc, f)
                }
            }
            if (reason == null) {
                Transfers.feed(TransferSignal.Ended(f.id, incoming = false, TransferState.Done))
                f.close()
                continue
            }
            val p = sendProblem(reason, pc, f.name, LanRoute.fact)
            val stopped = isCancelled(reason)
            if (!p.reached && away == null) {
                away = reason
                Bridge.attemptDone(app, reached = false)
            }
            Transfers.feed(TransferSignal.Ended(f.id, incoming = false, if (stopped) TransferState.Cancelled else TransferState.Failed, p.text, p.retry))
            if (p.retry) {
                kept.put(f.id, Kept(f, peer.id, note)).forEach { it.file.close() }
                retryable.add(f.id)
            } else {
                f.close()
            }
            failed.add(f.name to p.text)
            allCancelled = allCancelled && stopped
            // Cancelled on its own row: that row already says it.
            tell = tell || cancelled[f.id] != false
        }
        TransferNotes.show(app, incoming = false)
        if (tell) notifyFailed(app, note, batchNote(files.size, failed, allCancelled, pc), retryable)
    }

    /** Null: it arrived. Otherwise why it did not. */
    private suspend fun sendOne(app: Context, node: PbNode, peerId: String, pc: String, f: Out): String? = try {
        node.sendFileResumable(f.id.toULong(), peerId, Reopen(f.file), f.name, f.size.toULong(), f.mime, f.token)
        Log.i(TAG, "SHARE sent file ext=${LogFields.extOnly(f.name)} (${f.size} bytes)")
        Bridge.attemptDone(app, reached = true)
        AppLog.event("events", "share_sent", "kind" to "file", "ext" to LogFields.extOnly(f.name), "bytes" to f.size)
        // No uri: the share grant ends with this send, so it could not be opened later.
        Timeline.add(fileEntry(pc, TlDir.ToPc, f.name, f.size, null))
        null
    } catch (t: Throwable) {
        val reason = t.message.orEmpty()
        Log.e(TAG, "SHARE failed: $t")
        AppLog.event("events", "share_failed", "kind" to "file", "ext" to LogFields.extOnly(f.name), "type" to t.javaClass.simpleName, "cancelled" to isCancelled(reason))
        reason
    }

    private fun notifyFailed(app: Context, note: Int, said: Pair<String, String>, retryable: List<Long>) {
        val nm = app.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(android.app.NotificationChannel("events", "Files and clipboard", NotificationManager.IMPORTANCE_DEFAULT))
        val n = Notification.Builder(app, "events").setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(said.first).setContentText(said.second).setAutoCancel(true)
            .setStyle(Notification.BigTextStyle().bigText(said.second))
            .setContentIntent(TransferNotes.open(app))
        if (retryable.isNotEmpty()) {
            val retry = PendingIntent.getBroadcast(
                app, note,
                Intent(app, TransferReceiver::class.java).putExtra("do", "retry").putExtra("retry", retryable.toLongArray()),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            n.addAction(Notification.Action.Builder(null, if (retryable.size > 1) "Retry all" else "Retry", retry).build())
        }
        nm.notify(note, n.build())
    }

    /** Cancel on one row: that file alone, waiting or on its way. */
    fun cancel(id: Long) {
        cancelled[id] = false
        Bridge.node?.cancelTransfer(id.toULong(), incoming = false)
    }

    /** Cancel on the notification: everything this phone is sending. */
    fun cancelAll() {
        Transfers.items.toList().filter { it.outgoing && (it.state == TransferState.Waiting || it.state == TransferState.Running) }
            .forEach { cancelled[it.transfer] = true }
        Bridge.node?.cancelTransfers(incoming = false)
    }

    /** Sends the failed files [ids] again, from where they stopped. */
    fun retry(app: Context, ids: LongArray) {
        // Off since the send failed: the files stay for another try.
        if (!Prefs(app).enabled) return toast(app, "$APP_NAME is off. Turn it on, then try again")
        val again = ids.toList().mapNotNull(kept::take)
        if (again.isEmpty()) return toast(app, "That file is no longer available. Share it again")
        val nm = app.getSystemService(NotificationManager::class.java)
        again.map { it.note }.distinct().forEach { note -> if (kept.none { it.note == note }) nm.cancel(note) }
        Bridge.scope.launch {
            for ((peerId, files) in again.groupBy { it.peerId }) {
                val to = target(app, peerId)
                if (to == null) files.forEach { k -> kept.put(k.file.id, k).forEach { it.file.close() } }
                else send(app, to.first, to.second, files.map { it.file })
            }
        }
    }
}
