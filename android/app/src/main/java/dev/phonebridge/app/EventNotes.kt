package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import uniffi.pb_ffi.PbEvent

private const val TAG = "PhoneBridge"

/** Marks an offer's notification: only the process that got the offer can answer it (see [clearStaleSharing]). */
internal const val OFFER_EXTRA = "dev.phonebridge.app.offer"

/** Under the file's path as tag, so it cannot meet the numbered notices. */
private const val UNSAVED_ID = 1

/** The notifications for what arrives: files, text, links, offers and a transfer's progress. */
internal class EventNotes(private val ctx: Context) {
    private val count = AtomicInteger(0)

    fun file(from: String, name: String, size: ULong, uri: Uri, mime: String, folder: String) {
        val id = nextId()
        val open = PendingIntent.getActivity(
            ctx, id,
            Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("$from sent $name")
            .infoNote(ctx, "${sizeText(size.toLong())}, saved to $folder", "$name\n${sizeText(size.toLong())}, saved to $folder")
            .setContentIntent(open)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(id, n)
    }

    fun link(from: String, link: String) {
        val id = nextId()
        val open = PendingIntent.getActivity(
            ctx, id, Intent(Intent.ACTION_VIEW, Uri.parse(link)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Link from $from")
            .infoNote(ctx, link)
            .setContentIntent(open)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(id, n)
    }

    /** Returns the notification's id: the offer may end before it is answered. */
    fun offer(e: PbEvent.IncomingOffer): Int {
        val id = nextId()
        fun action(accept: Boolean) = PendingIntent.getBroadcast(
            ctx, id * 2 + if (accept) 1 else 0,
            Intent(ctx, OfferReceiver::class.java).putExtra("offer", e.id.toLong()).putExtra("accept", accept).putExtra("nid", id),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        // With "Ask to unlock before accepting a file" on (and the gate on), Accept opens the unlock instead of answering.
        val prefs = Prefs(ctx)
        val acceptAction = if (acceptNeedsUnlock(prefs.unlockGate, prefs.askUnlockForFiles)) {
            PendingIntent.getActivity(
                ctx, id * 2 + 1,
                Intent(ctx, OfferAcceptActivity::class.java).putExtra("offer", e.id.toLong()).putExtra("nid", id).putExtra("name", e.name)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        } else action(true)
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("${e.peerName} wants to send ${e.name}")
            .setContentText(offerNotificationText(e.size))
            // Tapping the body opens Relay but must not dismiss the question: the answer is the two buttons.
            .setContentIntent(PendingIntent.getActivity(ctx, id, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE))
            .addAction(Notification.Action.Builder(null, "Decline", action(false)).build())
            .addAction(Notification.Action.Builder(null, "Accept", acceptAction).build())
            // The sender gives up after 2 minutes; so does the question.
            .setTimeoutAfter(120_000)
            .addExtras(android.os.Bundle().apply { putBoolean(OFFER_EXTRA, true) })
            .setAutoCancel(false)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(id, n)
        return id
    }

    fun clip(from: String, text: String, sensitive: Boolean) {
        Log.i(TAG, "CLIP from $from (${text.length} chars${if (sensitive) ", sensitive" else ""})")
        val id = nextId()
        synchronized(Bridge.pendingClips) {
            Bridge.pendingClips.remove(id)
            Bridge.pendingClips[id] = text to sensitive
            // Swiped-away clips are never claimed: keep only the newest few. A dropped text takes its note with it.
            while (Bridge.pendingClips.size > 10) {
                val old = Bridge.pendingClips.keys.first()
                Bridge.pendingClips.remove(old)
                ctx.getSystemService(NotificationManager::class.java).cancel(old)
            }
        }
        val copy = PendingIntent.getBroadcast(
            ctx, id, Intent(ctx, CopyReceiver::class.java).putExtra("id", id),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Clipboard from $from")
            .setDeleteIntent(
                PendingIntent.getBroadcast(
                    ctx, id, Intent(ctx, ClipDropReceiver::class.java).putExtra("id", id),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
            .infoNote(ctx, if (sensitive) "Sensitive text (hidden)" else text)
            .setVisibility(if (sensitive) Notification.VISIBILITY_SECRET else Notification.VISIBILITY_PRIVATE)
            .addAction(Notification.Action.Builder(null, "Copy", copy).build())
            .setContentIntent(copy)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(id, n)
    }

    /** Ids 100..139, reused: at most 40 event notes at once. One still shown (this count starts over with each process) is skipped unless all 40 are. */
    private fun nextId(): Int {
        val shown = runCatching { ctx.getSystemService(NotificationManager::class.java).activeNotifications.map { it.id } }.getOrDefault(emptyList())
        val next = count.getAndIncrement()
        return (0 until 40).map { 100 + Math.floorMod(next + it, 40) }.let { ids -> ids.firstOrNull { it !in shown } ?: ids.first() }
    }

    /** The file was saved: the notice saying it could not be goes. */
    fun saved(path: String) = ctx.getSystemService(NotificationManager::class.java).cancel(path, UNSAVED_ID)

    /** The file arrived and could not be saved: it is kept, and this saves it again. */
    fun unsaved(e: PbEvent.FileReceived, title: String, text: String) {
        // One notice per file, however often its save fails: the file's path is its name. The data keeps each
        // file's button apart from the others'.
        val again = PendingIntent.getBroadcast(
            ctx, 0,
            Intent(ctx, TransferReceiver::class.java).setAction("save").setData(Uri.fromFile(File(e.path))).putExtra("do", "save")
                .putExtra("peer", e.peerName).putExtra("peerId", e.peerId).putExtra("path", e.path).putExtra("name", e.name).putExtra("size", e.size.toLong()),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            // Never on the timer of plain messages: this is the way to the file.
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .addAction(Notification.Action.Builder(null, "Save again", again).build())
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(e.path, UNSAVED_ID, n)
    }

    fun simple(title: String, text: String) {
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            .infoNote(ctx, text)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(nextId(), n)
    }
}
