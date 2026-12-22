package dev.phonebridge.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import android.util.Log
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.fragment.app.FragmentActivity
import dev.phonebridge.app.ui.DevicePickerSheet
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.shareDialogModel
import kotlinx.coroutines.launch

/** Whether a content authority is one of ours. Android reads "0@authority" as that user's copy of it. */
internal fun isOwnAuthority(authority: String?, pkg: String): Boolean =
    authority?.substringAfterLast('@')?.startsWith(pkg) == true

/**
 * Whether a content authority is Android's media store. Relay holds photo access and its URIs can be guessed, so an app
 * could name a picture it cannot read itself: such a share is always asked about.
 */
internal fun isMediaAuthority(authority: String?): Boolean = authority?.substringAfterLast('@') == "media"

/** Whether the phone is locked (also true when Android cannot say). */
internal fun phoneLocked(ctx: android.content.Context): Boolean {
    val km = ctx.getSystemService(android.app.KeyguardManager::class.java)
    return km == null || km.isKeyguardLocked || km.isDeviceLocked
}

private const val TAG = "PhoneBridge"

/** The share sheet's saved state: the PC picked with "Change PC", and whether the PC list is open. */
private const val KEY_CHOSEN_PC = "chosen_pc"
private const val KEY_PICKING = "picking"

/** The PC the sheet names: the one picked before a rotation ([saved]), else the [default]. */
internal fun sheetChoice(saved: String?, default: String?): String? = saved ?: default

/**
 * Share target: "Phone Bridge" in Android's share sheet. Any app in front can
 * share, so nothing leaves the phone before the user confirms on a small sheet
 * that names the PC and previews what goes. Files are then streamed straight
 * from their content URI (detached file descriptor, no copy); text and links
 * travel inline. Sending continues in the background and reports through
 * notifications.
 */
class ShareActivity : FragmentActivity() {
    /** Files opened for the sheet and not sent yet: closed if the user cancels or leaves. */
    private var unsent: List<OutgoingShare.Out> = emptyList()
    /** The PC the confirm dialog names; "Change PC" sets it. */
    private var chosenId by mutableStateOf<String?>(null)
    /** The PC list is open in place of the confirm dialog. */
    private var picking by mutableStateOf(false)
    /** Send or Cancel was tapped: the dialog stays until finish() lands, and a second tap must not send again. */
    private var decided = false

    /** A tap that went through another app's overlay is not a decision. */
    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    /** A rotation creates the activity again: the pick and the open PC list come back with it. */
    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(KEY_CHOSEN_PC, chosenId)
        outState.putBoolean(KEY_PICKING, picking)
    }

    override fun onDestroy() {
        unsent.forEach { runCatching { android.os.ParcelFileDescriptor.adoptFd(it.fd).close() }; runCatching { it.keep?.close() } }
        unsent = emptyList()
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppLog.init(this)
        wakeForTap(this)?.let {
            Toast.makeText(this, it, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        // The service may have been stopped by Android and is starting again
        // now; then the node (and the peer list) comes a moment later.
        val known = Bridge.defaultPeer(this)
        if (Bridge.node != null && known == null) {
            Toast.makeText(this, "No PC paired. Pair a PC in $APP_NAME first", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        val uris = sharedUris(intent)
        if (uris == null) {
            Toast.makeText(this, "Couldn't read the shared files", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        // Styled text (Gmail, Docs, browsers) is a Spanned CharSequence: getStringExtra would return null for it.
        val text = sharedText(intent?.getCharSequenceExtra(Intent.EXTRA_TEXT))
        val resolver = contentResolver
        // Open every file now, while this activity still holds the sender's
        // URI grant (it ends with finish() below); only the sending is async.
        val opened = uris.mapNotNull { uri ->
            // Only content shared by another app: never our own files, raw
            // paths, or the save folder we hold access to.
            if (uri.scheme != "content" || isOwnAuthority(uri.authority, packageName) ||
                contentResolver.persistedUriPermissions.any { isUnderTree(uri.toString(), it.uri.toString()) }
            ) {
                Log.e(TAG, "SHARE refused scheme=${uri.scheme}")
                return@mapNotNull null
            }
            try {
                var name = "file"
                var size = -1L
                resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        name = c.getString(0) ?: name
                        if (!c.isNull(1)) size = c.getLong(1)
                    }
                }
                val pfd = resolver.openFileDescriptor(uri, "r")
                if (pfd == null) {
                    Log.e(TAG, "SHARE could not open a file: no file descriptor")
                    return@mapNotNull null
                }
                if (size < 0) size = pfd.statSize
                // A duplicate stays with us for a Retry after a failed or cancelled send (the share grant ends with this activity).
                val keep = runCatching { pfd.dup() }.getOrNull()
                OutgoingShare.Out(name, size, resolver.getType(uri) ?: "", pfd.detachFd(), keep)
            } catch (t: Throwable) {
                Log.e(TAG, "SHARE could not open a file: ${t.javaClass.simpleName}")
                null
            }
        }
        if (uris.isNotEmpty() && opened.isEmpty()) {
            Toast.makeText(this, "Couldn't read the shared files", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        val toSend = textToSend(text)
        if (opened.isEmpty() && toSend == null) {
            Toast.makeText(this, shareToast(known?.name, 0, false, 0), Toast.LENGTH_LONG).show()
            finish()
            return
        }
        unsent = opened
        val preview = sharePreview(
            when (toSend) {
                is SharedTextKind.Link -> toSend.url
                is SharedTextKind.Text -> toSend.text
                null -> null
            },
            opened.map { it.name },
        )
        // Covered taps are dropped, so other apps' overlays are hidden first (Android 12+), as on the consent screens.
        SecureWindow.apply(this)
        picking = savedInstanceState?.getBoolean(KEY_PICKING) ?: false
        // The pick made before a rotation, else a PC chosen from the share sheet (its id is untrusted: only a paired PC counts),
        // else the one picked last, else the default.
        val prefs = Prefs(this)
        val peers = Bridge.node?.peers().orEmpty()
        val pairedIds = peers.map { it.id }
        val initial = sheetChoice(
            savedInstanceState?.getString(KEY_CHOSEN_PC),
            shareInitialPc(sharedPcFromShortcutId(intent?.getStringExtra(Intent.EXTRA_SHORTCUT_ID), pairedIds), prefs.lastSharePc, known?.id, pairedIds),
        )
        // "Send without confirming": no question when it is on, the phone is unlocked and the target is a paired PC,
        // and nothing shared comes from the media store.
        if (savedInstanceState == null && !uris.any { isMediaAuthority(it.authority) } &&
            !shareNeedsConfirm(prefs.sendWithoutConfirm, phoneLocked(this), initial != null && initial in pairedIds)
        ) {
            val names = dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
            send(opened, toSend, initial?.let { names[it] }, uris.size - opened.size, initial)
            return
        }
        showSheet(opened, toSend, preview, uris.size - opened.size, initial)
    }

    /**
     * The confirm dialog, in Relay's own style. With several PCs paired it offers "Change PC" (the default is
     * preselected), which opens the PC list in its place; a pick or a dismiss of the list comes back here. Back, a tap
     * outside or Cancel finish without sending.
     */
    private fun showSheet(opened: List<OutgoingShare.Out>, toSend: SharedTextKind?, preview: String, dropped: Int, chosen: String?) {
        chosenId = chosen
        val prefs = Prefs(this)
        ThemeChoice.loadFrom(prefs)
        setContent {
            RelayTheme {
                val peers = Bridge.node?.peers().orEmpty()
                val names = dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
                val m = shareDialogModel(
                    peers, chosenId, names,
                    defaultId = Bridge.defaultPeer(this)?.id,
                    live = Bridge.links.value.filterValues { it.state == LinkState.Connected }.keys,
                )
                if (picking) {
                    DevicePickerSheet(
                        m.rows,
                        onPick = { id -> prefs.lastSharePc = id; chosenId = id; picking = false },
                        onDismiss = { picking = false },
                    )
                } else {
                    RelayDialog(
                        title = m.title,
                        onDismissRequest = { cancel() },
                        confirmText = "Send",
                        onConfirm = { send(opened, toSend, m.targetId?.let { names[it] }, dropped, m.targetId) },
                        dismissText = "Cancel",
                        extraText = if (m.canChangePc) "Change PC" else null,
                        onExtra = { picking = true },
                    ) {
                        IgnoreObscuredTouches()
                        // RelayDialog's content scrolls (C2.6); a second scroll inside it would get no height limit.
                        Text(preview, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
        }
    }

    private fun cancel() {
        if (decided) return
        decided = true
        finish()
    }

    private fun send(opened: List<OutgoingShare.Out>, toSend: SharedTextKind?, knownName: String?, dropped: Int, peerId: String?) {
        if (decided) return
        decided = true
        unsent = emptyList()
        val app = applicationContext
        Bridge.scope.launch {
            val node = Bridge.awaitNode()
            // The chosen PC if still paired; with none chosen the default. A chosen PC that is gone is not replaced
            // by another one: the share is dropped and the person told.
            val peer = if (node == null) null else if (peerId != null) node.peers().firstOrNull { it.id == peerId } else Bridge.defaultPeer(app)
            if (node == null || peer == null) {
                opened.forEach { runCatching { android.os.ParcelFileDescriptor.adoptFd(it.fd).close() }; runCatching { it.keep?.close() } }
                AppLog.event("events", "share_dropped", "why" to if (node == null) "no_node" else "not_paired")
                Log.e(TAG, "SHARE dropped: ${if (node == null) "$APP_NAME did not start" else "not paired"}")
                android.os.Handler(android.os.Looper.getMainLooper()).post {
                    Toast.makeText(app, if (node == null) "$APP_NAME couldn't start. Try again" else "No PC paired. Pair a PC in $APP_NAME first", Toast.LENGTH_LONG).show()
                }
                return@launch
            }
            OutgoingShare.cancelRequested = false
            for (f in opened) {
                if (OutgoingShare.cancelRequested) {
                    // Cancel stopped one file; the rest of the batch goes with it (kept for Retry).
                    runCatching { android.os.ParcelFileDescriptor.adoptFd(f.fd).close() }
                    OutgoingShare.offerRetry(app, peer.id, peer.name, f, cancelled = true)
                    continue
                }
                OutgoingShare.send(app, node, peer.id, peer.name, f)
            }
            if (toSend != null) {
                val isLink = toSend is SharedTextKind.Link
                val text = when (toSend) {
                    is SharedTextKind.Link -> toSend.url
                    is SharedTextKind.Text -> toSend.text
                }
                try {
                    node.sendText(peer.id, text, isLink)
                    Log.i(TAG, "SHARE sent ${if (isLink) "link" else "text"} to ${peer.name}")
                    Bridge.attemptDone(app, reached = true)
                    AppLog.event("events", "share_sent", "kind" to if (isLink) "link" else "text", "chars" to text.length)
                    Timeline.add(if (isLink) linkEntry(peer.name, text) else clipTextEntry(peer.name, text))
                } catch (t: Throwable) {
                    Log.e(TAG, "SHARE text failed: $t")
                    Bridge.attemptDone(app, reached = false)
                    AppLog.event("events", "share_failed", "kind" to if (isLink) "link" else "text", "type" to t.javaClass.simpleName)
                    notifyInfo(
                        app, if (isLink) "Couldn't send the link" else "Couldn't send the text",
                        outdatedText(t.message, peer.name) ?: "${peer.name} did not receive it",
                    )
                }
            }
        }
        Toast.makeText(this, shareToast(knownName, opened.size, toSend != null, dropped), Toast.LENGTH_SHORT).show()
        finish()
    }
}

/**
 * The stream URIs of a share intent, or null when the extras are not what a share sends.
 * Typed getters: a foreign app can put any Parcelable (or a broken one) there; this must never throw.
 */
internal fun sharedUris(intent: Intent?): List<Uri>? {
    if (intent == null) return emptyList()
    return try {
        when (intent.action) {
            Intent.ACTION_SEND ->
                listOfNotNull(androidx.core.content.IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE ->
                androidx.core.content.IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                    ?.filterNotNull().orEmpty()
            else -> emptyList()
        }
    } catch (t: Throwable) {
        Log.e(TAG, "SHARE extras unreadable: ${t.javaClass.simpleName}")
        null
    }
}

/** The Transfers list and Home learn how a file's transfer really ended ([failed]: why it did not arrive). */
internal fun transferEnded(peerId: String, name: String, incoming: Boolean, failed: String?) {
    val state = when {
        failed == null -> dev.phonebridge.app.ui.TransferState.Done
        isCancelled(failed) -> dev.phonebridge.app.ui.TransferState.Cancelled
        else -> dev.phonebridge.app.ui.TransferState.Failed
    }
    dev.phonebridge.app.ui.Transfers.feed(dev.phonebridge.app.ui.TransferSignal.Ended(peerId, name, incoming, state))
}

/** Sending files: shared by the share sheet and Retry. */
object OutgoingShare {
    /** Cancel was tapped on the progress notification: the rest of the batch is not sent. */
    @Volatile var cancelRequested = false

    /** [token] names this file for the PC across attempts: a Retry after a broken link sends only the rest. */
    class Out(
        val name: String,
        val size: Long,
        val mime: String,
        val fd: Int,
        val keep: android.os.ParcelFileDescriptor?,
        val token: ByteArray = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) },
    )
    private class Pending(
        val peerId: String,
        val peerName: String,
        val name: String,
        val size: Long,
        val mime: String,
        val keep: android.os.ParcelFileDescriptor,
        val token: ByteArray,
    )

    /** A fresh descriptor for each read: the first is the one opened for this send, later ones
     *  are copies of the kept descriptor rewound to the start (a resume reads the start, then the rest). */
    private class KeptFile(private var first: Int, private val keep: android.os.ParcelFileDescriptor?) : uniffi.pb_ffi.FileOpener {
        @Synchronized
        override fun open(): Int {
            if (first >= 0) return first.also { first = -1 }
            val k = keep ?: return -1
            return runCatching {
                android.system.Os.lseek(k.fileDescriptor, 0, android.system.OsConstants.SEEK_SET)
                k.dup().detachFd()
            }.getOrDefault(-1)
        }
    }

    private val store = RetryStore<Pending>(4)
    private val seq = java.util.concurrent.atomic.AtomicLong(1)

    /** Sends one file; on failure or cancel posts a notification with Retry while a copy of the descriptor is kept. */
    suspend fun send(app: android.content.Context, node: uniffi.pb_ffi.PbNode, peerId: String, peerName: String, f: Out) {
        try {
            node.sendFileResumable(peerId, KeptFile(f.fd, f.keep), f.name, f.size.toULong(), f.mime, f.token)
            Log.i(TAG, "SHARE sent file ext=${LogFields.extOnly(f.name)} (${f.size} bytes)")
            Bridge.attemptDone(app, reached = true)
            AppLog.event("events", "share_sent", "kind" to "file", "ext" to LogFields.extOnly(f.name), "bytes" to f.size)
            // No uri: the share grant ends with this send, so it could not be opened later.
            Timeline.add(fileEntry(peerName, TlDir.ToPc, f.name, f.size, null))
            runCatching { f.keep?.close() }
        } catch (t: Throwable) {
            val cancelled = isCancelled(t.message.orEmpty())
            Log.e(TAG, "SHARE failed: $t")
            if (!cancelled) Bridge.attemptDone(app, reached = false)
            AppLog.event("events", "share_failed", "kind" to "file", "ext" to LogFields.extOnly(f.name), "type" to t.javaClass.simpleName, "cancelled" to cancelled)
            PbService.cancelOutgoingProgress(app)
            // A retry can't help until one side is updated: say which, and offer none.
            val outdated = outdatedText(t.message, peerName)
            if (outdated != null) notifyInfo(app, failureTitle(f.name, false, outgoing = true), outdated)
            else offerRetry(app, peerId, peerName, f, cancelled)
        }
    }

    fun offerRetry(app: android.content.Context, peerId: String, peerName: String, f: Out, cancelled: Boolean) {
        val title = failureTitle(f.name, cancelled, outgoing = true)
        val text = if (cancelled) "${f.name} was not sent to $peerName" else notReceivedText(peerName, f.name, LanRoute.fact)
        val keep = f.keep
        if (keep == null) { notifyInfo(app, title, text); return }
        val id = seq.getAndIncrement()
        store.put(id, Pending(peerId, peerName, f.name, f.size, f.mime, keep, f.token)).forEach { runCatching { it.keep.close() } }
        val nid = 300 + (id % 20).toInt()
        val retry = android.app.PendingIntent.getBroadcast(
            app, nid,
            Intent(app, TransferReceiver::class.java).putExtra("do", "retry").putExtra("retry", id).putExtra("nid", nid),
            android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val nm = app.getSystemService(android.app.NotificationManager::class.java)
        nm.createNotificationChannel(android.app.NotificationChannel("events", "Files and clipboard", android.app.NotificationManager.IMPORTANCE_DEFAULT))
        nm.notify(
            nid,
            android.app.Notification.Builder(app, "events").setSmallIcon(R.drawable.ic_stat_bridge)
                .setContentTitle(title).setContentText(text).setAutoCancel(true)
                .setStyle(android.app.Notification.BigTextStyle().bigText(text))
                .addAction(android.app.Notification.Action.Builder(null, "Retry", retry).build()).build(),
        )
    }

    /** Retry tap: rewind the kept descriptor and send again. */
    fun retry(app: android.content.Context, id: Long) {
        val p = store.take(id)
        if (p == null) {
            Toast.makeText(app, "That file is no longer available. Share it again", Toast.LENGTH_LONG).show()
            return
        }
        if (!Prefs(app).enabled) {
            // Turned off since the send failed: say so at once instead of waiting for a start that is not coming.
            runCatching { p.keep.close() }
            notifyInfo(app, "Couldn't send ${p.name}", "$APP_NAME is off. Turn it on, then share the file again")
            return
        }
        cancelRequested = false
        Bridge.scope.launch {
            val node = Bridge.awaitNode()
            val ok = node != null && runCatching {
                android.system.Os.lseek(p.keep.fileDescriptor, 0, android.system.OsConstants.SEEK_SET)
                p.keep.dup()
            }.getOrNull()?.let { d ->
                send(app, node, p.peerId, p.peerName, Out(p.name, p.size, p.mime, d.detachFd(), p.keep, p.token))
                true
            } == true
            if (!ok) {
                runCatching { p.keep.close() }
                notifyInfo(app, "Couldn't send ${p.name}", "$APP_NAME couldn't start. Share the file again")
            }
        }
    }
}

/** Starts anywhere: a restarted Relay must not always write over the last run's first message. */
private val nextInfoId = java.util.concurrent.atomic.AtomicInteger((System.nanoTime() % 50).toInt())

/** A plain one-off notification (e.g. a send that failed after its toast). */
fun notifyInfo(ctx: android.content.Context, title: String, text: String) {
    val nm = ctx.getSystemService(android.app.NotificationManager::class.java)
    nm.createNotificationChannel(
        android.app.NotificationChannel("events", "Files and clipboard", android.app.NotificationManager.IMPORTANCE_DEFAULT),
    )
    val n = android.app.Notification.Builder(ctx, "events")
        .setSmallIcon(R.drawable.ic_stat_bridge)
        .setContentTitle(title)
        .infoNote(ctx, text)
        .build()
    // Ids 200 to 249 in turn, so a new message does not replace a recent one.
    nm.notify(200 + Math.floorMod(nextInfoId.getAndIncrement(), 50), n)
}
