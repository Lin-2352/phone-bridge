package dev.phonebridge.app

import android.content.Context
import android.graphics.PixelFormat
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager

/**
 * Whether the standing touch window may be up. While it is, Android shows "Relay is displaying over other apps",
 * so it is up only when it can do its job: Relay running, screen on, clipboard sharing on for some PC, "Send copies
 * right away" on and Display over other apps allowed. Relay off matters: a window raised then has nothing to take it
 * down again.
 */
fun touchWatchWanted(
    running: Boolean,
    screenOn: Boolean,
    clipboardSync: Boolean,
    touchPush: Boolean,
    overlayAllowed: Boolean,
): Boolean = running && screenOn && clipboardSync && touchPush && overlayAllowed

/**
 * Whether "Send copies right away" can be changed: while some PC shares the clipboard, and always when it is on (so it
 * can be turned off even after the last PC's sharing went off).
 */
fun touchPushRowEnabled(sharingOnAnyPc: Boolean, touchPush: Boolean): Boolean = sharingOnAnyPc || touchPush

/**
 * Starts or stops the touch window to match [touchWatchWanted]. Called from [Bridge.applyPeerSwitches] (pairing, every
 * clipboard switch), right after the service publishes its node (before that "running" is false), on screen on/off
 * and from the switch itself.
 */
fun syncTouchWatch(ctx: Context) {
    val app = ctx.applicationContext
    val prefs = Prefs(app)
    val screenOn = app.getSystemService(android.os.PowerManager::class.java).isInteractive
    val overlay = Settings.canDrawOverlays(app)
    val sync = prefs.clipboardSync
    val push = prefs.clipboardTouchPush
    // Decided on the main thread, where start and stop run: a decision taken here and posted later could put the
    // window up after the service stopped (the node is cleared in onDestroy right after TouchWatch.stop).
    TouchWatch.apply(app) { touchWatchWanted(Bridge.node != null, screenOn, sync, push, overlay) }
}

/**
 * Knows when a finger touched the screen in another app (Android only says "a touch happened outside",
 * never where or what) so the clipboard is read once after the touching stops, not on a timer that
 * interrupts text selection. The window is 1x1, cannot be touched and never takes focus.
 */
object TouchWatch {
    private const val TAG = "PhoneBridge"
    /** Quiet time after the last touch before the clipboard is read: a Copy tap has finished by then. */
    const val QUIET_MS = 700L
    private val main = Handler(Looper.getMainLooper())
    private var view: View? = null
    private var quiet: Runnable? = null

    fun start(ctx: Context, onQuiet: () -> Unit) = main.post {
        val app = ctx.applicationContext
        if (view != null || !Settings.canDrawOverlays(app)) return@post
        val wm = app.getSystemService(WindowManager::class.java)
        val v = object : View(app) {
            override fun onTouchEvent(event: MotionEvent): Boolean {
                if (event.actionMasked == MotionEvent.ACTION_OUTSIDE) {
                    quiet?.let { main.removeCallbacks(it) }
                    quiet = Runnable { Log.i(TAG, "TOUCH quiet"); onQuiet() }.also { main.postDelayed(it, QUIET_MS) }
                }
                return false
            }
        }
        val lp = WindowManager.LayoutParams(
            1, 1, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
            PixelFormat.TRANSLUCENT,
        ).apply { gravity = Gravity.START or Gravity.TOP }
        if (runCatching { wm.addView(v, lp) }.isSuccess) view = v else Log.w(TAG, "TOUCH watch could not open its window")
    }

    /** Starts or stops the window as [wanted] says when this runs on the main thread (so after any earlier stop). */
    fun apply(ctx: Context, wanted: () -> Boolean) = main.post {
        if (wanted()) start(ctx) { PullClip.pushIfNew(ctx) } else stop(ctx)
    }

    fun stop(ctx: Context) = main.post {
        quiet?.let { main.removeCallbacks(it) }
        view?.let { v -> runCatching { ctx.applicationContext.getSystemService(WindowManager::class.java).removeView(v) } }
        view = null
    }
}
