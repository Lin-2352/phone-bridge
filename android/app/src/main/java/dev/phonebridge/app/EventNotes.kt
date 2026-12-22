package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import java.util.concurrent.atomic.AtomicInteger
import uniffi.pb_ffi.PbEvent

private const val TAG = "PhoneBridge"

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
            // Swiped-away clips are never claimed: keep only the newest few.
            while (Bridge.pendingClips.size > 10) Bridge.pendingClips.remove(Bridge.pendingClips.keys.first())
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

    /** Quiet progress for a file on its way (one per direction). */
    fun progress(e: PbEvent.TransferProgress) {
        val id = if (e.incoming) PROGRESS_IN_ID else PROGRESS_OUT_ID
        if (e.done >= e.total) {
            cancelProgress(e.incoming)
            return
        }
        val pct = if (e.total == 0uL) 0 else (e.done.toDouble() * 100 / e.total.toDouble()).toInt()
        val now = android.os.SystemClock.elapsedRealtime()
        val started = progressStart.compute(e.incoming) { _, old -> if (old != null && old.first == e.name && e.done >= old.third) old else Triple(e.name, now, e.done) }!!
        val line = transferLine(e.done.toLong() - started.third.toLong(), e.total.toLong() - started.third.toLong(), now - started.second)
        val stop = PendingIntent.getBroadcast(
            ctx, if (e.incoming) 61 else 60,
            Intent(ctx, TransferReceiver::class.java).putExtra("do", "cancel").putExtra("incoming", e.incoming),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(ctx, CH_PROGRESS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(if (e.incoming) "Receiving ${e.name}" else "Sending ${e.name}")
            .setContentText("${if (e.incoming) "From" else "To"} ${e.peerName} \u00b7 $pct% \u00b7 $line")
            .addAction(Notification.Action.Builder(null, "Cancel", stop).build())
            .setProgress(100, pct, false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(id, n)
    }

    /** Per direction: file name, when its first progress arrived and how much was done then (for speed and ETA). */
    private val progressStart = java.util.concurrent.ConcurrentHashMap<Boolean, Triple<String, Long, ULong>>()

    fun cancelProgress(incoming: Boolean) {
        progressStart.remove(incoming)
        ctx.getSystemService(NotificationManager::class.java).cancel(if (incoming) PROGRESS_IN_ID else PROGRESS_OUT_ID)
    }

    /** Ids 100..139, reused: at most 40 of our notifications exist at once. */
    private fun nextId() = 100 + Math.floorMod(count.getAndIncrement(), 40)

    fun simple(title: String, text: String) {
        val n = Notification.Builder(ctx, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            .infoNote(ctx, text)
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(nextId(), n)
    }
}
