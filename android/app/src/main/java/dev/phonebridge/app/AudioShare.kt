package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.AudioManager
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.mutableStateOf
import dev.phonebridge.app.audio.AcceptStep
import dev.phonebridge.app.audio.AudioDirection
import dev.phonebridge.app.audio.AudioReason
import dev.phonebridge.app.audio.AudioSessions
import dev.phonebridge.app.audio.CaptureLifecycle
import dev.phonebridge.app.audio.acceptOrder
import dev.phonebridge.app.audio.VolumeJobs
import dev.phonebridge.app.audio.AudioSource
import dev.phonebridge.app.audio.AUDIO_GRACE_MS
import dev.phonebridge.app.audio.EndCause
import dev.phonebridge.app.audio.KeptFormat
import dev.phonebridge.app.audio.ResumeStep
import dev.phonebridge.app.audio.audioLocksNeeded
import dev.phonebridge.app.audio.resumeStep
import dev.phonebridge.app.audio.forwardFrame
import dev.phonebridge.app.audio.keepsCapture
import dev.phonebridge.app.audio.NoSoundHint
import dev.phonebridge.app.audio.endNotice
import dev.phonebridge.app.audio.refusalNotice
import dev.phonebridge.app.audio.resolveEnd
import dev.phonebridge.app.audio.sessionDetail
import dev.phonebridge.app.audio.sessionNoticeText
import dev.phonebridge.app.audio.PlayerAction
import dev.phonebridge.app.audio.NetworkBoost
import dev.phonebridge.app.audio.ShareEncoderKind
import dev.phonebridge.app.audio.StepTimes
import dev.phonebridge.app.audio.pickShareEncoder
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import uniffi.pb_ffi.AudioSink
import uniffi.pb_ffi.PbAudioEnd
import uniffi.pb_ffi.PbAudioOut
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.nativeOpusSupported

private const val TAG = "PhoneBridgeAudio"
/** How long the share waits for the phone to go silent before it answers the PC anyway. */
private const val SILENCE_WAIT_MS = 1_500L

const val AUDIO_SHARE_ID = 11
const val AUDIO_PLAY_ID = 12
const val AUDIO_NOTICE_ID = 13
private const val NO_SOUND_HINT_MS = 10_000L
private const val SOUND_WATCH_MS = 1000L

/** A PC asks for this phone's audio (`PbEvent.AudioRequest`). */
class AudioAsk(
    val id: ULong,
    val peer: String,
    val source: AudioSource,
    val sampleRate: Int,
    val channels: Int,
    /** The PC's id while it is paired, else empty: a hold is matched by it, never by the name (M10). */
    val peerId: String = "",
)

/**
 * The phone's audio sessions: phone to PC (capture, consented here) and PC to phone (playback,
 * consented on the PC). State changes come from the main thread (consent activity), the events
 * thread (node events) or the capture worker (source ended); methods are synchronized.
 * A session ends on Stop (either side), a link drop, or the sharing source ending.
 */
object AudioShare {
    val sessions = AudioSessions()

    /** The PC this phone's audio is going to, while it is (Home's card and the Stop button read it). */
    val sharingWith = mutableStateOf<String?>(null)

    /** What [sharingWith] is hearing. */
    val sharingSource = mutableStateOf(AudioSource.PLAYBACK)

    /** The PC whose audio plays on this phone, while it does. */
    val playingFrom = mutableStateOf<String?>(null)

    /** The session runs but nothing is heard: a call or another app has the microphone, or the sound. */
    val micSilenced = mutableStateOf(false)
    val playingPaused = mutableStateOf(false)

    /** Main thread. */
    private fun quiet(d: AudioDirection, now: Boolean) {
        val state = if (d == AudioDirection.PHONE_TO_PC) micSilenced else playingPaused
        if (state.value == now) return
        state.value = now
        // Not begun yet (a call was on already): the first notice says it.
        val peer = peerOf[d.ordinal] ?: return
        Log.i(TAG, "AUDIO $d ${if (now) "silent: a call or another app has it" else "heard again"}")
        PbService.instance?.let { notifySession(it, d, if (d == AudioDirection.PHONE_TO_PC) sharingSource.value else AudioSource.PLAYBACK, peer) }
    }

    /**
     * The PC this phone's capture is kept for after a dead link (muted, capturing, nothing sent), until it resumes,
     * is stopped or the grace ends. Home, Settings, the status line, the tile and the widget say so from this.
     */
    val heldFor = mutableStateOf<String?>(null)

    /** The id of the PC [heldFor] names (empty when it was not known): only that PC's fresh request takes the hold. */
    @Volatile private var heldForId: String = ""

    /** The held PC's id while a capture is held, else null (see [dev.phonebridge.app.audio.freshRequestTakesHold]). */
    fun heldPcId(): String? = if (heldFor.value == null) null else heldForId

    /** Notification, tile and widget read [heldFor] and the share state: redraw them when either changes. */
    private fun redraw() { PbService.instance?.updateStatus() }

    /** This phone's audio goes to PC [id], or a capture is held for it. */
    fun sharesWith(id: String): Boolean =
        (sharingWith.value != null && peerIdOf[AudioDirection.PHONE_TO_PC.ordinal] == id) || heldPcId() == id

    /** Either direction's PC, for the "Connected" answer. */
    fun activePeer(): String? = sharingWith.value ?: playingFrom.value

    private val startedAt = LongArray(AudioDirection.entries.size)
    private val peerOf = arrayOfNulls<String>(AudioDirection.entries.size)
    internal val peerIdOf = arrayOfNulls<String>(AudioDirection.entries.size)

    private val out = AtomicReference<PbAudioOut?>(null)
    @Volatile private var player: AudioPlayer? = null
    private var focus: PlaybackFocus? = null
    private var streamer: AudioCapture? = null
    private var tone: Thread? = null
    private var encoder: ShareEncoder? = null

    /** The running capture's format; after a dead link, [kept] holds it while the capture waits for the PC. */
    private var format: KeptFormat? = null
    private var kept: KeptFormat? = null
    private val graceEnd = Runnable { synchronized(this) { releaseKept(expired = true) } }

    /** Debug builds only, set over adb: "mediacodec" sends with Android's encoder instead of Relay's, to compare them. */
    @Volatile var debugEncoder: String? = null

    /** Relay's network threads (the library's runtime workers), read once when the node starts. */
    @Volatile var networkThreads: List<Int> = emptyList()

    /** Off only in debug builds over adb, to compare: Relay's network threads run at audio priority during a share. */
    @Volatile var netBoostOn = true

    private val netBoost = NetworkBoost(
        get = { android.os.Process.getThreadPriority(it) },
        set = { tid, p -> android.os.Process.setThreadPriority(tid, p) },
    )

    /** How a share's capture reaches the PC: Opus from Relay's encoder or Android's, else PCM as it is. */
    private class ShareEncoder(private val native: Boolean, private val media: OpusEncoder?) {
        val codec: UInt get() = if (native || media != null) 1u else 0u
        val name: String get() = if (native) "native" else if (media != null) "mediacodec" else "pcm"
        val droppedFrames: Long get() = media?.droppedFrames ?: 0L

        fun send(o: PbAudioOut, buf: ByteArray, len: Int) = when {
            native -> o.sendPcm(buf.copyOf(len))
            media != null -> media.encode(buf, len) { o.sendFrame(it) }
            else -> o.sendFrame(buf.copyOf(len))
        }

        fun release() {
            media?.release()
        }
    }

    private fun openEncoder(a: AudioAsk): ShareEncoder =
        when (pickShareEncoder(debugEncoder, nativeOpusSupported(a.sampleRate.toUInt(), a.channels.toUInt()))) {
            ShareEncoderKind.NATIVE -> ShareEncoder(true, null)
            ShareEncoderKind.MEDIACODEC -> ShareEncoder(false, OpusEncoder.create(a.sampleRate, a.channels))
        }

    /** The slowest level and send steps of the running share, for its log line. Capture (or tone) thread only. */
    private val stepTimes = StepTimes()

    /**
     * Sends one capture frame to the PC, at the level the phone's volume keys set. The send step is the whole call
     * into Relay's library (with Android's encoder it includes that encoder's wait).
     */
    private fun send(o: PbAudioOut, enc: ShareEncoder, buf: ByteArray, len: Int, channels: Int) {
        val began = System.nanoTime()
        PhoneSpeaker.applyLevel(buf, len, channels)
        val levelled = System.nanoTime()
        enc.send(o, buf, len)
        stepTimes.note(StepTimes.Step.LEVEL, (levelled - began) / 1000)
        stepTimes.note(StepTimes.Step.SEND, (System.nanoTime() - levelled) / 1000)
    }
    private var locks: AudioSessionLocks? = null

    /** Debug builds only, set over adb: send a test tone instead of asking and capturing. */
    @Volatile var debugTone = false
    private var captureSource: AudioSource? = null
    /** The running capture's end, decided once (see [CaptureLifecycle]). */
    private var lifecycle: CaptureLifecycle? = null
    /** A capture's own end is acted on here, never on the capture thread (which a stop may be joining). */
    private val ends = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-audio-end") }

    /** Set when our own source ended; read when the node reports the end. */
    @Volatile private var endOverride: EndCause? = null

    private val main = Handler(Looper.getMainLooper())
    private val heardSound = AtomicBoolean(false)
    private var noSound: NoSoundHint? = null

    /** Whether the PC had a live session when the notice was last drawn (so a drop or a return redraws it). */
    private var shownLinked = true

    private fun linkedNow() = Bridge.liveSessions.intValue > 0

    /** Once a second, away from the capture thread: whether to say that nothing is reaching the PC. */
    private val soundWatch = object : Runnable {
        override fun run() {
            synchronized(this@AudioShare) {
                val hint = noSound ?: return
                val ctx = PbService.instance ?: return
                val playing = ctx.getSystemService(AudioManager::class.java).isMusicActive
                val changed = hint.onTick(SystemClock.elapsedRealtime(), heardSound.getAndSet(false), playing)
                val peer = sharingWith.value
                val linked = linkedNow()
                if ((changed || linked != shownLinked) && peer != null) {
                    Log.i(TAG, "AUDIO nothing captured while a player is open: ${hint.showing}")
                    notifySession(ctx, AudioDirection.PHONE_TO_PC, sharingSource.value, peer, hint.showing)
                }
                main.postDelayed(this, SOUND_WATCH_MS)
            }
        }
    }

    /** Frames of a PC to phone session; dropped until the player exists. */
    val sink = object : AudioSink {
        private var seen = 0L

        override fun onFrame(frame: ByteArray) {
            val p = player
            p?.push(frame)
            if (++seen % 1500 == 0L && p != null) { // about every 10 s
                Log.i(TAG, "AUDIO playing ${Bridge.node?.audioRxStats()} buffered_ms=${p.bufferedMs} dropped_ms=${p.droppedMs} underruns=${p.underruns}")
            }
        }
    }

    /** Before the projection token is created (Android 14): claim the direction and enter the service type. */
    @Synchronized
    fun prepare(a: AudioAsk): AudioReason? {
        if (!sessions.tryBegin(AudioDirection.PHONE_TO_PC)) return AudioReason.BUSY
        val svc = PbService.instance
        if (svc == null || !svc.enterAudio(a.source)) {
            sessions.end(AudioDirection.PHONE_TO_PC)
            return AudioReason.UNAVAILABLE
        }
        captureSource = a.source
        return null
    }

    /** Claims the direction for the helper, which needs no service type: nothing runs in this process but a socket. */
    @Synchronized
    fun prepareHelper(): AudioReason? =
        if (sessions.tryBegin(AudioDirection.PHONE_TO_PC)) null else AudioReason.BUSY

    /**
     * Start capturing (after [prepare] and, for playback, the projection; or after [prepareHelper]
     * with [helper]) and tell the PC.
     */
    @Synchronized
    fun launch(ctx: Context, a: AudioAsk, projection: MediaProjection?, helper: Boolean = false) {
        endOverride = null
        val app = ctx.applicationContext
        var frames = 0L
        stepTimes.take() // the last share's partial window is not this one's
        val enc = openEncoder(a)
        encoder = enc
        val deliver = { buf: ByteArray, len: Int ->
            val o = out.get()
            forwardFrame(o, send = { send(it, enc, buf, len, a.channels) }, closed = { it.ended() }, drop = { out.compareAndSet(it, null) })
            if (++frames % (10_000 / AudioStreamer.FRAME_MS) == 0L) {
                Log.i(TAG, "AUDIO sharing captured_frames=$frames max_frame_gap_ms=${streamer?.takeMaxFrameGapMs()} loop=${streamer?.takeLoopWindow()} encoder=${enc.name} encoder_dropped=${enc.droppedFrames} ${stepTimes.take()} ${o?.statsLine()}")
            }
        }
        val lc = CaptureLifecycle().also { lifecycle = it }
        val s: AudioCapture = if (helper) {
            HelperCapture(app, a.sampleRate, a.channels, onEnded = { reason -> sourceEnded(lc, reason) }, onFrame = deliver)
        } else {
            AudioStreamer(
                app, a.source, projection, a.sampleRate, a.channels,
                onEnded = { reason -> sourceEnded(lc, reason) },
                onSilenced = { quiet(AudioDirection.PHONE_TO_PC, it) },
                onLevel = { silent ->
                    if (!silent) heardSound.set(true)
                    if (PhoneSpeaker.onFrame(app, silent)) {
                        notice(app, "This phone can't stay silent while sharing", "Muting it also silences what Relay captures, so the speaker stays on.")
                    }
                },
                onFrame = deliver,
            )
        }
        val r = s.start()
        if (!r.ok) {
            s.stop()
            abort(a, r.reason ?: AudioReason.UNAVAILABLE, teardown = true)
            return
        }
        streamer = s
        format = KeptFormat(a.sampleRate, a.channels)
        // As early as it can be: the sound must not be heard here once the user has said yes.
        // The helper's route already keeps the speaker silent, and the real volume bar sets the level.
        // Through the volume queue, so it never overtakes a restore still queued from the share before. The
        // PC hears "yes" once the phone is silent, or after SILENCE_WAIT_MS; nothing waits on this (main) thread.
        if (a.source == AudioSource.PLAYBACK && !helper) {
            val answered = java.util.concurrent.atomic.AtomicBoolean(false)
            val answer = { silenced: Boolean, waitedMs: Long ->
                if (acceptOrder(silenced, waitedMs, SILENCE_WAIT_MS) == AcceptStep.ANSWER && answered.compareAndSet(false, true)) {
                    if (!silenced) Log.w(TAG, "AUDIO silencing still queued after $SILENCE_WAIT_MS ms; sharing goes on")
                    synchronized(this) {
                        // Stopped or replaced meanwhile: that capture is gone.
                        if (lifecycle === lc) completeLaunch(app, a, enc, helper)
                    }
                }
            }
            val queuedAt = SystemClock.elapsedRealtime()
            VolumeJobs.shared.submit {
                PhoneSpeaker.begin(app, AudioStreamer.FRAME_MS)
                answer(true, SystemClock.elapsedRealtime() - queuedAt)
            }
            main.postDelayed({ answer(false, SILENCE_WAIT_MS) }, SILENCE_WAIT_MS)
            return
        }
        completeLaunch(ctx, a, enc, helper)
    }

    /** The PC is told "yes" and the share is shown: the part of [launch] that follows the silencing. */
    private fun completeLaunch(ctx: Context, a: AudioAsk, enc: ShareEncoder, helper: Boolean) {
        val o = Bridge.node?.answerAudioAccept(a.id, a.sampleRate.toUInt(), a.channels.toUInt(), enc.codec)
        if (o == null) {
            // The question timed out or the PC left meanwhile.
            teardownCapture()
            return
        }
        out.set(o)
        sharingSource.value = a.source

        began(AudioDirection.PHONE_TO_PC, a.peer, a.peerId)
        notifySession(ctx, AudioDirection.PHONE_TO_PC, a.source, a.peer)
        if (a.source == AudioSource.PLAYBACK) {
            noSound = NoSoundHint(NO_SOUND_HINT_MS)
            heardSound.set(false)
            main.postDelayed(soundWatch, SOUND_WATCH_MS)
        }
        Log.i(TAG, "AUDIO phone to PC started source=${a.source} helper=$helper encoder=${enc.name}")
    }

    /**
     * The PC's retry after a dead link (pb-ffi checked it is the same PC, within the grace): hand the kept capture
     * to the new session at once. Android is not asked again and the phone stays as silent as it was. With nothing
     * kept (stopped, or the grace ran out here first), the retry is refused without a word.
     */
    @Synchronized
    fun resumeKept(e: PbEvent.AudioRequest, blockedByNever: Boolean) {
        val node = Bridge.node ?: return
        val enc = encoder
        if (enc == null || resumeStep(blockedByNever, kept, e.sampleRate.toInt(), e.channels.toInt(), encoderReady = true) == ResumeStep.RefuseAndRelease) {
            // Whatever it was (another format, a PC set to Never, nothing kept), the capture cannot serve this PC: let it
            // go so the phone is not left muted for the rest of the grace.
            releaseKept(expired = false)
            node.answerAudioRefuse(e.id, AudioReason.DECLINED.code.toUByte())
            Log.i(TAG, "AUDIO resume refused: nothing kept that fits")
            return
        }
        main.removeCallbacks(graceEnd)
        val o = node.answerAudioAccept(e.id, e.sampleRate, e.channels, enc.codec)
        if (o == null) {
            releaseKept(expired = true)
            return
        }
        kept = null
        heldFor.value = null
        heldForId = ""
        out.set(o)
        val ctx = PbService.instance
        // pb-ffi checked this is the same PC as before: its id is the one the share was held for.
        began(AudioDirection.PHONE_TO_PC, e.peerName, e.peerId)
        redraw()
        if (ctx != null) notifySession(ctx, AudioDirection.PHONE_TO_PC, captureSource ?: AudioSource.PLAYBACK, e.peerName)
        if (captureSource == AudioSource.PLAYBACK) {
            noSound = NoSoundHint(NO_SOUND_HINT_MS)
            heardSound.set(false)
            main.postDelayed(soundWatch, SOUND_WATCH_MS)
        }
        AppLog.event("events", "audio_resumed", "direction" to "phone_to_pc")
        Log.i(TAG, "AUDIO phone to PC resumed after a dead link")
    }

    /** A share the user starts replaces a capture kept for a retry (it would hold the direction). */
    @Synchronized
    fun dropKept() {
        if (kept != null) releaseKept(expired = false)
    }

    /** The link died: keep capturing (nothing is sent) and stay silent, for the PC's retry, until [AUDIO_GRACE_MS]. */
    private fun hold(ctx: Context?, peer: String?, peerId: String?) {
        kept = format
        heldForId = peerId.orEmpty()
        heldFor.value = peer ?: "the PC"
        out.set(null)
        // finished() let the locks go; the phone must stay reachable for the PC's retry.
        locks?.acquire()
        main.removeCallbacks(soundWatch)
        noSound = null
        main.postDelayed(graceEnd, AUDIO_GRACE_MS)
        if (ctx != null) holdNotice(ctx)
        redraw()
        AppLog.event("events", "audio_held", "direction" to "phone_to_pc")
        Log.i(TAG, "AUDIO phone to PC held for the PC's retry (link down)")
    }

    private fun releaseKept(expired: Boolean) {
        if (kept == null) return
        val ctx = PbService.instance
        teardownCapture()
        if (!audioLocksNeeded(sharingWith.value != null, playingFrom.value != null, kept != null)) locks?.release()
        ctx?.getSystemService(NotificationManager::class.java)?.cancel(AUDIO_SHARE_ID)
        redraw()
        Log.i(TAG, "AUDIO kept capture released (expired=$expired)")
        if (expired && ctx != null) endNotice(EndCause.LINK_LOST, AudioDirection.PHONE_TO_PC)?.let { notice(ctx, "Audio stopped", it) }
    }

    /** While the capture waits for the PC: says so, and Stop releases it. */
    internal fun holdNotice(ctx: Context) {
        val stop = PendingIntent.getBroadcast(
            ctx, 60 + AudioDirection.PHONE_TO_PC.wire,
            Intent(ctx, AudioReceiver::class.java).putExtra("dir", AudioDirection.PHONE_TO_PC.wire),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val text = "The connection to the PC was lost. Relay waits about 2 and a half minutes for it to come back; nothing is sent meanwhile."
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val n = Notification.Builder(ctx, askChannel(nm))
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Waiting for the PC")
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            // Android 14 and later let the person swipe an ongoing notification away; while the capture is held that
            // would leave no Stop anywhere, so a swipe puts it back (AudioReceiver, ACTION_RESHOW).
            .setDeleteIntent(
                PendingIntent.getBroadcast(
                    ctx, 70 + AudioDirection.PHONE_TO_PC.wire,
                    Intent(ctx, AudioReceiver::class.java).setAction(AudioReceiver.ACTION_RESHOW),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .setContentIntent(openRelay(ctx))
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(AUDIO_SHARE_ID, n)
    }

    /** The "Waiting for the PC" notification was swiped away while the capture is still held: show it again. */
    @Synchronized
    fun reshowHold(ctx: Context) {
        if (kept != null) holdNotice(ctx)
    }

    /** Debug builds only ([debugTone]): the real path from accept onward, with a tone as the source. */
    @Synchronized
    fun launchTone(ctx: Context, a: AudioAsk) {
        if (!sessions.tryBegin(AudioDirection.PHONE_TO_PC)) return
        val enc = openEncoder(a)
        val o = Bridge.node?.answerAudioAccept(a.id, a.sampleRate.toUInt(), a.channels.toUInt(), enc.codec)
        if (o == null) {
            enc.release()
            sessions.end(AudioDirection.PHONE_TO_PC)
            return
        }
        out.set(o)
        val app = ctx.applicationContext
        VolumeJobs.shared.submit { PhoneSpeaker.begin(app, AudioStreamer.FRAME_MS) }
        began(AudioDirection.PHONE_TO_PC, a.peer, a.peerId)
        notifySession(ctx, AudioDirection.PHONE_TO_PC, a.source, a.peer)
        tone = Thread({
            val bytes = a.sampleRate * 2 * a.channels * AudioStreamer.FRAME_MS / 1000
            val samples = bytes / 2 / a.channels
            val buf = ByteArray(bytes)
            var n = 0L
            var frames = 0L
            val start = android.os.SystemClock.elapsedRealtime()
            try {
                while (!Thread.currentThread().isInterrupted) {
                    for (i in 0 until samples) {
                        val v = (kotlin.math.sin(n++ % 109 / 109.0 * 2 * Math.PI) * 800).toInt()
                        for (c in 0 until a.channels) {
                            val at = (i * a.channels + c) * 2
                            buf[at] = v.toByte()
                            buf[at + 1] = (v shr 8).toByte()
                        }
                    }
                    send(o, enc, buf, bytes, a.channels)
                    frames++
                    if (frames % (10_000 / AudioStreamer.FRAME_MS) == 0L) Log.i(TAG, "AUDIO tone frames=$frames ${o.statsLine()}")
                    val due = start + frames * AudioStreamer.FRAME_MS
                    val wait = due - android.os.SystemClock.elapsedRealtime()
                    if (wait > 0) Thread.sleep(wait)
                }
            } catch (_: Exception) {
            }
            enc.release()
        }, "pb-audio-tone").apply { start() }
        Log.i(TAG, "AUDIO test tone to the PC started")
    }

    /** Could not start: the PC gets the reason, the user gets what to do next. */
    @Synchronized
    fun abort(a: AudioAsk, reason: AudioReason, teardown: Boolean) {
        Bridge.node?.answerAudioRefuse(a.id, reason.code.toUByte())
        // Only when this request claimed the direction: a BUSY refusal must not touch the running session.
        if (teardown) teardownCapture()
        val ctx = PbService.instance ?: return
        if (reason != AudioReason.DECLINED) notice(ctx, "Audio was not shared", refusalNotice(reason, a.source))
        Log.i(TAG, "AUDIO request refused reason=$reason")
    }

    /** Stop pressed in the app or the notification. */
    @Synchronized
    fun stop(direction: AudioDirection) {
        val node = Bridge.node
        if (node == null || !node.stopAudio(direction.wire.toUByte())) ended(direction, EndCause.LOCAL_STOP)
    }

    /** Focus changed or headphones were unplugged while PC audio plays. */
    private fun onFocus(action: PlayerAction) {
        val p = player ?: return
        when (action) {
            PlayerAction.Play -> {
                p.setGain(1f)
                quiet(AudioDirection.PC_TO_PHONE, false)
            }
            PlayerAction.Pause -> {
                p.setGain(0f)
                quiet(AudioDirection.PC_TO_PHONE, true)
            }
            is PlayerAction.Duck -> p.setGain(action.gain)
            is PlayerAction.End -> {
                Log.i(TAG, "AUDIO PC to phone ended by the phone: focus lost or headphones unplugged")
                stop(AudioDirection.PC_TO_PHONE)
                PbService.instance?.let { notice(it, "PC audio stopped", "${action.why} Start it again from the PC.") }
            }
        }
    }

    @Synchronized
    fun stopAll() {
        // The service is going: its captures end behind the main thread.
        releaseBehind = true
        for (d in AudioDirection.entries) {
            if (!sessions.isActive(d)) continue
            stop(d)
            // The node is going away: its "ended" event may never arrive, and the recorder must not outlive the service.
            if (sessions.isActive(d)) ended(d, EndCause.LOCAL_STOP)
        }
        releaseBehind = false
    }

    private var releaseBehind = false

    /**
     * The capture ended by itself (projection closed, read error). Worker thread: it must not wait for this
     * object's lock, which a stop holds while it joins the worker. A quiet player never ends a share.
     */
    private fun sourceEnded(lc: CaptureLifecycle, reason: AudioReason?) {
        if (!lc.onSourceEnded()) return // a stop is already tearing this capture down
        Log.i(TAG, "AUDIO capture ended by itself: $reason")
        AppLog.event("events", "audio_capture_ended", "reason" to reason?.name)
        ends.execute {
            synchronized(this) {
                if (lifecycle !== lc) return@execute // that capture is gone; never stop the next one
                endOverride = EndCause.SOURCE_ENDED
                stop(AudioDirection.PHONE_TO_PC)
            }
        }
    }

    @Synchronized
    fun onEvent(e: PbEvent) {
        when (e) {
            is PbEvent.AudioEnded -> {
                val d = AudioDirection.fromWire(e.direction.toInt()) ?: return
                val cause = if (d == AudioDirection.PHONE_TO_PC) resolveEnd(causeOf(e.cause), endOverride) else causeOf(e.cause)
                ended(d, cause)
            }
            is PbEvent.AudioStarted -> if (e.direction.toInt() == AudioDirection.PC_TO_PHONE.wire) startPlayback(e)
            is PbEvent.AudioAskEnded -> {
                // Exactly this question's notification (e7): another PC's question may still be waiting.
                PbService.instance?.getSystemService(NotificationManager::class.java)
                    ?.cancel(askNoteId(dev.phonebridge.app.devices.ConsentKind.Audio, e.id))
                AudioConsentActivity.closeFor(e.id)
            }
            is PbEvent.AudioRefused -> {
                val ctx = PbService.instance ?: return
                val src = if (e.source.toInt() == 1) AudioSource.MICROPHONE else AudioSource.PLAYBACK
                notice(ctx, "Audio was not shared", refusalNotice(AudioReason.fromCode(e.reason.toInt()), src))
            }
            else -> {}
        }
    }

    private fun startPlayback(e: PbEvent.AudioStarted) {
        // Whatever comes of it, the PC said yes: Home stops waiting for one.
        dev.phonebridge.app.ui.home.PhoneStarts.pcAudioAnswered(e.peerId)
        val ctx = PbService.instance ?: return
        if (!sessions.tryBegin(AudioDirection.PC_TO_PHONE)) {
            // Phone audio is shared to a PC (one share at a time): the PC must not think this one plays.
            Log.i(TAG, "AUDIO PC audio refused: phone audio is being shared")
            Bridge.node?.stopAudio(AudioDirection.PC_TO_PHONE.wire.toUByte())
            notice(ctx, "PC audio did not start", "This phone's audio is being shared with a PC. Stop that first, then start PC audio again.")
            return
        }
        lateinit var p: AudioPlayer
        p = AudioPlayer(e.sampleRate.toInt(), e.channels.toInt()) {
            // The writer thread: never wait for this object's lock here (the end path joins that thread).
            ends.execute {
                synchronized(this) {
                    // Only this player's share: a newer one must not be stopped by an old writer.
                    if (player === p) stop(AudioDirection.PC_TO_PHONE)
                }
            }
        }
        if (!p.start()) {
            sessions.end(AudioDirection.PC_TO_PHONE)
            notice(ctx, "PC audio did not start", "Relay couldn't open this phone's audio output. Close other apps that use it, then ask again from the PC.")
            Bridge.node?.stopAudio(AudioDirection.PC_TO_PHONE.wire.toUByte())
            return
        }
        val f = PlaybackFocus(ctx) { action -> onFocus(action) }
        if (!f.start()) {
            p.stop()
            p.release()
            sessions.end(AudioDirection.PC_TO_PHONE)
            notice(ctx, "PC audio did not start", "Another app or a call is using this phone's audio. Try again when it ends.")
            Bridge.node?.stopAudio(AudioDirection.PC_TO_PHONE.wire.toUByte())
            return
        }
        focus = f
        player = p
        began(AudioDirection.PC_TO_PHONE, e.peerName, e.peerId)
        notifySession(ctx, AudioDirection.PC_TO_PHONE, AudioSource.PLAYBACK, e.peerName)
        Log.i(TAG, "AUDIO PC to phone started")
    }

    private fun ended(d: AudioDirection, cause: EndCause) {
        val ctx = PbService.instance
        val peer = peerOf[d.ordinal]
        val peerId = peerIdOf[d.ordinal]
        finished(d)
        when (d) {
            AudioDirection.PHONE_TO_PC -> {
                val src = captureSource
                if (keepsCapture(cause, streamer != null)) {
                    hold(ctx, peer, peerId)
                    return
                }
                teardownCapture()
                ctx?.getSystemService(NotificationManager::class.java)?.cancel(AUDIO_SHARE_ID)
                Log.i(TAG, "AUDIO phone to PC ended ($cause, source=$src)")
                // Kept in Relay's own log, which outlives the system log: a share that ends must say why.
                AppLog.event("events", "audio_ended", "direction" to "phone_to_pc", "cause" to cause.name)
            }
            AudioDirection.PC_TO_PHONE -> {
                player?.let {
                    Log.i(TAG, "AUDIO playback ended: dropped ${it.droppedMs} ms, ${it.underruns} underruns")
                    // Its release waits for the player's thread: behind a stopping service.
                    val end = {
                        it.stop()
                        it.release()
                    }
                    if (releaseBehind) ends.execute { end() } else end()
                }
                player = null
                focus?.stop()
                focus = null
                sessions.end(d)
                ctx?.getSystemService(NotificationManager::class.java)?.cancel(AUDIO_PLAY_ID)
                Log.i(TAG, "AUDIO PC to phone ended ($cause)")
            }
        }
        if (ctx != null) endNotice(cause, d)?.let { notice(ctx, "Audio stopped", it) }
    }

    /** A session is up: Home shows it until [finished]. */
    private fun began(d: AudioDirection, peer: String, peerId: String = "") {
        val app = PbService.instance
        if (app != null) {
            val l = locks ?: AudioSessionLocks(app).also { locks = it }
            l.acquire()
        }
        if (netBoostOn) {
            val raised = netBoost.raise(networkThreads, android.os.Process.THREAD_PRIORITY_AUDIO)
            if (raised.isNotEmpty()) Log.i(TAG, "AUDIO network threads $raised raised to audio priority")
        }
        startedAt[d.ordinal] = System.currentTimeMillis()
        peerOf[d.ordinal] = peer
        peerIdOf[d.ordinal] = peerId
        if (d == AudioDirection.PHONE_TO_PC) sharingWith.value = peer else playingFrom.value = peer
    }

    /** The session is over: leave Home and write the Timeline entry (who, which way, how long; never audio). */
    private fun finished(d: AudioDirection) {
        val peer = peerOf[d.ordinal]
        val peerId = peerIdOf[d.ordinal]
        val began = startedAt[d.ordinal]
        peerOf[d.ordinal] = null
        peerIdOf[d.ordinal] = null
        startedAt[d.ordinal] = 0
        if (d == AudioDirection.PHONE_TO_PC) sharingWith.value = null else playingFrom.value = null
        if (d == AudioDirection.PC_TO_PHONE) playingPaused.value = false
        // A capture kept for the PC's retry (PC audio ending meanwhile must not drop the locks it needs) holds the locks.
        if (!audioLocksNeeded(sharingWith.value != null, playingFrom.value != null, kept != null)) {
            locks?.release()
            netBoost.lower()
        }
        if (peer == null || began == 0L) return
        val dir = if (d == AudioDirection.PHONE_TO_PC) TlDir.ToPc else TlDir.ToPhone
        val who = if (peerId == null) peer else Bridge.shownName(peerId, peer)
        Timeline.add(audioEntry(who, dir, audioTitle(dir), (System.currentTimeMillis() - began) / 1000))
    }

    private fun teardownCapture() {
        kept = null
        micSilenced.value = false
        heldFor.value = null
        heldForId = ""
        format = null
        main.removeCallbacks(graceEnd)
        lifecycle?.beginTeardown()
        lifecycle = null
        val src = captureSource
        main.removeCallbacks(soundWatch)
        noSound = null
        tone?.interrupt()
        tone = null
        PbService.instance?.let { svc -> VolumeJobs.shared.submit { PhoneSpeaker.restore(svc) } }
        // Held here, so a release that runs late never touches the next share's capture.
        val oldStreamer = streamer
        val oldEncoder = encoder
        streamer = null
        encoder = null
        // The encoder after the capture thread stopped: that thread is its only user.
        val release = {
            oldStreamer?.stop()
            oldEncoder?.release()
        }
        if (releaseBehind) ends.execute { release() } else release()
        out.set(null)
        captureSource = null
        endOverride = null
        if (src != null) PbService.instance?.leaveAudio(src)
        sessions.end(AudioDirection.PHONE_TO_PC)
        // finished() ran before this while a capture was still kept (a Stop, stopAll or the source ending during a hold),
        // so it left the locks and the raised network threads alone: nothing else lets them go. Both are idempotent.
        if (!audioLocksNeeded(sharingWith.value != null, playingFrom.value != null, kept = false)) {
            locks?.release()
            netBoost.lower()
        }
        redraw()
    }

    private fun causeOf(c: PbAudioEnd): EndCause = when (c) {
        is PbAudioEnd.PeerStopped -> EndCause.PEER_STOPPED
        is PbAudioEnd.LocalStop -> EndCause.LOCAL_STOP
        is PbAudioEnd.LinkLost -> EndCause.LINK_LOST
        is PbAudioEnd.LinkDown -> EndCause.LINK_DOWN
        is PbAudioEnd.Violation -> EndCause.VIOLATION
        is PbAudioEnd.WriteFailed -> EndCause.WRITE_FAILED
    }

    private fun notice(ctx: Context, title: String, text: String) {
        val n = Notification.Builder(ctx, "events")
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            .infoNote(ctx, text)
            .setContentIntent(openRelay(ctx))
            .build()
        ctx.getSystemService(NotificationManager::class.java).notify(AUDIO_NOTICE_ID, n)
    }

    /** The persistent indicator with Stop, for every active session. */
    internal fun notifySession(ctx: Context, d: AudioDirection, source: AudioSource, peer: String, noSound: Boolean = false) {
        shownLinked = linkedNow()
        val stop = PendingIntent.getBroadcast(
            ctx, 60 + d.wire, Intent(ctx, AudioReceiver::class.java).putExtra("dir", d.wire),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val quiet = if (d == AudioDirection.PHONE_TO_PC) micSilenced.value else playingPaused.value
        val detail = sessionDetail(d, peer, noSound, shownLinked, quiet)
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val n = Notification.Builder(ctx, askChannel(nm))
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(sessionNoticeText(d, source, quiet))
            .setContentText(detail)
            .setStyle(Notification.BigTextStyle().bigText(detail))
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .setContentIntent(openRelay(ctx))
            .build()
        ctx.getSystemService(NotificationManager::class.java)
            .notify(if (d == AudioDirection.PHONE_TO_PC) AUDIO_SHARE_ID else AUDIO_PLAY_ID, n)
    }
}

/** "Stop" on an audio notification. */
class AudioReceiver : BroadcastReceiver() {
    companion object {
        /** The held capture's notification was swiped away: show it again while the capture is still held. */
        const val ACTION_RESHOW = "dev.phonebridge.app.AUDIO_RESHOW"
    }

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == ACTION_RESHOW) {
            AudioShare.reshowHold(context)
            return
        }
        val d = AudioDirection.fromWire(intent.getIntExtra("dir", -1)) ?: return
        AudioShare.stop(d)
        // A fresh process (the old one died) has nothing to stop; the stale bar must still go.
        context.getSystemService(NotificationManager::class.java)
            .cancel(if (d == AudioDirection.PHONE_TO_PC) AUDIO_SHARE_ID else AUDIO_PLAY_ID)
        // Nor does it have a service to put the volume back: the share this bar belonged to may have muted the phone.
        if (PbService.instance == null) restoreVolumeOutsideService(context)
    }
}
