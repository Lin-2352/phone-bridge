package dev.phonebridge.app.ui

import android.app.ActivityManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.PowerManager
import android.provider.Settings
import android.view.FrameMetrics
import android.view.Window
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.runtime.DisposableEffect
import dev.phonebridge.app.AppLog

/** The phone's current lite signals, read from the system (the power-save state is kept live while the UI shows). */
@Composable
fun rememberLiteSignals(forced: Boolean, slowFrames: Boolean): LiteSignals {
    val context = LocalContext.current
    var powerSave by remember { mutableStateOf(powerSaveOn(context)) }
    DisposableEffect(context) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) {
                powerSave = powerSaveOn(c)
            }
        }
        context.registerReceiver(receiver, IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED))
        onDispose { context.unregisterReceiver(receiver) }
    }
    return LiteSignals(
        forced = forced,
        lowRam = activityManager(context)?.isLowRamDevice == true,
        totalMemBytes = totalMemory(context),
        sdk = Build.VERSION.SDK_INT,
        powerSave = powerSave,
        animatorScale = animatorScale(context),
        slowFrames = slowFrames,
    )
}

private fun activityManager(context: Context) =
    context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager

private fun powerSaveOn(context: Context): Boolean =
    (context.getSystemService(Context.POWER_SERVICE) as? PowerManager)?.isPowerSaveMode == true

private fun totalMemory(context: Context): Long {
    val info = ActivityManager.MemoryInfo()
    activityManager(context)?.getMemoryInfo(info)
    return info.totalMem
}

/** The animator duration scale; 0 when the user turned animations off. */
private fun animatorScale(context: Context): Float =
    Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)

/** Frames after the window opens that say nothing about blur: start-up and shader compilation. */
private const val WARMUP_FRAMES = 24

/**
 * Whether the frames on screen have been too slow for blur (FrameBudget). It listens only while blur is in use, off the
 * drawing thread, and once it trips it stays tripped for this run of the app. The window reports the frames it draws
 * anyway: asking for frames to time them would keep a still screen drawing at its full rate.
 */
@Composable
fun rememberSlowFrames(blurActive: Boolean): Boolean {
    var slow by remember { mutableStateOf(false) }
    val window = LocalActivity.current?.window
    DisposableEffect(window, blurActive, slow) {
        // The blur needs Android 12, and so does a frame's own deadline.
        if (window == null || !blurActive || slow || Build.VERSION.SDK_INT < 31) return@DisposableEffect onDispose {}
        val budget = FrameBudget()
        var seen = 0
        val listener = Window.OnFrameMetricsAvailableListener { _, m, _ ->
            if (seen++ >= WARMUP_FRAMES && budget.onFrame(m.getMetric(FrameMetrics.INTENDED_VSYNC_TIMESTAMP), m.getMetric(FrameMetrics.TOTAL_DURATION), m.getMetric(FrameMetrics.DEADLINE))) {
                AppLog.event("events", "blur_too_slow")
                slow = true
            }
        }
        val thread = HandlerThread("relay-frames").apply { start() }
        window.addOnFrameMetricsAvailableListener(listener, Handler(thread.looper))
        onDispose {
            window.removeOnFrameMetricsAvailableListener(listener)
            thread.quitSafely()
        }
    }
    return slow
}
