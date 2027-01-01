package dev.phonebridge.app

import dev.phonebridge.app.devices.declineOnClose
import dev.phonebridge.app.devices.tapAnswers
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.security.Guarded
import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.phonebridge.app.audio.AudioReason
import dev.phonebridge.app.audio.AudioSource
import dev.phonebridge.app.audio.CaptureKind
import dev.phonebridge.app.audio.ConsentStep
import dev.phonebridge.app.audio.chooseCapture
import dev.phonebridge.app.audio.consentSteps
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom

private const val TAG = "PhoneBridgeAudio"
private const val REQ_CAPTURE = 9
private const val REQ_MIC = 10

/** The PC waits 40 s in all; Rust gives the whole question 35 s. */
private const val ASK_MS = 30_000L

/**
 * "Let <PC> hear ...?" then, as needed, the RECORD_AUDIO grant and Android's capture dialog.
 * Microphone: Relay's dialog is shown every time, no setting skips it. Playback: Relay's dialog is
 * skipped by the "don't ask" setting, and Android's capture dialog is only skipped when the audio
 * helper does the capture, or when the user allowed it outside Relay.
 */
class AudioConsentActivity : FragmentActivity() {
    private var ask: AudioAsk? = null
    private val steps = ArrayDeque<ConsentStep>()
    private var finished = false
    private var useHelper = false
    /** "Always allow" was chosen (phone audio only): stored once the share is really granted, never before (G6, G7). */
    private var alwaysChosen = false
    private var asking by mutableStateOf(false)
    private var askedAt = 0L
    private val main = Handler(Looper.getMainLooper())

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(Prefs(this))
        lifecycle.addObserver(ConsentGuard.observer("AudioConsentActivity"))
        val i = intent
        val source = if (i.getIntExtra("source", 0) == 1) AudioSource.MICROPHONE else AudioSource.PLAYBACK
        val a = AudioAsk(
            id = i.getLongExtra("id", -1).toULong(),
            peer = i.getStringExtra("peer") ?: "Your PC",
            source = source,
            sampleRate = i.getIntExtra("rate", 48000),
            channels = i.getIntExtra("channels", 2),
            peerId = i.getStringExtra("peerId").orEmpty(),
        )
        ask = a
        live = this
        getSystemService(NotificationManager::class.java).cancel(askNoteId(dev.phonebridge.app.devices.ConsentKind.Audio, a.id))
        val at = i.getLongExtra("at", SystemClock.elapsedRealtime())
        askedAt = at
        val left = ASK_MS - (SystemClock.elapsedRealtime() - at)
        if (left <= 0) {
            android.widget.Toast.makeText(this, "That request has expired", android.widget.Toast.LENGTH_SHORT).show()
            refuse(AudioReason.DECLINED)
            return
        }
        val has = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        val prefs = Prefs(this)
        useHelper = chooseCapture(source, prefs.audioSilencePhone, HelperAudio.alive(this)) == CaptureKind.HELPER
        // The helper needs neither Android's prompt nor the recording permission: only Relay's own question remains.
        val perm = prefs.pcAllow(a.peerId, dev.phonebridge.app.devices.ConsentKind.Audio)
        val always = dev.phonebridge.app.devices.consentStep(perm, keyguardLocked()) == dev.phonebridge.app.devices.ConsentStep.AutoAllow
        // The microphone asks every time, whatever was tapped.
        val tapped = !always && source == AudioSource.PLAYBACK && tapAnswers(perm, keyguardLocked(), i.getBooleanExtra("armed", false))
        val all = consentSteps(source, always || tapped, has || useHelper)
        steps.addAll(if (useHelper) all.filter { it != ConsentStep.PROJECTION } else all)
        if (!tapped) {
            next()
        } else {
            // Posted: the unlock can only be asked once the window is started. Not unlocked brings the question.
            main.post {
                gated(Guarded.AllowDecision, "Allow audio sharing", onDenied = {
                    if (!finished) {
                        steps.addFirst(ConsentStep.RELAY_DIALOG)
                        next()
                    }
                }) { if (!finished) next() }
            }
        }
        main.postDelayed({ if (!finished && asking) refuse(AudioReason.DECLINED) }, left)
    }

    private fun next() {
        val a = ask ?: return
        when (steps.removeFirstOrNull()) {
            ConsentStep.RELAY_DIALOG -> showDialog(a)
            ConsentStep.RECORD_AUDIO -> requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQ_MIC)
            ConsentStep.PROJECTION -> {
                val mpm = getSystemService(MediaProjectionManager::class.java)
                runCatching { startActivityForResult(captureIntent(mpm), REQ_CAPTURE) }
                    .onFailure {
                        Log.e(TAG, "AUDIO capture prompt failed: $it")
                        refuse(AudioReason.UNAVAILABLE)
                    }
            }
            null -> when {
                useHelper -> startHelper(a)
                a.source == AudioSource.MICROPHONE -> startCapture(null)
                else -> refuse(AudioReason.UNAVAILABLE)
            }
        }
    }

    private fun showDialog(a: AudioAsk) {
        asking = true
        val mic = a.source == AudioSource.MICROPHONE
        setContent {
            RelayTheme {
                if (asking) {
                    ConsentDialog(
                        title = if (mic) "Let ${a.peer} hear your microphone?" else "Let ${a.peer} hear this phone's audio?",
                        icon = (if (mic) dev.phonebridge.app.ui.home.SessionKind.Microphone else dev.phonebridge.app.ui.home.SessionKind.PhoneAudio).icon,
                        body = when {
                            mic -> "The PC plays what it hears until you tap Stop in the notification."
                            useHelper -> "What this phone plays is heard on the PC instead of here, until you tap Stop in the notification."
                            else -> "What this phone plays is heard on the PC until you tap Stop in the notification. Android asks once more first."
                        },
                        onAllow = { gated(Guarded.AllowDecision, "Allow audio sharing") { allow(always = false) } },
                        onDeny = { if (!finished) refuse(AudioReason.DECLINED) },
                        // Phone audio: the same three answers as every question (G6). The microphone asks every time.
                        onAlways = if (dev.phonebridge.app.audio.audioOffersAlways(a.source, a.peerId.isNotEmpty())) {
                            { gated(Guarded.AlwaysAllow, "Always allow audio sharing") { allow(always = true) } }
                        } else {
                            null
                        },
                    )
                }
            }
        }
    }

    private fun allow(always: Boolean) {
        if (finished) return
        asking = false
        // Not stored yet: Android's capture prompt may still be cancelled (the same rule as the screen, G7).
        alwaysChosen = always
        next()
    }

    /** The share is granted now (Android's prompt said yes, or the helper needs none): store "Always allow" if chosen. */
    private fun storeAlways(granted: Boolean, tooLate: Boolean = false) {
        val a = ask ?: return
        if (storesAlways(alwaysChosen, granted, tooLate)) {
            Prefs(this).setPcAllow(a.peerId, dev.phonebridge.app.devices.ConsentKind.Audio, dev.phonebridge.app.devices.Allow.Always)
        }
        alwaysChosen = false
    }

    @Deprecated("Activity result API is not used in this app")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_CAPTURE) return
        val a = ask ?: return finish()
        if (resultCode != RESULT_OK || data == null) {
            storeAlways(granted = false)
            refuse(AudioReason.DECLINED)
            return
        }
        // Answered after the PC's request ended: no "Always allow" is stored for a share that never starts.
        val late = answerTooLate(askedAt, SystemClock.elapsedRealtime())
        storeAlways(granted = true, tooLate = late)
        if (endedMeanwhile(late)) return
        // The screen started being shared while this window was open: taking the grant now would end it (audit e1).
        if (captureClash(Capture.PhoneAudio, screenLive = ScreenShare.sharingWith.value != null || ScreenShare.waiting.value, audioCapturing = false) != null) {
            refuse(AudioReason.BUSY)
            return
        }
        // Android 14: the service must be in the mediaProjection type before the token is used.
        val reason = AudioShare.prepare(a)
        if (reason != null) {
            refuse(reason)
            return
        }
        // Instant screen's idle kept capture ends the moment this grant is used: let it go knowingly (M15), only now
        // that audio is really about to take it, so a failed prepare leaves Instant screen ready.
        ScreenShare.releaseArmedFor("phone audio")
        val projection = getSystemService(MediaProjectionManager::class.java).getMediaProjection(resultCode, data)
        if (projection == null) {
            refuse(AudioReason.UNAVAILABLE, teardown = true)
            return
        }
        finished = true
        main.removeCallbacksAndMessages(null)
        AudioShare.launch(this, a, projection)
        finish()
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_MIC) return
        if (grantResults.firstOrNull() != PackageManager.PERMISSION_GRANTED) refuse(AudioReason.NO_PERMISSION) else if (!endedMeanwhile()) next()
    }

    /**
     * Android's prompt was answered after the PC's request ended ([answerTooLate]): nothing is prepared or captured,
     * and the person is told why nothing happened. True when the request is over.
     */
    private fun endedMeanwhile(late: Boolean = answerTooLate(askedAt, SystemClock.elapsedRealtime())): Boolean {
        if (!late) return false
        Log.i(TAG, "AUDIO prompt answered after the request ended")
        notifyInfo(this, "Audio sharing did not start", "The PC stopped waiting. Ask again from the PC.")
        refuse(AudioReason.DECLINED)
        return true
    }

    /** Microphone path: nothing more to ask. The service type needs the grant, so [AudioShare.prepare] runs here. */
    private fun startCapture(projection: android.media.projection.MediaProjection?) {
        val a = ask ?: return finish()
        val reason = AudioShare.prepare(a)
        if (reason != null) {
            refuse(reason)
            return
        }
        finished = true
        main.removeCallbacksAndMessages(null)
        AudioShare.launch(this, a, projection)
        finish()
    }

    private fun startHelper(a: AudioAsk) {
        val reason = AudioShare.prepareHelper()
        if (reason != null) {
            refuse(reason)
            return
        }
        // The helper needs no Android prompt: Relay's own yes was the last one.
        storeAlways(granted = true)
        finished = true
        main.removeCallbacksAndMessages(null)
        AudioShare.launch(this, a, null, helper = true)
        finish()
    }

    /** [teardown]: this request had claimed the direction ([AudioShare.prepare] succeeded). */
    private fun refuse(reason: AudioReason, teardown: Boolean = false) {
        if (finished) return
        finished = true
        asking = false
        main.removeCallbacksAndMessages(null)
        ask?.let { AudioShare.abort(it, reason, teardown) }
        Log.i(TAG, "AUDIO consent ended without sharing: $reason")
        finish()
    }

    override fun onDestroy() {
        main.removeCallbacksAndMessages(null)
        if (live === this) live = null
        // Closed by the system before an answer: the PC must not wait the full time. A recreate is not a close.
        if (declineOnClose(finished, true, isChangingConfigurations)) {
            finished = true
            ask?.let { AudioShare.abort(it, AudioReason.DECLINED, teardown = false) }
        }
        super.onDestroy()
    }

    companion object {
        @Volatile private var live: AudioConsentActivity? = null

        /** The question [id] is over (timeout, PC left): close the window, and Android's prompt over it. */
        fun closeFor(id: ULong) {
            val a = live ?: return
            if (a.ask?.id != id) return
            val answered = a.finished
            a.finished = true
            a.runOnUiThread {
                if (!answered) {
                    // The person may stand before Android's own prompt: "Start now" there must not look like it works.
                    android.widget.Toast.makeText(a, "${a.ask?.peer ?: "Your PC"} cancelled the request", android.widget.Toast.LENGTH_SHORT).show()
                    a.finishActivity(REQ_CAPTURE)
                }
                a.finish()
            }
        }
    }
}
