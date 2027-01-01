package dev.phonebridge.app

import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.ConsentStep
import dev.phonebridge.app.devices.alwaysStoredNow
import dev.phonebridge.app.devices.consentStep
import dev.phonebridge.app.devices.declineOnClose
import dev.phonebridge.app.devices.tapAnswers
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import android.app.NotificationManager
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log

private const val TAG = "PhoneBridge"
private const val REQ_CAPTURE = 7
/** The PC waits 40 s in all: our ask, then Android's capture prompt. */
private const val ASK_MS = 30_000L

/**
 * How long the native side waits for the answer to a screen, camera or audio request, counted from the request: Rust's
 * `SHARE_ANSWER_TIMEOUT` (crates/pb-ffi/src/lib.rs) and the audio `ASK_TIMEOUT` (crates/pb-ffi/src/audio.rs), 35 s.
 */
const val SHARE_ANSWER_WINDOW_MS = 35_000L

/**
 * Android's own prompt (capture, camera or microphone permission) was answered after the native side stopped waiting:
 * nothing waits for that share any more, so it must not start (seen on the device: "Start now" at 40.5 s).
 */
fun answerTooLate(askedAtMs: Long, nowMs: Long, windowMs: Long = SHARE_ANSWER_WINDOW_MS): Boolean = nowMs - askedAtMs >= windowMs

/**
 * Whether "Always allow" is stored: [chose] it, Android's prompt said yes, and in time. A yes after the PC stopped
 * waiting starts nothing, so it saves nothing either.
 */
fun storesAlways(chose: Boolean, androidPromptOk: Boolean, tooLate: Boolean): Boolean =
    alwaysStoredNow(chose, androidPromptOk) && !tooLate

/**
 * "Let <PC> see this screen?" (skipped with "Always allow"), then Android's
 * own capture prompt, which Android shows every session. On success the
 * capture starts and the PC gets its answer.
 */
class ScreenConsentActivity : FragmentActivity() {
    companion object {
        /** The question window on screen now (not the streaming one). */
        @Volatile private var showing: ScreenConsentActivity? = null

        /** The PC gave up on request `id` before the user answered: close the question. */
        fun withdrawn(id: ULong) {
            val a = showing ?: return
            a.main.post {
                // Settled, not answered: the person may have said yes here and stand before Android's own prompt.
                if (a.ask?.id == id && !a.settled) {
                    a.answered = true
                    a.settled = true
                    a.asking = false
                    android.widget.Toast.makeText(a, "${a.ask?.peer ?: "Your PC"} cancelled the request", android.widget.Toast.LENGTH_SHORT).show()
                    a.finishActivity(REQ_CAPTURE)
                    a.finish()
                }
            }
        }
    }

    private var ask: ScreenAsk? = null
    private var peerId = ""
    private var answered = false

    /** The PC's answer is no longer this window's to give: declined here, handed to the share, or withdrawn by the PC. */
    private var settled = false
    /** "Always allow" was chosen: stored once Android's capture prompt said yes (G7), never before. */
    private var alwaysChosen = false
    private var asking by mutableStateOf(false)
    private var askedAt = 0L
    private var promptAt = 0L
    private val main = Handler(Looper.getMainLooper())

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(Prefs(this))
        lifecycle.addObserver(ConsentGuard.observer("ScreenConsentActivity"))
        val i = intent
        val a = ScreenAsk(
            id = i.getLongExtra("id", -1).toULong(),
            peer = i.getStringExtra("peer") ?: "Your PC",
            maxLong = i.getIntExtra("maxLong", 1920),
            sharp = i.getBooleanExtra("sharp", false),
            dim = i.getBooleanExtra("dim", false),
            codecs = i.getIntArrayExtra("codecs")?.toList().orEmpty(),
            peerId = i.getStringExtra("peerId").orEmpty(),
        )
        ask = a
        showing = this
        peerId = i.getStringExtra("peerId").orEmpty()
        askedAt = i.getLongExtra("at", SystemClock.elapsedRealtime())
        Log.i(TAG, "SCREEN ask window open after ${SystemClock.elapsedRealtime() - askedAt} ms")
        getSystemService(NotificationManager::class.java).cancel(askNoteId(ConsentKind.Screen, a.id))
        val left = ASK_MS - (SystemClock.elapsedRealtime() - i.getLongExtra("at", SystemClock.elapsedRealtime()))
        if (left <= 0) {
            android.widget.Toast.makeText(this, "That request has expired", android.widget.Toast.LENGTH_SHORT).show()
            decline()
            return
        }
        val perm = Prefs(this).pcAllow(peerId, ConsentKind.Screen)
        if (consentStep(perm, keyguardLocked()) == ConsentStep.AutoAllow) {
            capturePrompt()
            return
        }
        if (ScreenShare.armed != null) Log.i(TAG, "SCREEN instant share waiting for the user's yes")
        val tapped = tapAnswers(perm, keyguardLocked(), i.getBooleanExtra("armed", false))
        asking = !tapped
        setContent {
            RelayTheme {
                if (asking) {
                    ConsentDialog(
                        title = "Let ${a.peer} see this screen?",
                        icon = dev.phonebridge.app.ui.home.SessionKind.Screen.icon,
                        body = screenConsentBody(screenTouchUsable(Prefs(this@ScreenConsentActivity).pcAllow(peerId, ConsentKind.Control), ControlService.instance != null)),
                        onAllow = { gated(Guarded.AllowDecision, "Allow screen sharing") { allow(always = false) } },
                        onDeny = { if (!answered) decline() },
                        onAlways = if (peerId.isNotEmpty()) ({ gated(Guarded.AlwaysAllow, "Always allow screen sharing") { allow(always = true) } }) else null,
                    )
                }
            }
        }
        main.postDelayed({ if (!answered) decline() }, left)
        // Posted: the unlock can only be asked once the window is started. Not unlocked leaves the question up.
        if (tapped) main.post { gated(Guarded.AllowDecision, "Allow screen sharing", onDenied = { asking = true }) { allow(always = false) } }
    }

    private fun allow(always: Boolean) {
        if (answered) return
        answered = true
        asking = false
        main.removeCallbacksAndMessages(null)
        // Not stored yet (G7): a cancelled Android prompt must leave this PC at "Ask each time".
        alwaysChosen = always
        capturePrompt()
    }

    /** The person said yes to every prompt in the way: an "Always allow" chosen here is stored now. */
    private fun storeAlways(androidPromptOk: Boolean, tooLate: Boolean = false) {
        if (storesAlways(alwaysChosen, androidPromptOk, tooLate)) Prefs(this).setPcAllow(peerId, ConsentKind.Screen, Allow.Always)
        alwaysChosen = false
    }

    private fun capturePrompt() {
        answered = true
        // Instant screen: the capture is already allowed and running idle.
        ask?.let { a ->
            if (ScreenShare.armed != null) {
                // Android's grant is already held (Instant screen): no prompt of its own, the share starting is the yes.
                settled = true
                val started = ScreenShare.startArmed(a)
                storeAlways(androidPromptOk = started)
                if (!started) {
                    Bridge.node?.answerScreen(a.id, null)
                    notStarted()
                }
                finish()
                return
            }
        }
        promptAt = SystemClock.elapsedRealtime()
        Log.i(TAG, "SCREEN capture prompt after ${promptAt - askedAt} ms")
        val mpm = getSystemService(MediaProjectionManager::class.java)
        runCatching { startActivityForResult(captureIntent(mpm), REQ_CAPTURE) }
            .onFailure {
                Log.e(TAG, "SCREEN capture prompt failed: $it")
                notStarted()
                decline()
            }
    }

    @Deprecated("Activity result API is not used in this app")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_CAPTURE || settled) return
        val a = ask ?: return finish()
        Log.i(TAG, "SCREEN capture prompt answered after ${SystemClock.elapsedRealtime() - promptAt} ms")
        if (resultCode != RESULT_OK || data == null) {
            Log.i(TAG, "SCREEN capture prompt cancelled")
            storeAlways(androidPromptOk = false)
            decline()
            return
        }
        // The PC's request ended while Android's prompt was up: no projection is taken (so none to release) and no
        // service type entered, and the person is told why nothing happened.
        val late = answerTooLate(askedAt, SystemClock.elapsedRealtime())
        // Both Relay's question and Android's prompt said yes, in time: "Always allow" holds from now on (G7).
        storeAlways(androidPromptOk = true, tooLate = late)
        if (late) {
            Log.i(TAG, "SCREEN capture answered after the request ended")
            notifyInfo(this, "Screen sharing did not start", "The PC stopped waiting. Ask again from the PC.")
            settled = true
            finish()
            return
        }
        // Phone audio started while this window was open: taking the grant now would end it (audit e1). Said on the
        // phone as when the request first arrived (M15), not only to the PC.
        captureClash(Capture.Screen, screenLive = false, audioCapturing = PbService.instance?.audioCapturing() == true)?.let { why ->
            Log.i(TAG, "SCREEN not started: phone audio holds the capture now")
            notifyInfo(this, "Screen sharing did not start", why)
            decline()
            return
        }
        // Android 14+: the service must run as mediaProjection before the
        // projection is created (allowed now that the user agreed).
        if (PbService.instance?.enterProjection() != true) {
            Log.e(TAG, "SCREEN could not enter the mediaProjection service type")
            notStarted()
            decline()
            return
        }
        // From here the share answers the PC (or the lines below do).
        settled = true
        val projection = getSystemService(MediaProjectionManager::class.java).getMediaProjection(resultCode, data)
        if (projection == null || !ScreenShare.start(this, projection, a)) {
            PbService.instance?.leaveProjection()
            // Not taken over by a capture: release the grant instead of leaving it to the GC.
            runCatching { projection?.stop() }
            if (projection == null) Bridge.node?.answerScreen(a.id, null)
            notStarted()
        }
        finish()
    }

    /** The person said yes, so silence would read as sharing. */
    private fun notStarted() = notifyInfo(this, "Screen sharing did not start", "It couldn't start. Ask again from the PC.")

    private fun decline() {
        answered = true
        settled = true
        asking = false
        main.removeCallbacksAndMessages(null)
        ask?.let { Bridge.node?.answerScreen(it.id, null) }
        Log.i(TAG, "SCREEN request declined")
        finish()
    }

    override fun onDestroy() {
        if (showing === this) showing = null
        main.removeCallbacksAndMessages(null)
        // Closed before the PC had its answer, also while Android's own capture prompt was up (seen on the device: the PC
        // waited out its 40 s): tell it now (ruling R10.1).
        ask?.let { a ->
            if (declineOnClose(settled, true, isChangingConfigurations)) {
                settled = true
                Bridge.node?.answerScreen(a.id, null)
                Log.i(TAG, "SCREEN request closed without an answer: declined")
            }
        }
        super.onDestroy()
    }
}
