package dev.phonebridge.app

import android.app.Activity
import android.app.KeyguardManager
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.graphics.PixelFormat
import android.os.PowerManager
import android.os.SystemClock
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.provider.Settings
import android.util.Log
import kotlinx.coroutines.launch

private const val PTAG = "PhoneBridge"

/** Why the phone cannot answer a PC's "get your clipboard" right now (null: it can try). */
fun pullRefusal(interactive: Boolean, locked: Boolean, overlay: Boolean): String? = when {
    !interactive -> "The phone's screen is off. Wake it and try again"
    locked -> "The phone is locked. Unlock it and try again"
    !overlay -> "Allow Display over other apps for Relay on the phone so a PC can ask for its clipboard"
    else -> null
}

/** What an automatic pull does with the clip on the phone (decided from its copy time, never its content). */
enum class AutoVerdict { NOTHING, UNCHANGED, SEND }

/**
 * [copyTs] is when the clip was copied (0: unknown), [lastSent] when the clip last sent by an automatic pull was
 * copied, [pcChangedAgoMs] how long ago the PC's own clipboard changed (0: unknown). Only a clip that is new to the
 * PC and newer than the PC's own copy is sent.
 */
fun autoPullVerdict(copyTs: Long, nowMs: Long, lastSent: Long, pcChangedAgoMs: Long): AutoVerdict = when {
    copyTs <= 0 -> AutoVerdict.NOTHING
    copyTs <= pastMark(lastSent, nowMs, copyTs) -> AutoVerdict.UNCHANGED
    pcChangedAgoMs > 0 && nowMs - copyTs >= pcChangedAgoMs -> AutoVerdict.UNCHANGED
    else -> AutoVerdict.SEND
}

/** Clips stamped within this long after a PC delivered one are the PC's own, not a new phone copy. */
const val RECEIVED_GUARD_MS = 1_500L

/** The copy time up to which an automatic pull treats the clipboard as already known to the PC. */
fun receivedClipGuardTs(deliveredAtMs: Long): Long = deliveredAtMs + RECEIVED_GUARD_MS

/**
 * A stored copy time, or 0 when it lies in the future (the clock was set back): it would hold every new copy back.
 * The guard of a delivered clip ([receivedClipGuardTs]) is a moment ahead on purpose. A copy stamped in the future
 * itself ([copyTs]) is from before the clock went back: its mark stands, or it would be sent at every look.
 */
fun pastMark(mark: Long, nowMs: Long, copyTs: Long = 0): Long =
    if (mark > nowMs + RECEIVED_GUARD_MS && copyTs <= nowMs + RECEIVED_GUARD_MS) 0L else mark

/** How many times in all a copied picture that failed on a lost link is sent after touch pauses. */
const val PICTURE_TRIES = 3

/**
 * Whether a copied picture that failed [attempts] times (this one counted) is sent again after the next touch pause.
 * Too large, not a picture, sharing off or refused by the PC: sending it again would fail the same way.
 */
fun retryPicture(failure: PictureFailure, attempts: Int): Boolean = failure == PictureFailure.NoLink && attempts < PICTURE_TRIES

/**
 * One copied picture's push, known by its copy time: how many times it was sent and the PCs that already have it, so
 * a retry goes only to the PCs that missed it. A new copy starts again at one, for every PC.
 */
class PictureTries {
    private var copyTs = 0L
    private var count = 0
    private val got = mutableSetOf<String>()

    @Synchronized
    fun next(ts: Long): Int {
        if (ts != copyTs) {
            copyTs = ts
            count = 0
            got.clear()
        }
        return ++count
    }

    /** Of [targets], the PCs that do not have the copy made at [ts] yet. */
    @Synchronized
    fun missing(ts: Long, targets: List<String>): List<String> = if (ts == copyTs) targets.filterNot { it in got } else targets

    /** PC [id] got the copy made at [ts] (a report for an older copy is ignored). */
    @Synchronized
    fun delivered(ts: Long, id: String) {
        if (ts == copyTs) got += id
    }
}

/**
 * The automatic push's mark after a failed send is undone: back to [before] only while it still holds the copy time
 * the send [marked]. A PC's picture put on the clipboard meanwhile raised it, and it stays, so that picture is never
 * sent back to the PC.
 */
fun pullMarkAfterUndo(current: Long, marked: Long, before: Long): Long = if (current == marked) before else current

/**
 * The copy each PC took last, by its copy time. One PC having it says nothing about another, so only a copy that every
 * PC sharing the clipboard has is done with ([Prefs.lastPullSentTs], the mark for all). Kept in memory: a new process
 * hands a PC the same copy again at most once.
 */
class CopyMarks {
    private val of = HashMap<String, Long>()

    @Synchronized
    fun last(id: String, forAll: Long, now: Long = System.currentTimeMillis(), copyTs: Long = 0): Long = maxOf(pastMark(forAll, now, copyTs), pastMark(of[id] ?: 0L, now, copyTs))

    @Synchronized
    fun mark(id: String, ts: Long) { of[id] = maxOf(ts, pastMark(of[id] ?: 0L, System.currentTimeMillis(), ts)) }

    /** The send to PC [id] failed: it may ask for the copy made at [ts] again. */
    @Synchronized
    fun undo(id: String, ts: Long) { if (of[id] == ts) of -= id }

    /** Whether every one of [ids] has the copy made at [ts]. */
    @Synchronized
    fun allHave(ids: List<String>, ts: Long): Boolean = ts > 0 && ids.all { pastMark(of[it] ?: 0L, System.currentTimeMillis(), ts) >= ts }
}

/** Whether an automatic send should speak up about a refusal: once, then not again until a copy is taken. */
class RefusalNote {
    private var said = false

    @Synchronized
    fun say(refused: Boolean): Boolean = (refused && !said).also { said = refused }
}

val autoRefusal = RefusalNote()

/** How one text push went: a PC [missed] it (try again), a PC [refused] it (tell the person, don't try again). */
data class ClipPush(val missed: Boolean, val refused: Boolean)

/** What to send for what is on the clipboard (the PC may only ask; the phone's switches decide). */
sealed class PullAction {
    object SendText : PullAction()
    object SendImage : PullAction()
    data class Refuse(val reason: String) : PullAction()
}

fun pullAction(hasText: Boolean, hasImage: Boolean, wantImage: Boolean, imagesOn: Boolean, sensitive: Boolean, sendSensitive: Boolean): PullAction = when {
    hasImage && wantImage && imagesOn -> PullAction.SendImage
    hasImage -> PullAction.Refuse("A picture is copied, but picture sharing is off")
    !hasText -> PullAction.Refuse("Nothing is copied on the phone")
    sensitive && !sendSensitive -> PullAction.Refuse("That text is marked private; turn on Passwords and codes to send it")
    else -> PullAction.SendText
}

/** The PC asked for the clipboard: open [PullClipActivity] (Android lets only the focused app read it) or say why not. */
object PullClip {
    private val pictureTries = PictureTries()
    private val marks = CopyMarks()

    private val textTries = PictureTries()

    /** Asks the Keystore (see [ClipFingerprints.unchanged]); a test watches which thread asks. */
    internal var unchangedCheck: (Context, String, String?) -> Boolean = { ctx, text, last -> ClipFingerprints.unchanged(ctx, text, last) }

    /** The undo of a text push given up: run when a PC connects. */
    @Volatile
    private var waiting: (() -> Unit)? = null

    /**
     * An automatic text push failed. The next touch pause tries it again, [PICTURE_TRIES] times in all; after that it
     * waits for a PC to connect, so an absent PC does not cost a window and a send at every pause.
     */
    internal fun textFailed(ts: Long, undo: () -> Unit) {
        if (textTries.next(ts) < PICTURE_TRIES) undo() else waiting = undo
    }

    /** A PC connected: a text that waited for one is sent at the next touch pause. */
    fun connected() {
        waiting?.also { waiting = null }?.invoke()
    }

    private fun sharingPcs(ctx: Context): List<String> {
        val prefs = Prefs(ctx)
        return Bridge.pcs.value.peers.map { it.id }.filter { prefs.pcFlag(it, "clipboard_sync") }
    }

    /** PC [id] has the copy made at [ts]; once every PC has it, it is new to none. */
    private fun delivered(ctx: Context, id: String, ts: Long, text: String?) {
        marks.mark(id, ts)
        if (!marks.allHave(sharingPcs(ctx) - id, ts)) return
        val prefs = Prefs(ctx)
        prefs.lastPullSentTs = maxOf(pastMark(prefs.lastPullSentTs, System.currentTimeMillis(), ts), ts)
        text?.let { ClipFingerprints.remember(ctx, it) }
    }

    /**
     * The text copied at [ts] to every PC sharing the clipboard; a PC that has this copy gets it only [again]. History
     * lists the PCs it reached now. A PC that refused it is done with it too. Throws when none may have it.
     */
    suspend fun sendText(ctx: Context, text: String, sensitive: Boolean, ts: Long, again: Boolean = false): ClipPush {
        val node = Bridge.awaitNode() ?: error("Relay is not running")
        val sharing = sharingPcs(ctx)
        val had = if (again || ts <= 0) emptyList() else sharing.filter { marks.allHave(listOf(it), ts) }
        val sent = node.syncClipboard(text, sensitive, had)
        val answered = sent.reached + sent.refused
        answered.forEach { delivered(ctx, it, ts, text) }
        noteSent(ctx, text, sensitive, sent.reached)
        val missed = (sharing - had.toSet() - answered.toSet()).isNotEmpty()
        if (!missed) ClipFingerprints.remember(ctx, text)
        return ClipPush(missed, refused = sent.refused.isNotEmpty())
    }

    /** Text the PCs [ids] got, in History. */
    private fun noteSent(ctx: Context, text: String, sensitive: Boolean, ids: List<String>) {
        val names = ids.mapNotNull { Bridge.pcs.value.name(it) }
        if (names.isNotEmpty()) Timeline.add(clipTextEntry(names.joinToString(" and "), text, sensitive = sensitive))
    }

    fun handle(ctx: Context, peerId: String, wantImage: Boolean, auto: Boolean = false, pcChangedAgoMs: Long = 0) {
        if (!Prefs(ctx).pcFlag(peerId, "clipboard_sync")) return refuse(peerId, "Share clipboard is off for this PC on the phone")
        val power = ctx.getSystemService(PowerManager::class.java)
        val keyguard = ctx.getSystemService(KeyguardManager::class.java)
        val why = pullRefusal(power.isInteractive, keyguard.isKeyguardLocked, Settings.canDrawOverlays(ctx))
        if (why != null) return refuse(peerId, why)
        if (auto) return readByOverlay(ctx.applicationContext, peerId, wantImage, pcChangedAgoMs)
        val ok = runCatching {
            ctx.startActivity(
                Intent(ctx, PullClipActivity::class.java)
                    .putExtra("peer", peerId)
                    .putExtra("image", wantImage)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION or Intent.FLAG_ACTIVITY_NO_HISTORY),
            )
        }.onFailure { Log.w(PTAG, "PULL could not open its window: $it") }.isSuccess
        if (!ok) refuse(peerId, "Relay couldn't open a window on the phone")
    }

    /**
     * The automatic pull: a 1x1 almost invisible window takes focus for about 100 ms, asks only for the clip's copy
     * time, and reads the content only when there is something new to send. Measured on the realme: reads took
     * 60 to 160 ms over the launcher, YouTube, a game and a chat; the keyboard stayed up; a window with alpha 0
     * never gets focus, and a payment app that refuses overlays gives no focus (answered quietly).
     */
    private fun readByOverlay(app: Context, peerId: String, wantImage: Boolean, pcChangedAgoMs: Long) = withFocus(
        app,
        onNoFocus = { refuse(peerId, "Relay couldn't read the clipboard (no window focus)") },
        onNoWindow = { refuse(peerId, "Relay couldn't open a window on the phone") },
    ) { cm ->
        val desc = cm.primaryClipDescription
        val ts = desc?.timestamp ?: 0L
        val last = marks.last(peerId, Prefs(app).lastPullSentTs, copyTs = ts)
        // No content: only the copy time, its clock base, and the kinds of data, to diagnose "nothing arrives".
        Log.i(PTAG, "PULL auto: copyTs=$ts wall=${System.currentTimeMillis()} uptime=${SystemClock.elapsedRealtime()} lastSent=$last pcChangedAgo=$pcChangedAgoMs types=${(0 until (desc?.mimeTypeCount ?: 0)).map { desc!!.getMimeType(it) }}")
        when (autoPullVerdict(ts, System.currentTimeMillis(), last, pcChangedAgoMs)) {
            AutoVerdict.NOTHING -> refuse(peerId, "Nothing is copied on the phone")
            AutoVerdict.UNCHANGED -> {
                Log.i(PTAG, "PULL auto: nothing new")
                Bridge.scope.launch { runCatching { Bridge.awaitNode()?.answerClipboardUnchanged(peerId) } }
            }
            AutoVerdict.SEND -> {
                // Marked before the send: the next poll comes soon, often before a send is done.
                marks.mark(peerId, ts)
                answer(app, peerId, wantImage, auto = true) { marks.undo(peerId, ts) }
            }
        }
    }

    /**
     * The touches stopped a moment ago: read the clipboard once and send it to the PCs when it is new. Run from
     * [TouchWatch], so the window that takes focus appears once after a touch, not on a timer.
     */
    fun pushIfNew(app: Context) {
        val prefs = Prefs(app)
        if (!prefs.clipboardSync) return
        val power = app.getSystemService(PowerManager::class.java)
        val keyguard = app.getSystemService(KeyguardManager::class.java)
        if (pullRefusal(power.isInteractive, keyguard.isKeyguardLocked, Settings.canDrawOverlays(app)) != null) return
        withFocus(app, onNoFocus = { Log.i(PTAG, "PUSH no focus") }, onNoWindow = {}) { cm ->
            val ts = cm.primaryClipDescription?.timestamp ?: 0L
            val verdict = autoPullVerdict(ts, System.currentTimeMillis(), prefs.lastPullSentTs, 0)
            // Times only (no content): copy time vs. now gives the copy-to-read delay for the device checks.
            Log.i(PTAG, "PUSH read: copyTs=$ts now=${System.currentTimeMillis()} verdict=$verdict")
            if (verdict != AutoVerdict.SEND) return@withFocus
            val before = prefs.lastPullSentTs
            prefs.lastPullSentTs = ts
            val undo = { prefs.lastPullSentTs = pullMarkAfterUndo(prefs.lastPullSentTs, ts, before) }
            val clip = cm.primaryClip
            val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
            val uri = item?.uri
            val isImage = clip?.description?.hasMimeType("image/*") == true && uri != null
            val sensitive = clip?.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true
            if (isImage) {
                if (!prefs.clipboardImages) return@withFocus
                // The grant on the picture ends with this window: open it now, read it off the main thread.
                val stream = runCatching { app.contentResolver.openInputStream(uri!!) }.getOrNull()
                    ?: return@withFocus notSent(app, imageSendNotice("not a picture"))
                Log.i(PTAG, "PUSH sending a picture")
                Bridge.scope.launch {
                    val bytes = ClipImages.readPicture(stream) ?: return@launch notSent(app, imageSendNotice("not a picture"))
                    val attempt = pictureTries.next(ts)
                    // A retry goes only to the PCs that missed this copy.
                    val failed = ClipImages.pushPicture(app, bytes, { pictureTries.missing(ts, it) }) { pictureTries.delivered(ts, it) } ?: return@launch
                    // Only a lost link is tried again, a few times; anything else stays handled for this copy.
                    if (retryPicture(failed.kind, attempt)) undo() else Log.i(PTAG, "PUSH picture not sent: ${failed.kind}")
                    pushNotice(failed, attempt)?.let { notSent(app, it) }
                }
            } else {
                val text = item?.text?.toString()
                if (text.isNullOrEmpty() || (sensitive && !prefs.sendSensitive)) return@withFocus
                // The Keystore is asked off the main thread. What it is compared with is taken now, with the text: a text
                // that arrives from the PC meanwhile must not make this one look new.
                val last = ClipFingerprints.last(app)
                Bridge.scope.launch {
                    if (unchangedCheck(app, text, last)) return@launch
                    if (clipTooLong(text)) {
                        Log.i(PTAG, "PUSH text not sent: too long")
                        notifyInfo(app, "Couldn't send the clipboard", CLIP_TOO_LONG)
                        return@launch
                    }
                    Log.i(PTAG, "PUSH sending text${if (sensitive) "" else " ${text.length} chars"}")
                    runCatching {
                        val out = sendText(app, text, sensitive, ts)
                        if (autoRefusal.say(out.refused)) notifyInfo(app, "Couldn't send the clipboard", CLIP_REFUSED)
                        check(!out.missed) { "a PC missed it" }
                    }.onFailure { Log.w(PTAG, "PUSH text not sent: $it"); textFailed(ts, undo) }
                }
            }
        }
    }

    private fun notSent(app: Context, why: String) = notifyInfo(app, "Couldn't send the picture", why)

    /** A 1x1 almost invisible window takes focus for about 100 ms and runs [onFocus] with the clipboard manager. */
    private fun withFocus(app: Context, onNoFocus: () -> Unit, onNoWindow: () -> Unit, onFocus: (ClipboardManager) -> Unit) {
        val wm = app.getSystemService(WindowManager::class.java)
        val cm = app.getSystemService(ClipboardManager::class.java)
        val main = Handler(Looper.getMainLooper())
        main.post {
            var done = false
            val view = object : View(app) {
                override fun onWindowFocusChanged(hasFocus: Boolean) {
                    super.onWindowFocusChanged(hasFocus)
                    if (!hasFocus || done) return
                    done = true
                    try {
                        onFocus(cm)
                    } finally {
                        runCatching { wm.removeView(this) }
                    }
                }
            }
            val lp = WindowManager.LayoutParams(
                1, 1, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                    WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM,
                PixelFormat.TRANSLUCENT,
            ).apply {
                gravity = Gravity.START or Gravity.TOP
                alpha = 0.01f
                softInputMode = WindowManager.LayoutParams.SOFT_INPUT_STATE_UNCHANGED
            }
            val added = runCatching { wm.addView(view, lp) }.isSuccess
            if (!added) {
                done = true
                return@post onNoWindow()
            }
            // Taking focus: the window starts without it so it never appears to the app in front.
            lp.flags = lp.flags and WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE.inv()
            runCatching { wm.updateViewLayout(view, lp) }
            val started = SystemClock.elapsedRealtime()
            main.postDelayed({
                if (!done) {
                    done = true
                    Log.i(PTAG, "PULL auto: no focus after ${SystemClock.elapsedRealtime() - started} ms")
                    runCatching { wm.removeView(view) }
                    onNoFocus()
                }
            }, 2500)
        }
    }

    /** The clip on the phone, as an answer to the PC: text, a picture, or the reason there is none. */
    fun answer(app: Context, peerId: String, wantImage: Boolean, auto: Boolean = false, failed: () -> Unit = {}) {
        val prefs = Prefs(app)
        if (!prefs.pcFlag(peerId, "clipboard_sync")) return refuse(peerId, "Share clipboard is off for this PC on the phone")
        val clip = app.getSystemService(ClipboardManager::class.java).primaryClip
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val uri = item?.uri
        val isImage = clip?.description?.hasMimeType("image/*") == true && uri != null
        val text = if (isImage) null else item?.text?.toString()
        val ts = clip?.description?.timestamp ?: 0L
        val sensitive = clip?.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true
        when (val a = pullAction(!text.isNullOrEmpty(), isImage, wantImage, prefs.clipboardImages, sensitive, prefs.sendSensitive)) {
            // An automatic pull that was refused for this clip is done with it (its mark stays): asking again would only
            // repeat the refusal, and the notice, every few seconds.
            is PullAction.Refuse -> refuse(peerId, a.reason)
            PullAction.SendText -> {
                // Taken with the text, as in [pushIfNew].
                val last = ClipFingerprints.last(app)
                Bridge.scope.launch {
                    // Text the PC itself sent is stamped here a moment after the PC copied it, so the copy time alone
                    // can read as newer: an automatic pull never hands the PC its own text back.
                    if (auto && unchangedCheck(app, text!!, last)) {
                        Log.i(PTAG, "PULL auto: that text came from the PC, nothing new")
                        runCatching { Bridge.awaitNode()?.answerClipboardUnchanged(peerId) }
                        return@launch
                    }
                    if (clipTooLong(text!!)) {
                        refuse(peerId, CLIP_TOO_LONG)
                        return@launch
                    }
                    Log.i(PTAG, "PULL answering with text${if (sensitive) "" else " ${text.length} chars"}")
                    runCatching { (Bridge.awaitNode() ?: error("Relay is not running")).answerClipboardPull(peerId, text, sensitive) }
                        .onSuccess {
                            delivered(app, peerId, ts, text)
                            noteSent(app, text, sensitive, listOf(peerId))
                        }
                        .onFailure {
                            Log.w(PTAG, "PULL text not sent: $it")
                            // Refused: that PC is done with this copy, asking again would only be refused again.
                            if (refusedByPc(it)) delivered(app, peerId, ts, text) else failed()
                        }
                }
            }
            PullAction.SendImage -> {
                // The grant on the picture ends with this window: open it now, read it off the main thread.
                val stream = runCatching { app.contentResolver.openInputStream(uri!!) }.getOrNull()
                Log.i(PTAG, "PULL answering with a picture")
                Bridge.scope.launch {
                    val bytes = stream?.let { ClipImages.readPicture(it) }
                    if (bytes == null) {
                        refuse(peerId, "The copied picture couldn't be read")
                    } else {
                        val problem = ClipImages.sendPicture(app, bytes, requestedPeerId = peerId)
                        if (problem != null) refuse(peerId, problem.notice)
                        // Only a lost link is worth another try, as for text; anything else is about this picture.
                        if (problem?.kind == PictureFailure.NoLink) failed() else if (problem == null) delivered(app, peerId, ts, null)
                    }
                }
            }
        }
    }

    fun refuse(peerId: String, reason: String) {
        Log.i(PTAG, "PULL refused: $reason")
        Bridge.scope.launch { runCatching { Bridge.awaitNode()?.refuseClipboardPull(peerId, reason) } }
    }
}

/** See-through and short: takes focus, reads the clipboard, answers the PC and closes. */
class PullClipActivity : Activity() {
    private var done = false
    private val main = Handler(Looper.getMainLooper())

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        overridePendingTransition(0, 0)
        // Never leave the PC waiting if focus does not come.
        main.postDelayed({
            if (!done) {
                done = true
                PullClip.refuse(intent.getStringExtra("peer").orEmpty(), "Relay couldn't read the clipboard (no window focus)")
                finish()
            }
        }, 2500)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || done) return
        done = true
        main.removeCallbacksAndMessages(null)
        answer(applicationContext, intent.getStringExtra("peer").orEmpty(), intent.getBooleanExtra("image", false))
        finish()
        overridePendingTransition(0, 0)
    }

    private fun answer(app: Context, peerId: String, wantImage: Boolean) = PullClip.answer(app, peerId, wantImage)
}
