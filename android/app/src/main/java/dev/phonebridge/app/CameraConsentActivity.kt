package dev.phonebridge.app

import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.ConsentStep
import dev.phonebridge.app.devices.consentStep
import dev.phonebridge.app.devices.declineOnClose
import dev.phonebridge.app.devices.tapAnswers
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import android.Manifest
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.setContent
import android.app.NotificationManager
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

private const val TAG = "PhoneBridge"
private const val REQ_CAMERA = 8
/** The PC waits 40 s in all: our ask, then the permission and opening the camera. */
private const val ASK_MS = 30_000L

/**
 * "Let <PC> use your camera?" (shown briefly, or skipped, with "Always
 * allow"), then Android's camera permission if it is not held yet. The
 * service takes the camera type while this window is visible: Android lets
 * a foreground service open the camera only then.
 */
class CameraConsentActivity : FragmentActivity() {
    companion object {
        /** The window kept in front while the camera streams. */
        @Volatile private var current: CameraConsentActivity? = null

        /** The camera stopped: the window is not needed any more. */
        fun close() {
            current?.let { a -> a.runOnUiThread { a.finish() } }
        }

        /** The question window on screen now (not the streaming one). */
        @Volatile private var showing: CameraConsentActivity? = null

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
                    a.finish()
                }
            }
        }
    }

    private var ask: CameraAsk? = null
    private var peerId = ""
    private var answered = false

    /** The PC's answer is no longer this window's to give: declined here, handed to the camera share, or withdrawn by the PC. */
    private var settled = false
    /** "Always allow" was chosen: stored once Android's camera permission is granted, never before. */
    private var alwaysChosen = false
    private var asking by mutableStateOf(false)
    private var askedAt = 0L
    private val main = Handler(Looper.getMainLooper())
    private val prompt = ConsentGuard.observer("CameraConsentActivity")

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(Prefs(this))
        lifecycle.addObserver(prompt)
        val i = intent
        val a = CameraAsk(
            id = i.getLongExtra("id", -1).toULong(),
            peer = i.getStringExtra("peer") ?: "Your PC",
            lens = i.getIntExtra("lens", 0),
            width = i.getIntExtra("width", 1920),
            height = i.getIntExtra("height", 1080),
            codecs = i.getIntArrayExtra("codecs")?.toList().orEmpty(),
        )
        ask = a
        showing = this
        peerId = i.getStringExtra("peerId").orEmpty()
        getSystemService(NotificationManager::class.java).cancel(askNoteId(ConsentKind.Camera, a.id))
        askedAt = i.getLongExtra("at", SystemClock.elapsedRealtime())
        val left = ASK_MS - (SystemClock.elapsedRealtime() - askedAt)
        if (left <= 0) {
            android.widget.Toast.makeText(this, "That request has expired", android.widget.Toast.LENGTH_SHORT).show()
            decline()
            return
        }
        val perm = Prefs(this).pcAllow(peerId, ConsentKind.Camera)
        if (consentStep(perm, keyguardLocked()) == ConsentStep.AutoAllow) {
            ensurePermission()
            return
        }
        val tapped = tapAnswers(perm, keyguardLocked(), i.getBooleanExtra("armed", false))
        asking = !tapped
        setContent {
            RelayTheme {
                if (asking) {
                    ConsentDialog(
                        title = "Let ${a.peer} use your camera?",
                        body = "It is the PC's webcam until you tap Stop in the notification.",
                        icon = dev.phonebridge.app.ui.home.SessionKind.Camera.icon,
                        onAllow = { gated(Guarded.AllowDecision, "Allow the camera") { allow(always = false) } },
                        onDeny = { if (!answered) decline() },
                        // Without a known id "Always allow" could not be remembered.
                        onAlways = if (peerId.isNotEmpty()) ({ gated(Guarded.AlwaysAllow, "Always allow the camera") { allow(always = true) } }) else null,
                    )
                }
            }
        }
        main.postDelayed({ if (!answered) decline() }, left)
        // Posted: the unlock can only be asked once the window is started. Not unlocked leaves the question up.
        if (tapped) main.post { gated(Guarded.AllowDecision, "Allow the camera", onDenied = { asking = true }) { allow(always = false) } }
    }

    private fun allow(always: Boolean) {
        if (answered) return
        answered = true
        asking = false
        main.removeCallbacksAndMessages(null)
        // Not stored yet (fix round 1, minor 6, the G7 rule): a refused camera permission leaves this PC at "Ask".
        alwaysChosen = always
        ensurePermission()
    }

    /** Android's camera permission answered: an "Always allow" chosen here is stored only if it said yes. */
    private fun storeAlways(granted: Boolean, tooLate: Boolean = false) {
        if (storesAlways(alwaysChosen, granted, tooLate)) {
            Prefs(this).setPcAllow(peerId, ConsentKind.Camera, dev.phonebridge.app.devices.Allow.Always)
        }
        alwaysChosen = false
    }

    private fun ensurePermission() {
        answered = true
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            begin()
        } else {
            requestPermissions(arrayOf(Manifest.permission.CAMERA), REQ_CAMERA)
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_CAMERA || settled) return
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            begin()
        } else {
            storeAlways(granted = false)
            Log.i(TAG, "CAMERA permission denied")
            // Silent otherwise, and after "don't ask again" every request declines at once (F11).
            notifyInfo(this, "Camera access is off for $APP_NAME", "Allow it in Android Settings, Apps, $APP_NAME, Permissions, to use the phone as a webcam")
            decline()
        }
    }

    /** Take the camera service type while this window is visible, then open the camera. */
    private fun begin() {
        val a = ask ?: return finish()
        // Android's camera permission was answered after the PC's request ended: nothing waits for the camera now,
        // and an "Always allow" chosen for it is not stored either.
        val late = answerTooLate(askedAt, SystemClock.elapsedRealtime())
        storeAlways(granted = true, tooLate = late)
        if (late) {
            Log.i(TAG, "CAMERA permission answered after the request ended")
            notifyInfo(this, "The camera did not start", "The PC stopped waiting. Ask again from the PC.")
            settled = true
            finish()
            return
        }
        if (PbService.instance?.enterCamera() != true) {
            Log.e(TAG, "CAMERA could not enter the camera service type")
            notStarted()
            decline()
            return
        }
        // From here the camera share answers the PC.
        settled = true
        if (!CameraShare.start(this, a)) {
            PbService.instance?.leaveCamera()
            notStarted()
            finish()
            return
        }
        // Stay in front, invisible and touch-through, while the camera
        // streams: another camera app that was open (the phone's own) stays
        // paused underneath instead of taking the camera back ("higher
        // priority client"). It goes when the camera stops, or when the
        // user opens another app.
        window.addFlags(holdWindowFlags())
        current = this
        // The question is answered: from now on this window only holds the camera, and touch and keys from a PC
        // must not stay paused for it (audit e4: up to 2 minutes), nor again when the screen goes off and on.
        prompt.answered()
    }

    /** The person said yes, so silence would read as a running camera. */
    private fun notStarted() = notifyInfo(this, "The camera did not start", "It couldn't start. Ask again from the PC.")

    private fun decline() {
        answered = true
        settled = true
        asking = false
        main.removeCallbacksAndMessages(null)
        ask?.let { Bridge.node?.answerCamera(it.id, null) }
        Log.i(TAG, "CAMERA request declined")
        finish()
    }

    override fun onDestroy() {
        if (current === this) current = null
        if (showing === this) showing = null
        main.removeCallbacksAndMessages(null)
        // Closed before the PC had its answer, also while Android's camera permission prompt was up: tell it now
        // (ruling R10.1).
        ask?.let { a ->
            if (declineOnClose(settled, true, isChangingConfigurations)) {
                settled = true
                Bridge.node?.answerCamera(a.id, null)
                Log.i(TAG, "CAMERA request closed without an answer: declined")
            }
        }
        super.onDestroy()
    }
}
