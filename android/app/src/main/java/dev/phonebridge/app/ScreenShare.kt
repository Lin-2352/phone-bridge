package dev.phonebridge.app

import android.content.Context
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Log
import android.view.Display
import android.view.Surface
import android.view.WindowManager
import androidx.compose.runtime.mutableStateOf
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import java.nio.ByteBuffer
import java.nio.ByteOrder
import uniffi.pb_ffi.PbScreen
import uniffi.pb_ffi.PbScreenAccept
import uniffi.pb_ffi.ScreenListener
import uniffi.pb_ffi.chooseCodec
import uniffi.pb_ffi.fitSize
import uniffi.pb_ffi.nextCodec

private const val TAG = "PhoneBridge"
private const val FLAG_KEY: UByte = 1u
private const val FLAG_CONFIG: UByte = 2u
/** After a dropped link the capture stays (paused) this long for a resume. */
private const val RESUME_GRACE_MS = 30_000L
/** Step-down size (720-class) and frame rate. */
private const val STEP_DOWN_LONG = 1280
private const val STEP_DOWN_FPS = 15
/** Step down below this much free memory (spec: 1.2 GB) and back up above 1.6 GB. */
private const val STEP_DOWN_FREE = 1_200L * 1_048_576
private const val STEP_UP_FREE = 1_600L * 1_048_576
private const val STEP_UP_CHECK_MS = 30_000L
/** Frames per second encoded (the 120 Hz panel is capped to this). */
private const val FPS = 60
/** QP ceiling: fast motion degrades in size, never in blocks. */
private const val QP_MAX = 38

/** What the PC asked for. */
data class ScreenAsk(
    val id: ULong,
    val peer: String,
    val maxLong: Int,
    val sharp: Boolean,
    val dim: Boolean,
    val codecs: List<Int>,
    /** The PC's id, to read its Control permission (empty when unknown). */
    val peerId: String = "",
)

/**
 * The phone's screen into the hardware encoder: a virtual display renders
 * straight into the encoder's input surface (no copies); each encoded unit
 * goes to [PbScreen], which paces it to the PC.
 */
class ScreenCapture(
    private val ctx: Context,
    private val projection: MediaProjection,
    private var ask: ScreenAsk,
) {
    private val caps = EncoderCaps.get()
    private val thread = HandlerThread("pb-screen").apply { start() }
    private val handler = Handler(thread.looper)
    private var codec: Int = 0
    private var maxLong: Int = if (ask.sharp || ask.maxLong == 0) 0 else ask.maxLong
    private var fps = FPS
    private var width = 0
    private var height = 0
    private var rotation = 0
    private var encoder: MediaCodec? = null
    private var inputSurface: Surface? = null
    private var display: VirtualDisplay? = null
    @Volatile private var screen: PbScreen? = null
    @Volatile private var paused = false
    /**
     * The encoder's headers, sent once per encoder: kept so a session that
     * attaches later (a resume, Instant screen) can decode at all.
     */
    @Volatile private var lastConfig: Pair<ByteArray, Long>? = null
    /** Instant screen between shares: no encoder, nothing to reconfigure. */
    @Volatile private var idling = false
    private var steppedDown = false
    private var startedAt = 0L
    private var firstOutput = true
    /** Per-second counters for the timing log. */
    private var statFrames = 0
    private var statBytes = 0L
    private var statDrops = 0
    private var statKeys = 0
    private var statSince = 0L
    private var bitrate = 0
    private val encodeMs = ArrayList<Int>()

    private val displays = ctx.getSystemService(DisplayManager::class.java)
    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) = Unit
        override fun onDisplayRemoved(displayId: Int) = Unit
        override fun onDisplayChanged(displayId: Int) {
            if (displayId == Display.DEFAULT_DISPLAY && currentRotation() != rotation) handler.post { reconfigure() }
        }
    }

    /** Choose codec and size; returns the answer for the PC. Main thread. */
    fun prepare(): PbScreenAccept? {
        val chosen = chooseCodec(bytes(ask.codecs), bytes(caps.codecs)) ?: return null
        codec = chosen.toInt()
        rotation = currentRotation()
        measure()
        projection.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() {
                val me = this@ScreenCapture
                when {
                    ScreenShare.capture === me -> {
                        val reason = PbService.instance?.let { projectionStopReason(it) } ?: StopReason.User
                        Log.i(TAG, "SCREEN projection stopped by the system ($reason)")
                        // A lock is not the user's Stop: that PC must not be declined (B2).
                        if (reason == StopReason.Locked) ScreenShare.stopLocked() else ScreenShare.stop(userStopped = true)
                    }
                    ScreenShare.armed === me -> {
                        Log.i(TAG, "SCREEN kept projection stopped by the system")
                        ScreenShare.disarm()
                    }
                    // Our own stop() echoing back, or an older grant ended by a newer one: not the current share.
                    else -> Log.i(TAG, "SCREEN projection stop ignored (not the current share)")
                }
            }
        }, Handler(Looper.getMainLooper()))
        startEncoder()
        display = projection.createVirtualDisplay(
            "$APP_NAME", width, height, density(),
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, inputSurface, null, handler,
        )
        displays.registerDisplayListener(displayListener, handler)
        return accept()
    }

    private fun bytes(codecs: List<Int>) = ByteArray(codecs.size) { codecs[it].toByte() }

    fun accept() = PbScreenAccept(codec.toUByte(), width.toUInt(), height.toUInt(), rotation.toUShort())

    /** Frames from now on go to this session (a new one after a resume). */
    fun attach(s: PbScreen) {
        screen = s
        ControlService.instance?.resetKeys()
        resume()
    }

    fun pause() {
        paused = true
        handler.post { display?.surface = null }
    }

    fun resume() {
        paused = false
        handler.post {
            display?.surface = inputSurface
            lastConfig?.let { (p, t) -> screen?.sendFrame(p, t, FLAG_CONFIG) }
            requestKey()
        }
    }

    /** Memory or heat: 720-class at 15 fps until memory recovers. */
    fun stepDown() = handler.post {
        if (steppedDown) return@post
        steppedDown = true
        maxLong = STEP_DOWN_LONG
        fps = STEP_DOWN_FPS
        reconfigure()
        screen?.notice("Lower quality to save memory")
        Log.i(TAG, "SCREEN stepped down to ${width}x$height at $fps fps")
        handler.postDelayed(stepUpCheck, STEP_UP_CHECK_MS)
    }

    /** Free memory, as Android reports it. */
    private fun availMem(): Long {
        val mi = android.app.ActivityManager.MemoryInfo()
        ctx.getSystemService(android.app.ActivityManager::class.java).getMemoryInfo(mi)
        return mi.availMem
    }

    /**
     * Android says memory runs low: step down only if it really is (realme
     * sends "running low" with 2 GB free while its swap is busy).
     */
    fun memoryPressure() {
        val free = availMem()
        Log.i(TAG, "SCREEN memory signal, free=${free / 1_048_576} MB")
        if (free < STEP_DOWN_FREE) stepDown()
    }

    /** While stepped down: back to full quality once memory recovered. */
    private val stepUpCheck = object : Runnable {
        override fun run() {
            if (!steppedDown || idling) return
            if (!paused && availMem() > STEP_UP_FREE) {
                steppedDown = false
                maxLong = if (ask.sharp || ask.maxLong == 0) 0 else ask.maxLong
                fps = FPS
                reconfigure()
                screen?.notice("")
                Log.i(TAG, "SCREEN back to ${width}x$height at $fps fps")
            } else {
                handler.postDelayed(this, STEP_UP_CHECK_MS)
            }
        }
    }

    /** The PC could not decode: its next codec, if any. */
    fun nextCodecOrStop() = handler.post {
        val next = nextCodec(codec.toUByte(), bytes(ask.codecs))?.toInt()
        if (next == null || next !in caps.codecs) {
            Log.i(TAG, "SCREEN no codec left for the PC")
            ScreenShare.stop(userStopped = true)
            return@post
        }
        codec = next
        reconfigure()
    }

    /**
     * Instant screen: keep the projection and the virtual display, but stop
     * encoding (no work, no frames) until the next share. Main thread.
     */
    fun idle() {
        paused = true
        idling = true
        screen = null
        handler.removeCallbacks(stepUpCheck)
        handler.post {
            display?.surface = null
            stopEncoder()
        }
    }

    /** The next share while idle: a fresh encoder for this request. Main thread. */
    fun restart(a: ScreenAsk): PbScreenAccept? {
        ask = a
        idling = false
        val chosen = chooseCodec(bytes(a.codecs), bytes(caps.codecs)) ?: return null
        codec = chosen.toInt()
        maxLong = if (a.sharp || a.maxLong == 0) 0 else a.maxLong
        fps = FPS
        steppedDown = false
        rotation = currentRotation()
        measure()
        stopEncoder()
        startEncoder()
        display?.resize(width, height, density())
        return accept()
    }

    fun stop() {
        runCatching { displays.unregisterDisplayListener(displayListener) }
        handler.post {
            runCatching { display?.release() }
            stopEncoder()
            runCatching { projection.stop() }
            thread.quitSafely()
        }
    }

    private fun currentRotation(): Int = (displays.getDisplay(Display.DEFAULT_DISPLAY)?.rotation ?: 0) * 90

    private fun density(): Int = ctx.resources.displayMetrics.densityDpi

    private fun measure() {
        val (sw, sh) = if (Build.VERSION.SDK_INT >= 30) {
            val b = ctx.getSystemService(WindowManager::class.java).currentWindowMetrics.bounds
            b.width() to b.height()
        } else {
            val p = android.graphics.Point()
            @Suppress("DEPRECATION")
            displays.getDisplay(Display.DEFAULT_DISPLAY)?.getRealSize(p)
            p.x to p.y
        }
        val size = fitSize(sw.toUInt(), sh.toUInt(), maxLong.toUInt(), caps.alignW.toUInt(), caps.alignH.toUInt())
        width = size[0].toInt()
        height = size[1].toInt()
    }

    private fun format(): MediaFormat {
        val mime = caps.mime(codec)
        val bitrate = if (codec == CODEC_H264) 16_000_000 else 12_000_000
        return MediaFormat.createVideoFormat(mime, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            setInteger(
                MediaFormat.KEY_BITRATE_MODE,
                if (caps.vbr) MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR else MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR,
            )
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            // The virtual display follows the 120 Hz panel; without this the
            // encoder gets every display frame and queues them (lag).
            setFloat("max-fps-to-encoder", fps.toFloat())
            // No periodic key frames (no pulsing): only when asked.
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 3600)
            // A few sharpening repeats once the screen stops changing.
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LATENCY, 1)
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            if (codec == CODEC_H265_MAIN10) {
                setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10)
            }
            if (caps.qpMax && Build.VERSION.SDK_INT >= 31) setInteger(MediaFormat.KEY_VIDEO_QP_MAX, QP_MAX)
        }
    }

    private fun startEncoder() {
        lastConfig = null
        val enc = MediaCodec.createEncoderByType(caps.mime(codec))
        encoder = enc // held at once: stopEncoder frees it when a step below fails
        enc.setCallback(object : MediaCodec.Callback() {
            override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit
            override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
                onOutput(codec, index, info)
            }
            override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
                Log.e(TAG, "SCREEN encoder error: ${e.diagnosticInfo}")
                // A retry may fix a transient error; anything else ends the share, visibly (F4).
                if (!e.isTransient) ScreenShare.encoderFailed()
            }
            override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
        }, handler)
        enc.configure(format(), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        inputSurface = enc.createInputSurface()
        enc.start()
        startedAt = android.os.SystemClock.uptimeMillis()
        firstOutput = true
        bitrate = if (codec == CODEC_H264) 16_000_000 else 12_000_000
        Log.i(TAG, "SCREEN encoder ${caps.encoderName} codec=$codec ${width}x$height rot=$rotation fps=$fps vbr=${caps.vbr}")
    }

    private fun stopEncoder() {
        runCatching { encoder?.stop() }
        runCatching { encoder?.release() }
        runCatching { inputSurface?.release() }
        encoder = null
        inputSurface = null
    }

    /** New size, rotation or codec: a fresh encoder; its config record follows. */
    private fun reconfigure() {
        if (idling) return
        rotation = currentRotation()
        measure()
        display?.surface = null
        stopEncoder()
        // A phone short of encoders ends the share and says so; uncaught here it would end the whole app.
        try {
            startEncoder()
        } catch (e: Exception) {
            Log.e(TAG, "SCREEN encoder did not restart: $e")
            stopEncoder()
            ScreenShare.encoderFailed()
            return
        }
        display?.resize(width, height, density())
        if (!paused) display?.surface = inputSurface
    }

    private fun requestKey() {
        runCatching { encoder?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) }) }
    }

    private fun onOutput(enc: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
        try {
            val buf = enc.getOutputBuffer(index) ?: return
            if (info.size <= 0) return
            val data = ByteArray(info.size)
            buf.position(info.offset)
            buf.get(data, 0, info.size)
            val config = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
            val headers = if (config) configPayload(data) else null
            if (headers != null) lastConfig = headers to info.presentationTimeUs
            val s = screen ?: return
            if (paused) return
            val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
            val now = android.os.SystemClock.uptimeMillis()
            val flags: UByte = when {
                config -> FLAG_CONFIG
                key -> FLAG_KEY
                else -> 0u
            }
            val payload = headers ?: data
            if (firstOutput) {
                firstOutput = false
                Log.i(TAG, "SCREEN first output after ${now - startedAt} ms")
            }
            // Capture (surface timestamp, nanoTime-based) to encoder output.
            if (!config) encodeMs.add(((System.nanoTime() / 1000 - info.presentationTimeUs) / 1000).toInt())
            val advice = s.sendFrame(payload, info.presentationTimeUs, flags)
            stats(now, info.size, advice.sent, advice.requestKey)
            if (advice.requestKey) requestKey()
            if (advice.newBitrate != 0u) {
                bitrate = advice.newBitrate.toInt()
                runCatching {
                    enc.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, advice.newBitrate.toInt()) })
                }
            }
        } finally {
            runCatching { enc.releaseOutputBuffer(index, false) }
        }
    }

    /** One line a second: frames out, bitrate actually produced, pacer drops. */
    private fun stats(now: Long, bytes: Int, sent: Boolean, keyAsked: Boolean) {
        if (statSince == 0L) statSince = now
        statFrames++
        statBytes += bytes
        if (!sent) statDrops++
        if (keyAsked) statKeys++
        val span = now - statSince
        if (span >= 5000) {
            encodeMs.sort()
            fun pct(q: Double) = encodeMs.getOrNull(((encodeMs.size - 1) * q).toInt()) ?: 0
            val c = screen?.takeConfirmStats()
            Log.i(
                TAG,
                "SCREEN stats out=${statFrames * 1000 / span}/s ${statBytes * 8 / span} kbit/s drops=$statDrops keys=$statKeys " +
                    "target=${bitrate / 1000} kbit/s encode p50=${pct(0.5)} p95=${pct(0.95)} ms " +
                    "confirm p50=${c?.p50} p95=${c?.p95} ms (${c?.samples})",
            )
            encodeMs.clear()
            statFrames = 0
            statBytes = 0
            statDrops = 0
            statKeys = 0
            statSince = now
        }
    }

    /** `u16 rotation | u16 width | u16 height | headers`, little-endian. */
    private fun configPayload(headers: ByteArray): ByteArray =
        ByteBuffer.allocate(6 + headers.size).order(ByteOrder.LITTLE_ENDIAN).apply {
            putShort(rotation.toShort())
            putShort(width.toShort())
            putShort(height.toShort())
            put(headers)
        }.array()
}

/** The running screen share (one at a time) and its PC-side events. */
object ScreenShare : ScreenListener {
    /** Name of the PC seeing this screen, or null. */
    val sharingWith = mutableStateOf<String?>(null)

    /** The link died: the capture waits (paused) for the same PC; [sharingWith] stays so Stop works, but nothing is in contact. */
    val waiting = mutableStateOf(false)

    @Volatile var capture: ScreenCapture? = null
        private set

    /** Instant screen: a capture kept between shares (Android shows its cast icon). */
    @Volatile var armed: ScreenCapture? = null
        private set
    val ready = mutableStateOf(false)
    @Volatile private var screen: PbScreen? = null
    @Volatile internal var ask: ScreenAsk? = null
    private val main = Handler(Looper.getMainLooper())
    private val graceEnd = Runnable {
        val peer = sharingWith.value
        stop(userStopped = false)
        if (peer != null) ended("The connection to $peer was lost")
    }

    /** Why a share ended that nobody here stopped. */
    private fun ended(why: String) { PbService.instance?.let { notifyInfo(it, "Screen sharing stopped", why) } }

    /** Consent and the capture prompt are done: start capturing. */
    fun start(ctx: Context, projection: MediaProjection, a: ScreenAsk): Boolean {
        val node = Bridge.node ?: return false
        val c = ScreenCapture(ctx.applicationContext, projection, a)
        val accept = runCatching { c.prepare() }.onFailure { Log.e(TAG, "SCREEN capture failed: $it") }.getOrNull()
        if (accept == null) {
            node.answerScreen(a.id, null)
            c.stop()
            return false
        }
        val s = node.answerScreen(a.id, accept)
        if (s == null) {
            c.stop()
            return false
        }
        node.setScreenListener(this)
        // A capture still waiting for a resume (another PC asked): replaced,
        // never leaked, and its grace timer must not end this share.
        main.removeCallbacks(graceEnd)
        capture?.stop()
        // The replaced capture's wait is over too (M7): this share is in contact.
        waiting.value = false
        capture = c
        screen = s
        ask = a
        lastActive = true
        lastDim = null
        inputIgnored = false
        ControlService.instance?.noteSession()
        c.attach(s)
        sharingWith.value = a.peer
        notifySharing(ctx, a.peer)
        reportControl()
        Log.i(TAG, "SCREEN sharing with ${a.peer}")
        return true
    }

    /** The same PC asked again within the grace: carry on, no prompt. */
    fun resume(id: ULong): Boolean {
        val c = capture ?: return false
        val node = Bridge.node ?: return false
        val s = node.answerScreen(id, c.accept()) ?: return false
        main.removeCallbacks(graceEnd)
        screen = s
        c.attach(s)
        waiting.value = false
        sharingWith.value = ask?.peer
        // The reopened PC window starts blank: it learns about touch again, and a dropped input says so again.
        inputIgnored = false
        reportControl()
        // The notice said "Reconnecting" through the grace: it says "Sharing" again (e8).
        refreshNotification()
        Log.i(TAG, "SCREEN resumed")
        return true
    }

    /** Instant screen is armed: share now without Android's prompt. */
    fun startArmed(a: ScreenAsk): Boolean {
        val c = armed ?: return false
        val node = Bridge.node ?: return false
        val accept = runCatching { c.restart(a) }.onFailure { Log.e(TAG, "SCREEN restart failed: $it") }.getOrNull()
        val s = accept?.let { node.answerScreen(a.id, it) }
        when (armedAfterAnswer(restartOk = accept != null, answered = s != null)) {
            ArmedNext.DISARM -> {
                node.answerScreen(a.id, null)
                disarm()
                return false
            }
            ArmedNext.BACK_TO_IDLE -> {
                c.idle() // restarted for this request only: stop the encoder again, stay armed
                return false
            }
            ArmedNext.SHARE -> {}
        }
        s!!
        armed = null
        ready.value = false
        node.setScreenListener(this)
        // A capture still waiting for a resume is replaced, never leaked, and its wait ends with it (M7).
        main.removeCallbacks(graceEnd)
        capture?.takeIf { it !== c }?.stop()
        waiting.value = false
        capture = c
        screen = s
        ask = a
        lastActive = true
        lastDim = null
        inputIgnored = false
        ControlService.instance?.noteSession()
        c.attach(s)
        sharingWith.value = a.peer
        PbService.instance?.let { notifySharing(it, a.peer) }
        reportControl()
        Log.i(TAG, "SCREEN sharing with ${a.peer} (instant)")
        return true
    }

    /**
     * Phone audio is about to take Android's capture grant, which ends the kept capture anyway (M15): release it
     * knowingly, with one line in the log. Main thread.
     */
    fun releaseArmedFor(what: String) {
        if (!releasesArmedScreen(Capture.PhoneAudio, armed != null)) return
        Log.i(TAG, "SCREEN instant share released: $what takes the capture grant")
        disarm()
    }

    /** Release a kept capture (toggle off, or a full stop). */
    fun disarm() {
        armed?.stop()
        armed = null
        ready.value = false
        if (capture == null) PbService.instance?.leaveProjection()
    }

    /** The encoder died: the share would show a frozen frame. End it and say so on the phone. */
    fun encoderFailed() = main.post {
        if (capture == null) return@post
        Log.e(TAG, "SCREEN share ended: encoder failed")
        AppLog.event("events", "screen_encoder_failed")
        runCatching { screen?.notice("The phone's video encoder failed. Sharing stopped") }
        stop(userStopped = true)
        PbService.instance?.let { notifyInfo(it, "Screen sharing stopped", "The video encoder failed. Start it again from your PC in half a minute") }
    }

    /** Touch, keys or Dim from the PC reach nothing while Relay control is off: say so once per session (F3). */
    @Volatile private var inputIgnored = false
    fun inputWasIgnored() = inputIgnored

    /** The notification's wording depends on Relay control: redraw it when that changes. */
    fun refreshNotification() {
        val peer = sharingWith.value ?: return
        main.post { PbService.instance?.let { notifySharing(it, peer) } }
    }

    /** The share notice may say the PC can use the screen (see [screenTouchUsable]). */
    fun touchUsable(): Boolean {
        val peerId = ask?.peerId.orEmpty()
        val perm = PbService.instance?.let { Prefs(it).pcAllow(peerId, ConsentKind.Control) } ?: Allow.Ask
        return screenTouchUsable(perm, serviceOn = ControlService.instance != null)
    }

    /** What touch can do for the PC window now (see [screenControlState]). */
    private fun controlState(): Int {
        val peerId = ask?.peerId.orEmpty()
        val perm = PbService.instance?.let { Prefs(it).pcAllow(peerId, ConsentKind.Control) } ?: Allow.Ask
        // A pause (locked, or a prompt of Relay's showing) is not reported: nothing would report its end, and the
        // phone drops that input itself (ruling R10).
        return screenControlState(perm, serviceOn = ControlService.instance != null, inputPaused = false)
    }

    /** Tell the PC window whether touch works, at start, at resume and whenever Relay control comes or goes. */
    fun reportControl() {
        val s = screen ?: return
        runCatching { s.controlState(controlState().toUInt()) }
    }

    /** Relay control was switched on or off: the PC window learns it and a notice that no longer holds is cleared. */
    fun controlChanged() {
        if (screen == null) return
        if (ControlService.instance != null && inputIgnored) {
            inputIgnored = false
            runCatching { screen?.notice("") }
        }
        reportControl()
        refreshNotification()
    }

    /**
     * True when input from the PC window reaches nothing: Relay control is off, or this PC is set to Never for
     * control (the screen consent never covered touch for it: the PC can only ask). The PC window already knows
     * through [reportControl]; the free-text notice stays for a PC that does not read the report.
     */
    private fun controlMissing(): Boolean {
        val state = controlState()
        if (!screenInputDropped(state)) return false
        if (state == SCREEN_CONTROL_SERVICE_OFF && !inputIgnored) {
            inputIgnored = true
            Log.i(TAG, "SCREEN input from the PC ignored: Relay control is off")
            runCatching { screen?.notice(controlOffNotice()) }
            main.post { PbService.instance?.let { notifySharing(it, sharingWith.value) } }
        }
        return true
    }

    /**
     * End sharing. With Instant screen on and not stopped by the user, the
     * capture is kept (idle) for the next share; otherwise everything goes.
     */
    /** Android ended the projection because the phone locked: the PC is told, nothing is kept. */
    fun stopLocked() {
        runCatching { screen?.stopLocked() }
        stop(userStopped = false, projectionAlive = false)
        ended("Android stops it when the phone locks")
    }

    fun stop(userStopped: Boolean, projectionAlive: Boolean = true) {
        main.removeCallbacks(graceEnd)
        if (userStopped) {
            runCatching { screen?.stop() }
            // Stop during the grace (no live session): that PC's retries are declined.
            runCatching { Bridge.node?.screenUserStopped() }
        }
        val keep = !userStopped && projectionAlive && PbService.instance?.let { Prefs(it).instantScreen } == true
        val c = capture
        capture = null
        screen = null
        sharingWith.value = null
        waiting.value = false
        PbService.instance?.let { notifySharing(it, null) }
        ControlService.instance?.endDim()
        ControlService.instance?.resetKeys()
        ControlService.instance?.maybeSwitchOff()
        if (keep && c != null) {
            c.idle()
            armed = c
            ready.value = true
            Log.i(TAG, "SCREEN ready for an instant share")
        } else {
            c?.stop()
            disarm()
        }
    }

    @Volatile private var lastActive = true
    @Volatile private var lastDim: Boolean? = null

    override fun onState(active: Boolean, dim: Boolean) {
        val c = capture ?: return
        // Only changes: a resume asks the encoder for a key frame.
        if (active != lastActive) {
            lastActive = active
            if (active) c.resume() else c.pause()
            Log.i(TAG, "SCREEN window ${if (active) "visible" else "minimised"}")
        }
        if (dim != lastDim) {
            lastDim = dim
            if (dim && controlMissing()) { lastDim = null; return }
            main.post { ControlService.instance?.setDim(dim) }
        }
    }

    /** Brightness came back on the phone (power button, notification): the PC's Dim button is out of date. */
    fun dimEnded() {
        if (lastDim != true) return
        lastDim = null
        screen?.notice("Dim ended on the phone")
    }

    override fun onCodecFailed() {
        capture?.nextCodecOrStop()
    }

    override fun onTouch(phase: UByte, x: UShort, y: UShort) {
        if (controlMissing()) return
        main.post { ControlService.instance?.touchAt(phase.toInt(), x.toInt(), y.toInt()) }
    }

    override fun onPinch(out: Boolean, x: UShort, y: UShort) {
        if (controlMissing()) return
        main.post { ControlService.instance?.pinchAt(out, x.toInt(), y.toInt()) }
    }

    override fun onKey(scancode: UShort, pressed: Boolean) {
        if (controlMissing()) return
        ControlService.instance?.onInput(3u, scancode.toInt(), 0, pressed)
    }

    override fun onChar(unit: UShort) {
        if (controlMissing()) return
        ControlService.instance?.onInput(4u, unit.toInt(), 0, false)
    }

    override fun onButton(button: UByte) {
        if (controlMissing()) return
        ControlService.instance?.onInput(1u, button.toInt(), 0, true)
    }

    override fun onWheel(dx: Short, dy: Short) {
        if (controlMissing()) return
        ControlService.instance?.onInput(2u, dx.toInt(), dy.toInt(), false)
    }

    override fun onStopped(resumable: Boolean) {
        // The session that ended: a resume may attach a new one before this
        // runs on the main thread, and that one must not be paused or stopped.
        val ended = screen
        main.post {
            if (screen !== ended) return@post
            if (resumable && capture != null) {
                // The link dropped: keep capturing (paused) for a resume.
                capture?.pause()
                waiting.value = true
                main.postDelayed(graceEnd, RESUME_GRACE_MS)
                // Nothing is sent now: the notice says "Reconnecting to <PC>…" until a resume or the grace's end (e8).
                sharingWith.value?.let { peer -> PbService.instance?.let { notifySharing(it, peer) } }
                Log.i(TAG, "SCREEN link lost; waiting for a resume")
            } else {
                stop(userStopped = false)
            }
        }
    }
}
