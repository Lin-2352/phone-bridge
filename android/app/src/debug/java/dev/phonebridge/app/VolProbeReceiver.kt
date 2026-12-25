package dev.phonebridge.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.audiofx.DynamicsProcessing
import android.media.audiofx.Visualizer
import android.os.Debug
import android.os.ParcelFileDescriptor
import android.util.Log
import kotlin.concurrent.thread

private const val TAG = "RelayVolProbe"
private const val STEREO = 2

/**
 * Debug only, a throwaway spike and not a feature: can Relay turn one app's sound down by itself, with no capture?
 * `am broadcast -n dev.phonebridge.app/.VolProbeReceiver --es cmd dump|set|peak|clear [--ei session N --ei db -40]`
 * - dump: can Relay read the players Android reports, once `pm grant dev.phonebridge.app android.permission.DUMP`
 *   was run? Logs counts only: the text itself names other apps.
 * - set: a gain effect on one audio session. peak: the level of the phone's output mix. clear: every effect off.
 * The effects live in this process: when Relay stops, every app is back at its own level.
 */
class VolProbeReceiver : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        val line = runCatching {
            when (val cmd = intent.getStringExtra("cmd")) {
                "dump" -> listOf("audio", "media.audio_flinger").joinToString(" | ") { service ->
                    val text = dump(service)
                    val players = Regex("AudioPlaybackConfiguration piid").findAll(text).count()
                    val sessions = Regex("sessionId:\\d+").findAll(text).count()
                    "$service chars=${text.length} denied=${"Permission Denial" in text} players=$players withSession=$sessions"
                }
                "set" -> {
                    val session = intent.getIntExtra("session", -1)
                    // Session 0 is the whole output mix and -1 means none (AAudio): never turn those down.
                    require(session > 0) { "session $session is not one app's" }
                    val db = intent.getIntExtra("db", 0).toFloat()
                    val fx = effects.getOrPut(session) { DynamicsProcessing(0, session, config()).also { it.enabled = true } }
                    fx.setInputGainAllChannelsTo(db)
                    "session=$session db=$db control=${fx.hasControl()} enabled=${fx.enabled}"
                }
                "peak" -> {
                    val meter = Visualizer(0)
                    try {
                        meter.measurementMode = Visualizer.MEASUREMENT_MODE_PEAK_RMS
                        meter.enabled = true
                        Thread.sleep(intent.getIntExtra("ms", 300).toLong())
                        val m = Visualizer.MeasurementPeakRms()
                        "rc=${meter.getMeasurementPeakRms(m)} peak_mB=${m.mPeak} rms_mB=${m.mRms}"
                    } finally {
                        meter.release()
                    }
                }
                "clear" -> {
                    val n = effects.size
                    effects.values.forEach { runCatching { it.release() } }
                    effects.clear()
                    "released=$n"
                }
                else -> "unknown cmd $cmd"
            }
        }.getOrElse { "refused: $it" }
        Log.i(TAG, "${intent.getStringExtra("cmd")} $line")
    }

    /** What `dumpsys <service>` prints, read by this app itself: a denial text when DUMP was not granted. */
    private fun dump(service: String): String {
        val (read, write) = ParcelFileDescriptor.createPipe()
        var text = ""
        val reader = thread { text = ParcelFileDescriptor.AutoCloseInputStream(read).bufferedReader().use { it.readText() } }
        write.use { Debug.dumpService(service, it.fileDescriptor, emptyArray()) }
        reader.join(5000)
        return text
    }

    private fun config() = DynamicsProcessing.Config.Builder(
        DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, STEREO, false, 0, false, 0, false, 0, false,
    ).build()

    private companion object {
        val effects = HashMap<Int, DynamicsProcessing>()
    }
}
