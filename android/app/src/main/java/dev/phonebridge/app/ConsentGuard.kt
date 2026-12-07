package dev.phonebridge.app

import android.app.Activity
import android.os.Build
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner

/**
 * Relay's own prompts are on screen (consent, pairing code, Android's capture prompt): the PC's
 * remote input pauses meanwhile, so a PC that already has Control cannot tap "Allow" itself.
 * A prompt that never reports back stops counting after [EXPIRY_MS].
 */
object ConsentGuard {
    const val EXPIRY_MS = 120_000L
    private val open = HashMap<String, Long>()

    /** Called when the first prompt opens: ControlService releases held keys. */
    @Volatile var onFirstBegin: (() -> Unit)? = null

    fun begin(id: String, nowMs: Long) {
        val first = synchronized(this) {
            val wasActive = activeLocked(nowMs)
            open[id] = nowMs
            !wasActive
        }
        if (first) onFirstBegin?.invoke()
    }

    @Synchronized fun end(id: String) {
        open.remove(id)
    }

    @Synchronized fun active(nowMs: Long): Boolean = activeLocked(nowMs)

    private fun activeLocked(nowMs: Long): Boolean {
        open.values.removeAll { nowMs - it >= EXPIRY_MS }
        return open.isNotEmpty()
    }

    /** Begins when the activity is started, ends when it stops. */
    fun observer(id: String) = Prompt(id)

    /** A window that stays after its answer (the camera's hold window) calls [answered]: it never pauses input again. */
    class Prompt(private val id: String, private val now: () -> Long = SystemClock::elapsedRealtime) : DefaultLifecycleObserver {
        @Volatile private var done = false

        override fun onStart(owner: LifecycleOwner) {
            if (!done) begin(id, now())
        }

        override fun onStop(owner: LifecycleOwner) = end(id)

        fun answered() {
            done = true
            end(id)
        }
    }

    @Synchronized internal fun clearForTest() = open.clear()
}

/** A touch that went through, or next to, another app's window is not a decision. */
fun isObscured(motionFlags: Int): Boolean =
    motionFlags and (MotionEvent.FLAG_WINDOW_IS_OBSCURED or MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED) != 0

/** What a button on a question does: [Safe] says no (Cancel, Deny, No), [Grant] sends, allows or picks a PC. */
enum class TapKind { Safe, Grant }

/**
 * Whether a tap that went through another app's overlay may still press a [kind] button. From Android 12 Relay's
 * question windows hide other apps' overlays, so a covered tap is dropped as before. Below Android 12 they cannot be
 * hidden, and a screen dimmer would leave only Back (AND-2): a covered tap may still say no, never yes.
 */
fun honoursCoveredTap(kind: TapKind, sdk: Int): Boolean = kind == TapKind.Safe && sdk < Build.VERSION_CODES.S

/**
 * A popup window's callback with the [isObscured] rule in front: a tap that went through, or next to, another app's
 * window reaches nothing; every other call goes to [original] unchanged. Compose dialogs and sheets draw in windows of
 * their own, which the activity's `dispatchTouchEvent` never sees. [flagsOf] reads the event's flags (a test feeds one).
 * The one exception ([honoursCoveredTap]): below Android 12 a gesture whose first finger lands on a Safe button
 * ([kindAt]) goes through, covered or not, until a second finger comes down. [onDropped] hears every dropped tap.
 */
class ObscuredTouchFilter(
    val original: android.view.Window.Callback,
    private val flagsOf: (MotionEvent?) -> Int = { it?.flags ?: 0 },
    private val sdk: Int = Build.VERSION.SDK_INT,
    private val kindAt: (MotionEvent?) -> TapKind = { TapKind.Grant },
    private val actionOf: (MotionEvent?) -> Int = { it?.actionMasked ?: MotionEvent.ACTION_DOWN },
    private val onDropped: () -> Unit = {},
) : android.view.Window.Callback by original {
    /** The gesture under way began on a Safe button, on a phone that honours that ([honoursCoveredTap]). */
    private var safeGesture = false

    override fun dispatchTouchEvent(event: MotionEvent?): Boolean {
        when (actionOf(event)) {
            MotionEvent.ACTION_DOWN -> safeGesture = honoursCoveredTap(kindAt(event), sdk)
            // A second finger could press Send while the first holds Cancel.
            MotionEvent.ACTION_POINTER_DOWN -> safeGesture = false
        }
        if (!isObscured(flagsOf(event)) || safeGesture) return original.dispatchTouchEvent(event)
        onDropped()
        return true
    }
}

/** Protections for a window that asks for consent. */
object SecureWindow {
    fun apply(activity: Activity) {
        // Other apps' overlays are hidden while this window shows (needs HIDE_OVERLAY_WINDOWS).
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) activity.window.setHideOverlayWindows(true)
        activity.window.decorView.filterTouchesWhenObscured = true
        // Only accessibility tools (screen readers) may read or act on it.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            activity.window.decorView.setAccessibilityDataSensitive(View.ACCESSIBILITY_DATA_SENSITIVE_YES)
        }
    }
}
