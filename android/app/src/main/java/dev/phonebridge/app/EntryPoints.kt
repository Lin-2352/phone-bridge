package dev.phonebridge.app

import dev.phonebridge.app.ui.timeline.EntryMark
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import dev.phonebridge.app.ui.DevicePickerSheet
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.shareDialogModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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

/** The shared items (uri to type) the sheet shows a small picture of. */
internal fun <T> sharePictures(shared: List<Pair<T, String>>): List<T> =
    shared.filter { it.second.startsWith("image/") || it.second.startsWith("video/") }.take(4).map { it.first }

/** The share sheet's saved state: the PC picked with "Change PC", and whether the PC list is open. */
private const val KEY_CHOSEN_PC = "chosen_pc"
private const val KEY_PICKING = "picking"

/** With "Send without confirming" the sheet appears only for files that take longer than this to open. */
private const val SLOW_OPEN_MS = 400L

/** The PC the sheet names: the one picked before a rotation ([saved]), else the [default]. */
internal fun sheetChoice(saved: String?, default: String?): String? = saved ?: default

/** On the intent of Relay's own file picker: only this process knows it, so no other app can pass for the picker. */
internal const val OWN_PICK = "own_pick"
internal val ownPick: String = java.util.UUID.randomUUID().toString()

/** On the same intent: a folder picked there, sent whole. Counts only beside [OWN_PICK]. */
internal const val FOLDER_TREE = "folder_tree"

/**
 * Whether a shared URI may be read for sending: never Relay's own files or raw paths, and never the save folder, which
 * Relay can read and the sharing app perhaps not. A file the person chose in Relay's own picker ([own]) may lie there.
 */
internal fun mayShare(uri: Uri, own: Boolean, pkg: String, saveTrees: List<String>): Boolean =
    uri.scheme == "content" && !isOwnAuthority(uri.authority, pkg) && (own || saveTrees.none { isUnderTree(uri.toString(), it) })

/**
 * Share target: "Phone Bridge" in Android's share sheet. Any app in front can
 * share, so nothing leaves the phone before the user confirms on a small sheet
 * that names the PC and previews what goes. Files are then streamed straight
 * from their content URI (detached file descriptor, no copy); text and links
 * travel inline. Sending continues in the background and reports through
 * notifications.
 */
class ShareActivity : FragmentActivity() {
    /** The shared files, open; null until they are. Closed here if the user cancels or leaves. */
    private var files by mutableStateOf<List<OutgoingShare.Out>?>(null)
    /** Those of [files] with something to look at; only ever ones [mayShare] let through. */
    private var pictures by mutableStateOf<List<Uri>>(emptyList())
    /** The PC the confirm dialog names; "Change PC" sets it. */
    private var chosenId by mutableStateOf<String?>(null)
    /** The PC list is open in place of the confirm dialog. */
    private var picking by mutableStateOf(false)
    /** Send or Cancel was tapped: the dialog stays until finish() lands, and a second tap must not send again. */
    private var decided = false
    /** Where to send once every file is open: set by Send, which may come before that. */
    private var sendTo by mutableStateOf<String?>(null)
    /** The files are with the background sender: nothing here may close or cancel them any more. */
    private var handedOver = false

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
        if (!handedOver) {
            // Left while a file was still opening: this window has no history, so nothing would ever send it.
            if (sendTo != null && !isChangingConfigurations) {
                Toast.makeText(applicationContext, "Not sent: the file was still opening", Toast.LENGTH_LONG).show()
            }
            files?.forEach { it.close() }
        }
        files = null
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppLog.init(this)
        wakeForTap(this)?.let { return leave(it) }
        val shared = sharedUris(intent) ?: return leave("Couldn't read the shared files")
        // Styled text (Gmail, Docs, browsers) is a Spanned CharSequence: getStringExtra would return null for it.
        val toSend = textToSend(sharedText(intent?.getCharSequenceExtra(Intent.EXTRA_TEXT)))
        val tree = intent?.getStringExtra(FOLDER_TREE)?.takeIf { intent?.getStringExtra(OWN_PICK) == ownPick }?.let(Uri::parse)
        if (shared.isEmpty() && toSend == null && tree == null) return leave(shareToast(null, 0, false, 0))
        // Covered taps are dropped, so other apps' overlays are hidden first (Android 12+), as on the consent screens.
        SecureWindow.apply(this)
        picking = savedInstanceState?.getBoolean(KEY_PICKING) ?: false
        val starting = Bridge.node == null
        if (starting) showStarting { cancel() }
        lifecycleScope.launch {
            // Relay may be starting only now: which PC is meant is decided when its list is there, never on an empty one.
            val node = Bridge.awaitNode()
            if (isFinishing) return@launch
            if (node == null) return@launch leave("$APP_NAME couldn't start. Try again")
            withContext(Dispatchers.IO) { Bridge.pcsChanged(this@ShareActivity) }
            val pcs = Bridge.pcs.value
            val paired = pcs.peers.map { it.id }
            if (paired.isEmpty()) return@launch leave("No PC paired. Pair a PC in $APP_NAME first")
            val prefs = Prefs(this@ShareActivity)
            // The pick made before a rotation, else a PC chosen from the share sheet (its id is untrusted: only a paired
            // PC counts), else the one picked last, else the default.
            chosenId = sheetChoice(
                savedInstanceState?.getString(KEY_CHOSEN_PC),
                shareInitialPc(sharedPcFromShortcutId(intent?.getStringExtra(Intent.EXTRA_SHORTCUT_ID), paired), prefs.lastSharePc, pcs.defaultId, paired),
            )
            // A picked folder is read now: what is in it is what is sent.
            val items = if (tree == null) shared.map { it to "" } else withContext(Dispatchers.IO) {
                runCatching { filesUnder(contentResolver, tree, MAX_BATCH + 1) }.getOrNull()
            } ?: return@launch leave("Couldn't read that folder")
            if (tree != null && items.isEmpty()) return@launch leave("That folder has no files")
            if (tree != null && items.size > MAX_BATCH) return@launch leave("That folder has more than 5,000 files. Send it in parts")
            val uris = items.map { it.first }
            // "Send without confirming": no question when it is on, the phone is unlocked and the target is a paired PC,
            // and nothing shared comes from the media store.
            val ask = savedInstanceState != null || uris.any { isMediaAuthority(it.authority) } ||
                shareNeedsConfirm(prefs.sendWithoutConfirm, phoneLocked(this@ShareActivity), chosenId in paired)
            if (!ask) decide(chosenId)
            // A sheet that says "Starting" gives way at once.
            if (ask || starting) showSheet(items.size, toSend)
            // Not asked and not quick: the sheet, so it is plain that nothing has gone yet, and there is a Cancel.
            val slow = if (ask || starting) null else launch { delay(SLOW_OPEN_MS); showSheet(items.size, toSend) }
            // While this activity still holds the sender's permission (it ends with finish()); a slow provider must not
            // hold up the sheet.
            val opened = open(items)
            slow?.cancel()
            if (items.isNotEmpty() && opened.isEmpty()) return@launch leave("Couldn't read the shared files")
            files = opened
            if (sendTo != null) go(items.size - opened.size, toSend)
        }
    }

    private suspend fun open(items: List<Pair<Uri, String>>): List<OutgoingShare.Out> {
        val got = ArrayList<OutgoingShare.Out>()
        val own = intent?.getStringExtra(OWN_PICK) == ownPick
        val types = ArrayList<Pair<Uri, String>>()
        try {
            withContext(Dispatchers.IO) {
                val trees = contentResolver.persistedUriPermissions.map { it.uri.toString() }
                for ((uri, folder) in items) {
                    ensureActive()
                    if (mayShare(uri, own, packageName, trees)) openForSending(contentResolver, uri, cacheDir, folder) { isActive }?.let { got.add(it); types.add(uri to it.mime) }
                    else Log.e(TAG, "SHARE refused scheme=${uri.scheme}")
                }
            }
        } catch (e: kotlinx.coroutines.CancellationException) {
            got.forEach { it.close() }
            throw e
        }
        pictures = sharePictures(types)
        return got
    }

    private fun leave(why: String) {
        sendTo = null
        Toast.makeText(this, why, Toast.LENGTH_LONG).show()
        finish()
    }

    /**
     * The confirm dialog, in Relay's own style. With several PCs paired it offers "Change PC" (the default is
     * preselected), which opens the PC list in its place; a pick or a dismiss of the list comes back here. Back, a tap
     * outside or Cancel finish without sending.
     */
    private fun showSheet(count: Int, toSend: SharedTextKind?) {
        val prefs = Prefs(this)
        ThemeChoice.loadFrom(prefs)
        setContent {
            RelayTheme {
                val pcs = Bridge.pcs.value
                val m = shareDialogModel(
                    pcs.peers, chosenId, pcs.peers.associate { it.id to (pcs.name(it.id) ?: it.name) },
                    defaultId = pcs.defaultId,
                    live = Bridge.links.value.filterValues { it.state == LinkState.Connected }.keys,
                )
                val waitingFor = sendTo.takeIf { files == null }
                if (picking) {
                    DevicePickerSheet(
                        m.rows,
                        onPick = { id -> prefs.lastSharePc = id; chosenId = id; picking = false },
                        onDismiss = { picking = false },
                    )
                } else if (waitingFor != null) {
                    RelayDialog(
                        title = "Sending to ${pcs.name(waitingFor) ?: "your PC"}",
                        onDismissRequest = { cancel() },
                        confirmText = null,
                        dismissText = "Cancel",
                    ) {
                        IgnoreObscuredTouches()
                        Text(
                            if (count == 1) "Sending when the file is open" else "Sending when the files are open",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                } else {
                    RelayDialog(
                        title = m.title,
                        onDismissRequest = { cancel() },
                        confirmText = "Send",
                        onConfirm = {
                            decide(m.targetId)
                            files?.let { go(count - it.size, toSend) }
                        },
                        dismissText = "Cancel",
                        extraText = if (m.canChangePc) "Change PC" else null,
                        onExtra = { picking = true },
                    ) {
                        IgnoreObscuredTouches()
                        val text = when (toSend) {
                            is SharedTextKind.Link -> toSend.url
                            is SharedTextKind.Text -> toSend.text
                            null -> null
                        }
                        m.note?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error) }
                        if (pictures.isNotEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                            pictures.forEach { uri ->
                                EntryMark(
                                    fileEntry("", TlDir.ToPc, "picture.png", 0L, uri.toString()),
                                    MaterialTheme.colorScheme.primary, MaterialTheme.colorScheme.primary.copy(alpha = 0.10f),
                                )
                            }
                        }
                        // RelayDialog's content scrolls (C2.6); a second scroll inside it would get no height limit.
                        Text(
                            files?.let { f -> sharePreview(text, f.map { it.name }) } ?: "Opening ${if (count == 1) "the file" else "$count files"}…",
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
        }
    }

    private fun cancel() {
        if (handedOver || isFinishing) return
        decided = true
        sendTo = null
        finish()
    }

    private fun decide(peerId: String?) {
        if (decided) return
        decided = true
        sendTo = peerId
    }

    /** Hands everything over to the background and closes. */
    private fun go(dropped: Int, toSend: SharedTextKind?) {
        val peerId = sendTo ?: return
        val opened = files ?: return
        if (handedOver) return
        handedOver = true
        val app = applicationContext
        Bridge.scope.launch {
            val to = OutgoingShare.target(app, peerId) ?: return@launch opened.forEach { it.close() }
            OutgoingShare.send(app, to.first, to.second, opened)
            when (toSend) {
                is SharedTextKind.Link -> deliverText(app, to.first, to.second, toSend.url, isLink = true)
                is SharedTextKind.Text -> deliverText(app, to.first, to.second, toSend.text, isLink = false)
                null -> Unit
            }
        }
        Toast.makeText(this, shareToast(Bridge.pcs.value.name(peerId), opened.size, toSend != null, dropped), Toast.LENGTH_SHORT).show()
        finish()
    }
}

/** What an entry window shows while it waits for Relay to start: what is happening, and a way out. */
internal fun FragmentActivity.showStarting(onCancel: () -> Unit) {
    ThemeChoice.loadFrom(Prefs(this))
    setContent {
        RelayTheme {
            RelayDialog(title = "Starting $APP_NAME…", onDismissRequest = onCancel, confirmText = null, dismissText = "Cancel") {
                IgnoreObscuredTouches()
            }
        }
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

/** Starts anywhere: a restarted Relay must not always write over the last run's first message. */
private val nextInfoId = java.util.concurrent.atomic.AtomicInteger((System.nanoTime() % 50).toInt())

/** A plain one-off notification (e.g. a send that failed after its toast). [tag] and [id]: one that replaces itself. */
fun notifyInfo(
    ctx: android.content.Context,
    title: String,
    text: String,
    tag: String? = null,
    id: Int? = null,
    action: android.app.Notification.Action? = null,
) {
    val nm = ctx.getSystemService(android.app.NotificationManager::class.java)
    nm.createNotificationChannel(
        android.app.NotificationChannel("events", "Files and clipboard", android.app.NotificationManager.IMPORTANCE_DEFAULT),
    )
    val n = android.app.Notification.Builder(ctx, "events")
        .setSmallIcon(R.drawable.ic_stat_bridge)
        .setContentTitle(title)
        .infoNote(ctx, text)
        .apply { if (action != null) addAction(action) }
        .build()
    // Without an id of its own: 200 to 249 in turn, so a new message does not replace a recent one.
    nm.notify(tag, id ?: (200 + Math.floorMod(nextInfoId.getAndIncrement(), 50)), n)
}
