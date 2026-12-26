package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Person
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.provider.Settings
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Log
import androidx.compose.runtime.mutableStateOf
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import uniffi.pb_ffi.NotifyHandler
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbNotification
import uniffi.pb_ffi.PbNotifyActionDesc
import uniffi.pb_ffi.PbNotifyActionKind

private const val TAG = "PhoneBridge"
private const val ICON_PX = 96
private const val ICON_MAX = 16 * 1024
private const val PICTURE_PX = 256
private const val PICTURE_MAX = 48 * 1024
private const val MAX_LINES = 5

/** Short id for logs: says nothing about the notification's content. */
fun keyHash(key: String): String = Integer.toHexString(key.hashCode())

fun hasNotifyAccess(ctx: Context): Boolean =
    ctx.getSystemService(NotificationManager::class.java)
        .isNotificationListenerAccessGranted(ComponentName(ctx, NotifyListener::class.java))

/**
 * "Notifications on PC": hands the phone's notifications to the node, which
 * sends them to paired PCs. The user grants access once in Settings.
 */
class NotifyListener : NotificationListenerService() {
    companion object {
        @Volatile var instance: NotifyListener? = null
        private const val SEEN_MAX = 40
        val connected = mutableStateOf(false)

        /** key -> what a PC's actions need from each live notification (no pictures or extras). */
        val live = LiveStore<LiveNote<PendingIntent, Array<RemoteInput>>>()

        fun liveNoteOf(sbn: StatusBarNotification): LiveNote<PendingIntent, Array<RemoteInput>> {
            val n = sbn.notification
            return LiveNote(
                category = n.category,
                title = n.extras?.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.take(80),
                content = n.contentIntent,
                actions = n.actions.orEmpty().map {
                    LiveAction(it.actionIntent, it.remoteInputs, Build.VERSION.SDK_INT >= 31 && it.isAuthenticationRequired)
                },
            )
        }

        /** Apps whose icon the node already has (sent once per node). */
        private val iconSent: MutableSet<String> = ConcurrentHashMap.newKeySet()
    }

    /** Bitmaps and the node call stay off the main thread. */
    private val bg = Executors.newSingleThreadExecutor()

    override fun onListenerConnected() {
        instance = this
        Prefs(this).specialAccessConnected = true
        connected.value = true
        Log.i(TAG, "NOTIFY listener connected")
        // Android brings this listener back within a second or two of a kill (seen on a realme 2026-12-03: its cleaner
        // killed Relay four times in ten seconds and each time only this listener came back). If Relay is meant to be
        // on, start its service now instead of leaving it to the 15-minute recovery job; a stop by the person is kept.
        ensureRunning(this, "listener")
        seedAll()
    }

    override fun onListenerDisconnected() {
        connected.value = false
        instance = null
        live.clear() // reseeded on the next connect
        Log.i(TAG, "NOTIFY listener disconnected")
        requestRebind(ComponentName(this, NotifyListener::class.java))
    }

    override fun onDestroy() {
        if (instance === this) instance = null
        connected.value = false
        bg.shutdown()
        super.onDestroy()
    }

    /** What is on the phone already: known to the node for sync, not sent. */
    fun seedAll() {
        val node = Bridge.node ?: return
        // A new node has no icons yet.
        iconSent.clear()
        val active = try { activeNotifications } catch (_: Throwable) { null } ?: return
        bg.execute {
            try {
                val list = active.filterNot(::skip).map {
                    live.put(it.key, liveNoteOf(it))
                    toPb(it, quiet = true, withMedia = false)
                }
                node.notifySeed(list)
            } catch (t: Throwable) {
                Log.e(TAG, "NOTIFY seed failed: $t")
            }
        }
    }

    override fun onNotificationPosted(sbn: StatusBarNotification, rankingMap: RankingMap?) {
        // Ongoing notices (players, downloads) change many times a second and are never mirrored: unless one was
        // mirrored before it became ongoing, nothing is read for it.
        if (baseSkip(sbn) && live.get(sbn.key) == null) return
        val on = Prefs(this).notifyToPc
        if (!baseSkip(sbn) && on) {
            val v = verdict(sbn)
            remember(sbn)
            // Blocked ones count only while Relay runs; mirrored ones count once the PC got them (below).
            if (v != MirrorVerdict.Send && Bridge.node != null) count(v)
        }
        if (skip(sbn)) {
            // An incoming call that was answered becomes an ongoing call:
            // the call toast goes, and a silenced ringer comes back.
            if (live.remove(sbn.key) != null) {
                if (sbn.notification.category == Notification.CATEGORY_CALL) restoreRinger(this)
                val node = Bridge.node ?: return
                bg.execute { runCatching { node.notifyRemoved(sbn.key) } }
            }
            return
        }
        val update = live.put(sbn.key, liveNoteOf(sbn))
        val node = Bridge.node ?: return
        if (!on) return
        val r = Ranking()
        val ranked = rankingMap?.getRanking(sbn.key, r) == true
        val onlyOnce = sbn.notification.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0
        val quiet = (ranked && (r.importance < NotificationManager.IMPORTANCE_DEFAULT || !r.matchesInterruptionFilter())) ||
            (update && onlyOnce)
        // The CPU may sleep again as soon as this returns: held until the send has had its turn.
        holdForSend(this)
        bg.execute {
            try {
                node.notifyPosted(toPb(sbn, quiet, withMedia = true))
                if (!update) count(MirrorVerdict.Send)
                Log.i(TAG, notifyLogLine("posted", keyHash(sbn.key)))
            } catch (t: Throwable) {
                Log.e(TAG, "${notifyLogLine("post failed", keyHash(sbn.key))}: $t")
            }
        }
    }

    /**
     * The person just blocked an app: its notifications the node holds are withdrawn, from the PCs and from every
     * later sync (the node keeps a notification until it is told it is gone).
     */
    fun withdrawBlocked() {
        val node = Bridge.node ?: return
        val active = try { activeNotifications } catch (_: Throwable) { null } ?: return
        val held = active.filter { live.get(it.key) != null }
            .map { HeldNote(it.key, it.packageName, it.notification.visibility == Notification.VISIBILITY_SECRET) }
        val prefs = Prefs(this)
        val keys = notesToWithdraw(held, prefs.notifyBlocked, prefs.notifyAllowed)
        if (keys.isEmpty()) return
        bg.execute {
            for (key in keys) {
                live.remove(key)
                runCatching { node.notifyRemoved(key) }.onFailure { Log.e(TAG, "NOTIFY withdraw failed: $it") }
            }
            Log.i(TAG, "NOTIFY withdrew ${keys.size} of a blocked app")
        }
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification, rankingMap: RankingMap?) {
        val wasLive = live.remove(sbn.key) != null
        // Not Relay's own "wants to control this phone" notice (it is a CATEGORY_CALL): that is not a call ending.
        if (sbn.packageName != packageName && sbn.notification.category == Notification.CATEGORY_CALL) restoreRinger(this)
        if (!removalReachesNode(wasLive, skip(sbn))) return
        val node = Bridge.node ?: return
        bg.execute {
            try {
                node.notifyRemoved(sbn.key)
            } catch (t: Throwable) {
                Log.e(TAG, "NOTIFY remove failed: $t")
            }
        }
    }

    /** A ringing incoming call (dialers post these as ongoing). */
    private fun ringing(n: Notification): Boolean =
        n.category == Notification.CATEGORY_CALL && (
            n.fullScreenIntent != null ||
                (Build.VERSION.SDK_INT >= 31 && n.extras.getInt(Notification.EXTRA_CALL_TYPE) == Notification.CallStyle.CALL_TYPE_INCOMING)
            )

    private fun baseSkip(sbn: StatusBarNotification): Boolean {
        val n = sbn.notification
        return (sbn.isOngoing && !ringing(n)) ||
            n.flags and Notification.FLAG_GROUP_SUMMARY != 0 ||
            sbn.packageName == packageName
    }

    /** Whether the phone-side block list (user choices, banking and authenticator defaults, secret) lets it through (F7). */
    private fun verdict(sbn: StatusBarNotification): MirrorVerdict {
        val prefs = Prefs(this)
        return mirrorVerdict(sbn.packageName, sbn.notification.visibility == Notification.VISIBILITY_SECRET, prefs.notifyBlocked, prefs.notifyAllowed)
    }

    private fun skip(sbn: StatusBarNotification): Boolean = baseSkip(sbn) || verdict(sbn) != MirrorVerdict.Send

    /** Counts what Settings shows (mirrored vs blocked). */
    private fun count(v: MirrorVerdict) = synchronized(NotifyListener) {
        val prefs = Prefs(this)
        prefs.mirrorCounts = prefs.mirrorCounts.after(v)
    }

    /** Remembers the app for the block list. */
    private fun remember(sbn: StatusBarNotification) = synchronized(NotifyListener) {
        val prefs = Prefs(this)
        val seen = prefs.notifySeen
        if (seen.firstOrNull() != sbn.packageName) prefs.notifySeen = (listOf(sbn.packageName) + seen.filter { it != sbn.packageName }).take(SEEN_MAX)
    }

    /**
     * The posting app's info: from the package manager (apps visible through
     * the manifest's <queries>), else the copy Android puts in every
     * notification's extras.
     */
    private fun appInfo(sbn: StatusBarNotification): android.content.pm.ApplicationInfo? = try {
        packageManager.getApplicationInfo(sbn.packageName, 0)
    } catch (_: Throwable) {
        if (Build.VERSION.SDK_INT >= 33) {
            sbn.notification.extras.getParcelable("android.appInfo", android.content.pm.ApplicationInfo::class.java)
        } else {
            @Suppress("DEPRECATION")
            sbn.notification.extras.getParcelable("android.appInfo")
        }
    }

    /** Android 15+'s placeholder for hidden one-time codes, read once from the system's resources. */
    private val placeholders: Set<String> by lazy {
        if (android.os.Build.VERSION.SDK_INT >= 35) systemPlaceholders(android.content.res.Resources.getSystem()) else emptySet()
    }

    private fun appLabel(sbn: StatusBarNotification): String =
        runCatching { appInfo(sbn)?.loadLabel(packageManager)?.toString() }.getOrNull()
            ?.takeIf { it.isNotBlank() } ?: sbn.packageName

    private fun toPb(sbn: StatusBarNotification, quiet: Boolean, withMedia: Boolean): PbNotification {
        val nf = sbn.notification
        val app = appLabel(sbn)
        // Apps mark most notifications private (WhatsApp: all of them) so the
        // phone's lock screen hides them. The full content is sent, flagged
        // private; the PC hides it while the PC is locked (its settings).
        // Private = the app hides it on the lock screen: secret, or private
        // with a public stand-in. (Android's default visibility is private for
        // nearly everything, so that alone does not count.)
        val private = nf.visibility == Notification.VISIBILITY_SECRET ||
            (nf.visibility == Notification.VISIBILITY_PRIVATE && nf.publicVersion != null)
        val ex = nf.extras
        val title = ex.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: app
        val text = textForPc(
            (ex.getCharSequence(Notification.EXTRA_BIG_TEXT) ?: ex.getCharSequence(Notification.EXTRA_TEXT))?.toString() ?: "",
            placeholders,
        )
        val messages = messages(nf.extras)
        val chat = nf.extras.containsKey(Notification.EXTRA_MESSAGES)
        val conversation = if (!chat) {
            ""
        } else {
            nf.shortcutId ?: nf.extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE)?.toString() ?: title
        }
        val actions = nf.actions.orEmpty().map { a ->
            PbNotifyActionDesc(a.title?.toString() ?: "", a.remoteInputs?.any { it.allowFreeFormInput } == true)
        }
        val icon = if (withMedia && iconSent.add(sbn.packageName)) appIcon(sbn) else null
        val picture = if (withMedia) picture(nf) else null
        return PbNotification(
            sbn.key,
            sbn.packageName,
            app,
            title,
            text,
            nf.`when`.takeIf { it > 0 } ?: sbn.postTime,
            conversation,
            messages,
            quiet,
            private,
            nf.category == Notification.CATEGORY_CALL,
            actions,
            icon,
            picture,
        )
    }

    /**
     * The latest messages: a MessagingStyle notification's messages as
     * "sender: text", else an InboxStyle notification's lines (WhatsApp uses
     * those when several chats are waiting).
     */
    private fun messages(ex: Bundle): List<String> =
        chatMessages(ex).ifEmpty {
            ex.getCharSequenceArray(Notification.EXTRA_TEXT_LINES).orEmpty()
                .map { it.toString() }
                .filter { it.isNotBlank() }
                .takeLast(MAX_LINES)
        }

    private fun chatMessages(ex: Bundle): List<String> {
        val arr: Array<out Parcelable>? = if (Build.VERSION.SDK_INT >= 33) {
            ex.getParcelableArray(Notification.EXTRA_MESSAGES, Parcelable::class.java)
        } else {
            @Suppress("DEPRECATION")
            ex.getParcelableArray(Notification.EXTRA_MESSAGES)
        }
        return arr.orEmpty().mapNotNull { p ->
            val b = p as? Bundle ?: return@mapNotNull null
            val text = b.getCharSequence("text")?.toString() ?: return@mapNotNull null
            val person = if (Build.VERSION.SDK_INT >= 33) {
                b.getParcelable("sender_person", Person::class.java)
            } else {
                @Suppress("DEPRECATION")
                b.getParcelable("sender_person")
            }
            val sender = person?.name?.toString() ?: b.getCharSequence("sender")?.toString()
            if (sender.isNullOrEmpty()) text else "$sender: $text"
        }.takeLast(MAX_LINES)
    }

    private fun appIcon(sbn: StatusBarNotification): ByteArray? = try {
        val info = appInfo(sbn) ?: throw IllegalStateException("no app info")
        val bmp = drawableBitmap(packageManager.getApplicationIcon(info), ICON_PX)
        val out = ByteArrayOutputStream()
        bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
        out.toByteArray().takeIf { it.size <= ICON_MAX }
    } catch (_: Throwable) {
        null
    }

    /**
     * Photo or avatar: longest side 256 px, at most 48 KiB. A JPEG, or a PNG when the picture has see-through
     * parts: a JPEG has no alpha, so those parts came out black on the PC.
     */
    private fun picture(nf: Notification): ByteArray? = try {
        val ex = nf.extras
        val bmp: Bitmap? = if (Build.VERSION.SDK_INT >= 33) {
            ex.getParcelable(Notification.EXTRA_PICTURE, Bitmap::class.java)
        } else {
            @Suppress("DEPRECATION")
            ex.getParcelable(Notification.EXTRA_PICTURE)
        } ?: nf.getLargeIcon()?.loadDrawable(this)?.let { drawableBitmap(it, PICTURE_PX) }
        bmp?.let { pictureBytes(scaled(it, PICTURE_PX)) }
    } catch (_: Throwable) {
        null
    }

    private fun drawableBitmap(d: Drawable, px: Int): Bitmap {
        if (d is BitmapDrawable && d.bitmap != null) return scaled(d.bitmap, px)
        val bmp = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888)
        val c = Canvas(bmp)
        d.setBounds(0, 0, px, px)
        d.draw(c)
        return bmp
    }

    private fun scaled(b: Bitmap, px: Int): Bitmap {
        val longest = maxOf(b.width, b.height)
        if (longest <= px) return b
        val f = px.toFloat() / longest
        return Bitmap.createScaledBitmap(b, (b.width * f).toInt().coerceAtLeast(1), (b.height * f).toInt().coerceAtLeast(1), true)
    }

    private fun pictureBytes(source: Bitmap): ByteArray? {
        // Pixels can only be read from a software bitmap.
        val b = if (source.config == Bitmap.Config.HARDWARE) source.copy(Bitmap.Config.ARGB_8888, false) ?: return null else source
        val px = IntArray(b.width * b.height)
        b.getPixels(px, 0, b.width, 0, 0, b.width, b.height)
        if (!hasTransparency(px)) return jpeg(b)
        val png = ByteArrayOutputStream().also { b.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        if (png.size <= PICTURE_MAX) return png
        // Too big as PNG: lay it on a plain backdrop instead of letting the JPEG make it black.
        for (i in px.indices) px[i] = flattenOver(px[i])
        return jpeg(Bitmap.createBitmap(px, b.width, b.height, Bitmap.Config.ARGB_8888))
    }

    private fun jpeg(b: Bitmap): ByteArray? {
        var q = 80
        while (q >= 40) {
            val out = ByteArrayOutputStream()
            b.compress(Bitmap.CompressFormat.JPEG, q, out)
            if (out.size() <= PICTURE_MAX) return out.toByteArray()
            q -= 10
        }
        return null
    }
}

/** Put the ringer back after a call that a PC silenced. */
fun restoreRinger(ctx: Context) {
    val prefs = Prefs(ctx)
    val saved = prefs.savedRinger
    if (saved < 0) return
    try {
        ctx.getSystemService(AudioManager::class.java).ringerMode = saved
    } catch (t: Throwable) {
        Log.e(TAG, "NOTIFY ringer restore failed: $t")
    }
    prefs.savedRinger = -1
}

/** Android asks for the unlock before such a button works on the phone, so a PC does not get around it. */
fun actionRefusal(authRequired: Boolean, keyguardLocked: Boolean): String? =
    if (authRequired && keyguardLocked) "Unlock your phone to use this button" else null

/** Runs what a PC asked for on a notification. Errors go back to the PC. */
object NotifyActions : NotifyHandler {
    private const val GONE = "That notification was cleared on the phone"

    private fun fail(reason: String): Nothing = throw PbException.Failed(reason)

    override fun onAction(key: String, kind: PbNotifyActionKind, index: UInt, text: String) {
        val svc = NotifyListener.instance ?: fail("Notification access is off on the phone")
        val note = NotifyListener.live.get(key)
        Log.i(TAG, notifyLogLine("action $kind", keyHash(key)))
        try {
            when (kind) {
                PbNotifyActionKind.DISMISS -> svc.cancelNotification(key)
                PbNotifyActionKind.BUTTON ->
                    (usable(svc, note, index).intent ?: fail(GONE)).send(svc, 0, null, null, null, null, ActionSend.options())
                PbNotifyActionKind.REPLY -> {
                    val a = usable(svc, note, index)
                    val inputs = a.inputs ?: fail(GONE)
                    val input = inputs.firstOrNull { it.allowFreeFormInput } ?: fail(GONE)
                    val intent = Intent()
                    RemoteInput.addResultsToIntent(inputs, intent, Bundle().apply { putCharSequence(input.resultKey, text) })
                    (a.intent ?: fail(GONE)).send(svc, 0, intent)
                }
                PbNotifyActionKind.OPEN -> {
                    val pi = note?.content ?: fail(GONE)
                    when (openOutcome(ActionSend.canStartActivity(svc))) {
                        OpenOutcome.SEND -> pi.send(svc, 0, null, null, null, null, ActionSend.options())
                        OpenOutcome.TAP_ON_PHONE -> {
                            ActionSend.postTap(svc, pi, note.title)
                            fail(TAP_ON_PHONE_TEXT)
                        }
                    }
                }
                PbNotifyActionKind.SILENCE -> silence(svc)
            }
        } catch (e: PendingIntent.CanceledException) {
            fail(GONE)
        }
    }

    /** The button at [index], unless it needs the unlock and the phone is locked. */
    private fun usable(ctx: Context, note: LiveNote<PendingIntent, Array<RemoteInput>>?, index: UInt): LiveAction<PendingIntent, Array<RemoteInput>> {
        val a = note?.actions?.getOrNull(index.toInt()) ?: fail(GONE)
        actionRefusal(a.authRequired, ctx.getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked)?.let { fail(it) }
        return a
    }

    private fun silence(ctx: Context) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        if (!nm.isNotificationPolicyAccessGranted) {
            askPolicyAccess(ctx)
            fail("Allow Do Not Disturb access on the phone first")
        }
        val audio = ctx.getSystemService(AudioManager::class.java)
        // Already on vibrate or silent: nothing to do (never make it louder).
        if (audio.ringerMode != AudioManager.RINGER_MODE_NORMAL) return
        val prefs = Prefs(ctx)
        if (prefs.savedRinger < 0) prefs.savedRinger = audio.ringerMode
        audio.ringerMode = AudioManager.RINGER_MODE_VIBRATE
    }

    private fun askPolicyAccess(ctx: Context) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(
            android.app.NotificationChannel("events", "Files and clipboard", NotificationManager.IMPORTANCE_DEFAULT),
        )
        val open = PendingIntent.getActivity(
            ctx,
            7,
            Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(ctx, "events")
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Allow Do Not Disturb access")
            .setContentText("So your PC can silence calls")
            .setStyle(Notification.BigTextStyle().bigText("So your PC can silence calls"))
            .setContentIntent(open)
            .setAutoCancel(true)
            .build()
        nm.notify(260, n)
    }
}

internal fun holdForSend(ctx: android.content.Context) {
    // The node still keeps the notification for a later sync; with no PC nothing is owed to the radio now.
    if (Bridge.pcs.value.peers.isEmpty()) return
    runCatching {
        ctx.getSystemService(android.os.PowerManager::class.java)
            .newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "relay:notify")
            .acquire(3_000L)
    }
}
