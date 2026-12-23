package dev.phonebridge.app

import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.SecondAsk
import dev.phonebridge.app.devices.declineOnClose
import dev.phonebridge.app.devices.secondAsk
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
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log

private const val TAG = "PhoneBridge"

/**
 * "Let <PC> control this phone?" Shown when the PC asks for control and the
 * user has not set "Let my PC control this phone". Deny, Allow once (never
 * stored) or Always allow; no answer within 30 s counts as deny (the request times out).
 */
class ControlRequestActivity : FragmentActivity() {
    /** One request as it was shown: the answer goes to exactly this one (fix round 1, I2). */
    private data class Shown(val id: Long, val peerId: String, val name: String)

    private var answered = false
    private var shown by mutableStateOf<Shown?>(null)
    private val id get() = shown?.id ?: -1L
    private val main = Handler(Looper.getMainLooper())

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(Prefs(this))
        lifecycle.addObserver(ConsentGuard.observer("ControlRequestActivity"))
        current = this
        setContent {
            RelayTheme {
                // The request is captured when the dialog is drawn, so a tap (and the unlock it may wait for) answers
                // the request the person read, never one that arrived meanwhile.
                shown?.takeIf { !answered }?.let { r ->
                    ConsentDialog(
                        title = "Let ${r.name} control this phone?",
                        body = "Its mouse and keyboard work here until you tap Stop in $APP_NAME, or press Ctrl+Alt+P on the PC.",
                        icon = dev.phonebridge.app.ui.home.SessionKind.Control.icon,
                        onAllow = { gated(Guarded.AllowDecision, "Allow PC control") { answer(r, true, always = false) } },
                        onDeny = { answer(r, false, always = false) },
                        onAlways = if (r.peerId.isNotEmpty()) ({ gated(Guarded.AlwaysAllow, "Always allow PC control") { answer(r, true, always = true) } }) else null,
                    )
                }
            }
        }
        show(intent)
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        val incoming = intent.getLongExtra("id", -1)
        when (secondAsk(shown?.id?.takeIf { !answered }, incoming)) {
            // The one shown was answered and this window is closing: the new request gets it.
            SecondAsk.Show -> {
                main.removeCallbacksAndMessages(null)
                answered = false
                show(intent)
            }
            // Its notification tapped again: nothing changes, its timer included.
            SecondAsk.Same -> {}
            // Another request while the person reads this one: refused as busy, never put in its place.
            SecondAsk.Busy -> {
                Log.i(TAG, "CONTROL request $incoming refused: another request is on screen")
                Bridge.node?.answerOffer(incoming.toULong(), false)
                PbService.instance?.askAnswered(incoming.toULong())
                getSystemService(NotificationManager::class.java).cancel(askNoteId(ConsentKind.Control, incoming.toULong()))
            }
        }
    }

    private fun show(intent: android.content.Intent) {
        val r = Shown(
            id = intent.getLongExtra("id", -1),
            peerId = intent.getStringExtra("peerId").orEmpty(),
            name = intent.getStringExtra("peer") ?: "Your PC",
        )
        // The phone stops waiting 30 s after the request arrived, not after
        // this window opened (it may be opened late from the notification).
        val left = 30_000 - (android.os.SystemClock.elapsedRealtime() - intent.getLongExtra("at", android.os.SystemClock.elapsedRealtime()))
        if (left <= 0) {
            android.widget.Toast.makeText(this, "That request has expired", android.widget.Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        shown = r
        main.postDelayed({ if (!answered) answer(r, false, always = false) }, left)
    }

    /** Answers [r], the request that was on screen when the button was tapped; nothing if it is no longer the one shown. */
    private fun answer(r: Shown, accept: Boolean, always: Boolean) {
        if (answered || shown != r) return
        answered = true
        if (always) {
            // Only this PC, as for the camera: another PC's request still asks. The Settings switch reads every PC,
            // so it shows what that now adds up to, not simply "on" (G8).
            Prefs(this).setPcAllow(r.peerId, ConsentKind.Control, Allow.Always)
        }
        Bridge.node?.answerOffer(r.id.toULong(), accept)
        PbService.instance?.askAnswered(r.id.toULong())
        // Exactly this question's notification (e7): another PC's question may still be waiting.
        getSystemService(NotificationManager::class.java).cancel(askNoteId(ConsentKind.Control, r.id.toULong()))
        Log.i(TAG, "CONTROL request answered accept=$accept always=$always")
        finish()
    }

    override fun onDestroy() {
        main.removeCallbacksAndMessages(null)
        if (current === this) current = null
        // Closed by the system before an answer: the PC must not wait out its 30 s (ruling R10.1).
        shown?.let { r ->
            if (declineOnClose(answered, true, isChangingConfigurations)) {
                answered = true
                Bridge.node?.answerOffer(r.id.toULong(), false)
                PbService.instance?.askAnswered(r.id.toULong())
                // Its notification goes too: its buttons would answer nothing now.
                getSystemService(NotificationManager::class.java).cancel(askNoteId(ConsentKind.Control, r.id.toULong()))
                Log.i(TAG, "CONTROL request closed without an answer: declined")
            }
        }
        super.onDestroy()
    }

    companion object {
        @Volatile private var current: ControlRequestActivity? = null

        /** The same request was answered from the notification. */
        fun answeredElsewhere(id: Long) {
            val a = current ?: return
            a.main.post {
                if (a.id == id && !a.answered) {
                    a.answered = true
                    a.finish()
                }
            }
        }
    }
}
