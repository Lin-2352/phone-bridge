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
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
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
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONObject
import uniffi.pb_ffi.PbBatch
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

private const val TAG = "PhoneBridge"

/** The largest file a PC takes, and the free space a copied stream leaves on the phone. */
private const val MAX_COPY = 4L shl 30
private const val SPACE_LEFT = 256L shl 20

/** The most files one batch holds (pb-transport's limit): more go as several, each asked about. */
internal const val MAX_BATCH = 5_000

/** Failed files kept open for Retry: a whole batch, so "Retry all" drops none of it. */
private const val MAX_KEPT = MAX_BATCH

/** The wait before a file whose link dropped is sent again by itself. */
private const val RETRY_AFTER_MS = 2_000L

/**
 * Opens a file another app shared or dropped, while its permission still holds. Reads its provider: never call it on the
 * main thread. A stream without a length (a document made on the fly) is copied first: the PC is told the size before
 * the first byte, and a resume has to read from the start again. That copy ends when [wanted] says no.
 */
internal fun openForSending(resolver: ContentResolver, uri: Uri, cache: File, folder: String = "", wanted: () -> Boolean = { true }): OutgoingShare.Out? = try {
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
        ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "file"
    val opened = resolver.openFileDescriptor(uri, "r") ?: error("no file descriptor")
    // Read before a copy, which would be dated now. 0: the provider does not say.
    val modified = runCatching { android.system.Os.fstat(opened.fileDescriptor).st_mtime }.getOrDefault(0L)
    val file = if (opened.statSize >= 0) opened else opened.use { wholeCopy(it, cache, wanted = wanted) }
    OutgoingShare.Out(name, file.statSize, resolver.getType(uri) ?: "", file, if (opened === file) modified else 0L, folder)
} catch (t: Throwable) {
    Log.e(TAG, "SHARE could not open a file: ${t.javaClass.simpleName}")
    null
}

/** Names of folders deeper than this are cut by the receiver, so there is no use walking on. */
private const val MAX_DEPTH = 8

/**
 * The files of a picked folder, each with the folder it sat in (the picked one's own name first). At most [max]:
 * ask for one more than is wanted to learn that there are too many. Reads the provider: never on the main thread.
 */
internal fun filesUnder(resolver: ContentResolver, tree: Uri, max: Int, top: String? = null): List<Pair<Uri, String>> {
    val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE)
    val root = DocumentsContract.getTreeDocumentId(tree)
    val name = top ?: resolver.query(DocumentsContract.buildDocumentUriUsingTree(tree, root), arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)
        ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "Folder"
    val found = ArrayList<Pair<Uri, String>>()
    val open = ArrayDeque(listOf(Triple(root, name, 1)))
    while (open.isNotEmpty() && found.size < max) {
        val (id, path, depth) = open.removeFirst()
        resolver.query(DocumentsContract.buildChildDocumentsUriUsingTree(tree, id), columns, null, null, null)?.use { c ->
            while (c.moveToNext() && found.size < max) {
                if (c.getString(2) != Document.MIME_TYPE_DIR) found += DocumentsContract.buildDocumentUriUsingTree(tree, c.getString(0)) to path
                else if (depth < MAX_DEPTH) open.add(Triple(c.getString(0), "$path/${c.getString(1)}", depth + 1))
            }
        }
    }
    return found
}

/**
 * Everything [stream] gives, as a file that is gone from the folder already: it lives as long as it is open. A stream
 * may never end, so past [max] bytes, or once it is not [wanted] any more, there is no copy.
 */
internal fun wholeCopy(
    stream: ParcelFileDescriptor, cache: File, max: Long = minOf(MAX_COPY, cache.usableSpace - SPACE_LEFT), wanted: () -> Boolean = { true },
): ParcelFileDescriptor {
    val tmp = File.createTempFile("send", null, cache)
    try {
        FileInputStream(stream.fileDescriptor).use { from ->
            tmp.outputStream().use { to ->
                val buf = ByteArray(64 * 1024)
                var left = max
                while (true) {
                    val n = from.read(buf)
                    if (n < 0) break
                    left -= n
                    check(left >= 0) { "too large" }
                    check(wanted()) { "not wanted any more" }
                    to.write(buf, 0, n)
                }
            }
        }
        return ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY)
    } finally {
        tmp.delete()
    }
}

/** Sending files to a PC: for the share sheet, a drop on a wide window, and Retry. */
object OutgoingShare {
    /** From the clock: a notice left by an earlier process must not name a file of this one. */
    private val seq = AtomicLong(System.currentTimeMillis())

    /** One opened file. [id] is its number in the Transfers list; [token] names it for the PC, so a retry sends only the rest. */
    class Out(
        val name: String, val size: Long, val mime: String, val file: ParcelFileDescriptor,
        /** Unix seconds, 0 unknown. */
        val modified: Long = 0,
        /** Where it sat in the folder being sent, `/` between the parts. */
        val folder: String = "",
        val token: ByteArray = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) },
    ) {
        /** Its place among files sent together: kept for a retry, dropped once the PC said no to them. */
        var batch: PbBatch? = null
        val id = seq.getAndIncrement()
        fun close() { runCatching { file.close() } }
    }

    private class Kept(val file: Out, val peerId: String, val pc: String, val note: Int)

    private val kept = RetryStore<Kept>(MAX_KEPT)
    private val notes = AtomicLong()

    /** Files of a running batch whose turn has not come. Whoever takes one out ends it: its turn, or a Cancel. */
    private val waiting = ConcurrentHashMap<Long, Kept>()

    /** Files whose Cancel was tapped; true: on the notification, which then says what was not sent and offers Retry. */
    private val cancelled = ConcurrentHashMap<Long, Boolean>()

    /** Files whose Pause was tapped and whose send has not ended yet. */
    private val pausing = ConcurrentHashMap.newKeySet<Long>()

    /** Paused files, open. Unlike [kept], none is ever dropped to make room. */
    private val held = ConcurrentHashMap<Long, Kept>()

    /** Every read and write of [pausedDir], one at a time and in the order asked for. */
    private val disk = Dispatchers.IO.limitedParallelism(1)

    /** Where paused files are copied to: a share's permission ends with the process. Null: nothing was put there. */
    @Volatile private var pausedDir: File? = null
    private val restored = AtomicBoolean()

    private fun pausedDir(app: Context) = File(app.noBackupFilesDir, "paused").also { pausedDir = it }

    private fun Out.diskName() = token.joinToString("") { "%02x".format(it) }

    /** Copies a paused file, and notes what a resume needs, unless it has moved on meanwhile. */
    private fun keep(app: Context, k: Kept) = Bridge.scope.launch(disk) {
        val f = k.file
        if (held[f.id] !== k) return@launch
        val dir = pausedDir(app)
        val data = File(dir, f.diskName())
        val part = File(dir, "${f.diskName()}.part")
        try {
            dir.mkdirs()
            if (data.length() != f.size || !data.exists()) {
                check(dir.usableSpace - SPACE_LEFT >= f.size) { "no room" }
                // By position, and never closed: the descriptor stays the send's own.
                val from = FileInputStream(f.file.fileDescriptor).channel
                part.outputStream().use { to ->
                    var at = 0L
                    while (at < f.size) at += from.transferTo(at, f.size - at, to.channel).also { check(it > 0) { "cut short" } }
                }
                check(part.renameTo(data)) { "no rename" }
            }
            val json = JSONObject().put("order", f.id).put("peer", k.peerId).put("pc", k.pc).put("name", f.name)
                .put("size", f.size).put("mime", f.mime).put("modified", f.modified).put("folder", f.folder)
            f.batch?.let { b ->
                json.put("batch", JSONObject().put("id", b.id.toString()).put("index", b.index.toInt()).put("count", b.count.toInt()).put("total", b.total.toLong()).put("folder", b.folder))
            }
            part.writeText(json.toString())
            val meta = File(dir, "${f.diskName()}.json")
            meta.delete()
            check(part.renameTo(meta)) { "no rename" }
        } catch (t: Throwable) {
            part.delete()
            Log.e(TAG, "SHARE could not keep a paused file: ${t.javaClass.simpleName}")
            if (held[f.id] === k) Transfers.feed(TransferSignal.NotKept(f.id))
        }
    }

    /** The file is done with: its copy, if any, goes. */
    private fun forget(f: Out) {
        val dir = pausedDir ?: return
        Bridge.scope.launch(disk) {
            File(dir, "${f.diskName()}.json").delete()
            File(dir, f.diskName()).delete()
        }
    }

    /** Lists the files that were paused when the process ended, still paused. Once per process. */
    fun restore(app: Context) = Bridge.scope.launch(disk) {
        if (!restored.compareAndSet(false, true)) return@launch
        val dir = pausedDir(app)
        val found = dir.listFiles().orEmpty().filter { it.name.endsWith(".json") }
            .mapNotNull { meta -> runCatching { meta to JSONObject(meta.readText()) }.getOrNull() }
            .sortedBy { it.second.optLong("order") }
        val used = HashSet<String>()
        for ((meta, j) in found) {
            val name = meta.name.removeSuffix(".json")
            runCatching {
                val data = File(dir, name)
                check(data.length() == j.getLong("size"))
                val out = Out(
                    j.getString("name"), j.getLong("size"), j.getString("mime"), ParcelFileDescriptor.open(data, ParcelFileDescriptor.MODE_READ_ONLY),
                    j.getLong("modified"), j.getString("folder"), ByteArray(16) { name.substring(it * 2, it * 2 + 2).toInt(16).toByte() },
                )
                j.optJSONObject("batch")?.let { b ->
                    out.batch = PbBatch(b.getString("id").toULong(), b.getInt("index").toUInt(), b.getInt("count").toUInt(), b.getLong("total").toULong(), b.getString("folder"))
                }
                val k = Kept(out, j.getString("peer"), j.getString("pc"), 300)
                held[out.id] = k
                Transfers.feed(TransferSignal.Queued(k.peerId, k.pc, listOf(QueuedFile(out.id, out.name, out.size))))
                Transfers.feed(TransferSignal.Ended(out.id, incoming = false, TransferState.Paused))
                used += meta.name
                used += name
            }
        }
        // Half-written copies, and entries that no longer open.
        dir.listFiles().orEmpty().filterNot { it.name in used }.forEach { it.delete() }
    }

    /** The paused files of a PC that is no longer paired go with it: they have nowhere left to be sent. */
    fun keepOnly(app: Context, pairedIds: List<String>): Job {
        held.values.filter { it.peerId !in pairedIds }.forEach { remove(app, it.file.id) }
        return Bridge.scope.launch(disk) {
            pausedDir(app).listFiles().orEmpty().filter { it.name.endsWith(".json") }.forEach { meta ->
                val peer = runCatching { JSONObject(meta.readText()).getString("peer") }.getOrNull()
                if (peer != null && peer !in pairedIds) {
                    File(meta.parentFile, meta.name.removeSuffix(".json")).delete()
                    meta.delete()
                }
            }
        }
    }

    /** Tests only: what a new process starts without. */
    internal fun forgetAll() {
        held.values.forEach { it.file.close() }
        held.clear()
        restored.set(false)
    }

    /** A fresh descriptor at the file's start for each read (a resume reads the start again, then the rest). */
    private class Reopen(private val id: Long, private val file: ParcelFileDescriptor) : uniffi.pb_ffi.FileOpener {
        override fun open(): Int = runCatching {
            // The first read comes once the node can cancel this file: a Cancel tapped just before was lost on it.
            if (cancelled.containsKey(id)) Bridge.node?.cancelTransfer(id.toULong(), incoming = false)
            else if (id in pausing) Bridge.node?.pauseTransfer(id.toULong())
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
        toast(
            app,
            when {
                node == null -> "$APP_NAME couldn't start. Try again"
                node.peers().isEmpty() -> "No PC paired. Pair a PC in $APP_NAME first"
                else -> "That PC is no longer paired. Share it again to another one"
            },
        )
        return null
    }

    /** Sends [files] one after another and closes them, except those kept for Retry. What failed is told once, at the end. */
    suspend fun send(app: Context, node: PbNode, peer: PbPeer, files: List<Out>, resumed: Boolean = false) {
        if (files.isEmpty()) return
        val pc = Bridge.pcs.value.name(peer.id) ?: peer.name
        files.filter { it.batch == null }.chunked(MAX_BATCH).filter { it.size > 1 || it[0].folder.isNotEmpty() }.forEach { group ->
            val id = java.security.SecureRandom().nextLong().toULong()
            val total = group.sumOf { it.size }.toULong()
            group.forEachIndexed { i, f -> f.batch = PbBatch(id, i.toUInt(), group.size.toUInt(), total, f.folder) }
        }
        Transfers.feed(TransferSignal.Queued(peer.id, pc, files.map { QueuedFile(it.id, it.name, it.size) }))
        val note = 300 + Math.floorMod(notes.getAndIncrement(), 20L).toInt()
        val failed = ArrayList<Pair<String, String>>()
        val retryable = ArrayList<Long>()
        val mine = files.associate { it.id to Kept(it, peer.id, pc, note) }
        waiting.putAll(mine)
        var allCancelled = true
        var tell = false
        // Set once the PC could not be reached: the files after that one do not each wait for it again.
        var away: String? = null
        // Batches the PC said no to, or has no room for, with why: their other files are not offered.
        val over = HashMap<ULong, String>()
        // Batches someone cancelled: what is sent again is a new question.
        val cut = HashSet<ULong>()
        for (f in files) {
            if (!waiting.remove(f.id, mine.getValue(f.id))) {
                // Paused while it waited, or already sent again: nothing to say about it here.
                if (cancelled[f.id] == null) continue
                // Cancelled while it waited: its row has ended and offers Retry (which may be under way again).
                failed.add(f.name to sendProblem(CANCELLED_HERE, pc, f.name, LanRoute.fact).text)
                retryable.add(f.id)
                tell = tell || cancelled[f.id] == true
                continue
            }
            val reason = when {
                cancelled.containsKey(f.id) || f.id in pausing -> CANCELLED_HERE
                away != null -> away
                else -> over[f.batch?.id] ?: run {
                    Transfers.feed(TransferSignal.Asked(f.id))
                    TransferNotes.show(app, incoming = false)
                    sendOne(app, node, peer.id, pc, f)?.let { why ->
                        if (!droppedMidway(f, why, pc)) return@let why
                        // One more try by itself, from where it stopped. A Cancel or Pause in the wait counts.
                        delay(RETRY_AFTER_MS)
                        if (cancelled.containsKey(f.id) || f.id in pausing) CANCELLED_HERE else sendOne(app, node, peer.id, pc, f)
                    }
                }
            }
            // A Cancel beats a Pause, and a file that arrived anyway is done.
            val paused = pausing.remove(f.id) && !cancelled.containsKey(f.id)
            val unreached = reason != null && !sendProblem(reason, pc, f.name, LanRoute.fact).reached
            // A resumed file that never got there is still paused: its copy may be the only one left.
            val heldBack = resumed && unreached && !cancelled.containsKey(f.id)
            if (heldBack && away == null) {
                away = reason
                Bridge.attemptDone(app, reached = false)
            }
            if (heldBack || paused && reason != null && (CANCELLED_HERE in reason || unreached)) {
                hold(app, mine.getValue(f.id))
                continue
            }
            if (reason == null) {
                Transfers.feed(TransferSignal.Ended(f.id, incoming = false, TransferState.Done))
                f.close()
                forget(f)
                continue
            }
            f.batch?.let { b ->
                // A PC without batches answers about each file by itself: its no is about that one alone.
                if (("the other device declined" in reason || NO_ROOM in reason) && node.peerSupports(peer.id, "batch")) over[b.id] = reason
                // Cancelled on the PC, or by this phone's notification (every file): not by one row's Cancel.
                if ("the other device cancelled the transfer" in reason || cancelled[f.id] == true) cut += b.id
            }
            val p = sendProblem(reason, pc, f.name, LanRoute.fact)
            val stopped = isCancelled(reason)
            if (!p.reached && away == null) {
                away = reason
                Bridge.attemptDone(app, reached = false)
            }
            Transfers.feed(TransferSignal.Ended(f.id, incoming = false, if (stopped) TransferState.Cancelled else TransferState.Failed, p.text, p.retry))
            if (p.retry) {
                kept.put(f.id, mine.getValue(f.id)).forEach { it.file.close() }
                retryable.add(f.id)
            } else {
                f.close()
            }
            forget(f)
            failed.add(f.name to p.text)
            allCancelled = allCancelled && stopped
            // Cancelled on its own row: that row already says it.
            tell = tell || cancelled[f.id] != false
        }
        // Sending these again is a new question: the old batch stays answered on the PC.
        files.filter { it.batch?.id in over || it.batch?.id in cut }.forEach { f ->
            f.batch = null
            held[f.id]?.let { keep(app, it) }
        }
        TransferNotes.show(app, incoming = false)
        if (tell) notifyFailed(app, note, batchNote(files.size, failed, allCancelled, pc), retryable)
    }

    /** The link went while bytes of [f] were moving, and nobody has asked for it to stop. */
    private fun droppedMidway(f: Out, reason: String, pc: String) =
        !cancelled.containsKey(f.id) && f.id !in pausing &&
            Transfers.items.toList().any { it.outgoing && it.transfer == f.id && it.state == TransferState.Running } &&
            ("timed out" in reason || !sendProblem(reason, pc, f.name, LanRoute.fact).reached)

    /** Null: it arrived. Otherwise why it did not. */
    private suspend fun sendOne(app: Context, node: PbNode, peerId: String, pc: String, f: Out): String? = try {
        val batch = f.batch
        if (batch == null && f.modified == 0L) {
            node.sendFileResumable(f.id.toULong(), peerId, Reopen(f.id, f.file), f.name, f.size.toULong(), f.mime, f.token)
        } else {
            node.sendFileInBatch(f.id.toULong(), peerId, Reopen(f.id, f.file), f.name, f.size.toULong(), f.mime, f.token, batch, f.modified)
        }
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
                Intent(app, TransferReceiver::class.java).setAction("retry").putExtra("do", "retry").putExtra("retry", retryable.toLongArray()),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            n.addAction(Notification.Action.Builder(null, if (retryable.size > 1) "Retry all" else "Retry", retry).build())
        }
        nm.notify(note, n.build())
    }

    /** Cancel on one row: that file alone, waiting or on its way. */
    fun cancel(id: Long) {
        cancelled[id] = false
        pausing.remove(id)
        if (!endWaiting(id)) Bridge.node?.cancelTransfer(id.toULong(), incoming = false)
    }

    /** A file whose turn has not come ends at once, kept for Retry. False: it is not waiting. */
    private fun endWaiting(id: Long): Boolean {
        val k = waiting.remove(id) ?: return false
        forget(k.file)
        kept.put(id, k).forEach { it.file.close() }
        val p = sendProblem(CANCELLED_HERE, k.pc, k.file.name, LanRoute.fact)
        Transfers.feed(TransferSignal.Ended(id, incoming = false, TransferState.Cancelled, p.text, p.retry))
        return true
    }

    /** Cancel on the notification: everything this phone is sending. */
    fun cancelAll() {
        Transfers.items.toList().filter { it.outgoing && (it.state == TransferState.Waiting || it.state == TransferState.Running) }
            .forEach { cancelled[it.transfer] = true; endWaiting(it.transfer) }
        Bridge.node?.cancelTransfers(incoming = false)
    }

    /** Stops one file, waiting or on its way, until Resume. The PC keeps what it has of it. */
    fun pause(app: Context, id: Long) {
        if (cancelled.containsKey(id)) return
        pausing.add(id)
        val k = waiting.remove(id)
        if (k == null) Bridge.node?.pauseTransfer(id.toULong()) else {
            pausing.remove(id)
            hold(app, k)
        }
    }

    /** [pause] for every file on its way or waiting: the waiting ones first, so none starts meanwhile. */
    fun pauseAll(app: Context) {
        Transfers.items.toList().filter { it.outgoing && (it.state == TransferState.Waiting || it.state == TransferState.Running) }
            .sortedBy { it.state == TransferState.Running }
            .forEach { pause(app, it.transfer) }
    }

    fun resumeAll(app: Context) = resume(app, held.keys.toLongArray())

    private fun hold(app: Context, k: Kept) {
        held[k.file.id] = k
        Transfers.feed(TransferSignal.Ended(k.file.id, incoming = false, TransferState.Paused))
        keep(app, k)
    }

    /** Sends the paused files [ids] on, from where they stopped. */
    fun resume(app: Context, ids: LongArray) {
        if (!Prefs(app).enabled) return toast(app, "$APP_NAME is off. Turn it on, then try again")
        val again = ids.sorted().mapNotNull(held::remove)
        again.forEach { cancelled.remove(it.file.id); pausing.remove(it.file.id) }
        // The rows wait at once, so Pause and Cancel work from here on.
        again.groupBy { it.peerId }.forEach { (peerId, files) ->
            Transfers.feed(TransferSignal.Queued(peerId, files[0].pc, files.map { QueuedFile(it.file.id, it.file.name, it.file.size) }))
        }
        Bridge.scope.launch { sendAgain(app, again, resumed = true) { hold(app, it) } }
    }

    /** Forgets the paused file [id]: it is never sent. */
    fun remove(app: Context, id: Long) {
        val k = held.remove(id) ?: return
        k.file.close()
        forget(k.file)
        Transfers.feed(TransferSignal.Removed(id))
    }

    private suspend fun sendAgain(app: Context, files: List<Kept>, resumed: Boolean = false, unreached: (Kept) -> Unit) {
        for ((peerId, theirs) in files.groupBy { it.peerId }) {
            val to = target(app, peerId)
            if (to == null) theirs.forEach(unreached)
            else send(app, to.first, to.second, theirs.map { it.file }, resumed)
        }
    }

    /** Sends the failed files [ids] again, from where they stopped. */
    fun retry(app: Context, ids: LongArray) {
        // Off since the send failed: the files stay for another try.
        if (!Prefs(app).enabled) return toast(app, "$APP_NAME is off. Turn it on, then try again")
        val again = ids.toList().mapNotNull(kept::take)
        if (again.isEmpty()) return toast(app, "That file is no longer available. Share it again")
        val nm = app.getSystemService(NotificationManager::class.java)
        again.map { it.note }.distinct().forEach { note -> if (kept.none { it.note == note }) nm.cancel(note) }
        // Here, not in send(): a Cancel tapped while the PC is being looked up must stay.
        again.forEach { cancelled.remove(it.file.id) }
        Bridge.scope.launch { sendAgain(app, again) { k -> kept.put(k.file.id, k).forEach { it.file.close() } } }
    }
}
