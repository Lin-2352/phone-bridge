package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.media.RingtoneManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.components.RelayButton
import dev.phonebridge.app.ui.loadFrom
import uniffi.pb_ffi.RingListener

private const val TAG = "PhoneBridge"
private const val RING_ID = 420
private const val CH_RING = "ring"
internal const val RING_MS = 60_000L

/**
 * "Ring my phone": the alarm sound at the alarm volume (no volume is changed) until Stop, the PC's own stop, or
 * [RING_MS]. Only for a PC whose "Ring my phone" switch is on.
 */
internal object Ring {
    /** The PC that rings now, for the full-screen Stop; null: quiet. */
    var by by mutableStateOf<String?>(null)
        private set

    /** Starts the sound and returns what stops it. Tests put a silent one here. */
    var sound: (Context) -> () -> Unit = ::alarm

    private val main = Handler(Looper.getMainLooper())
    private var quiet: (() -> Unit)? = null
    private var timeout: Runnable? = null

    fun listener(ctx: Context): RingListener {
        val app = ctx.applicationContext
        return object : RingListener {
            override fun onRing(peerId: String, peerName: String, on: Boolean): Boolean {
                if (!Prefs(app).pcFlag(peerId, "ring")) return false
                if (on) start(app, Bridge.shownName(peerId, peerName)) else stop(app)
                return true
            }
        }
    }

    @Synchronized
    private fun start(app: Context, pc: String) {
        if (quiet != null) return
        quiet = sound(app)
        by = pc
        timeout = Runnable { stop(app) }.also { main.postDelayed(it, RING_MS) }
        AppLog.event("events", "ring", "on" to true)
        notice(app, pc)
    }

    @Synchronized
    fun stop(ctx: Context) {
        val end = quiet ?: return
        quiet = null
        by = null
        timeout?.let(main::removeCallbacks)
        timeout = null
        runCatching(end).onFailure { Log.e(TAG, "RING could not stop the sound: ${it.javaClass.simpleName}") }
        ctx.getSystemService(NotificationManager::class.java).cancel(RING_ID)
        AppLog.event("events", "ring", "on" to false)
    }

    /** The full-screen window where Android allows it, else a heads-up notice; both have Stop. */
    private fun notice(app: Context, pc: String) {
        val nm = app.getSystemService(NotificationManager::class.java)
        // Silent itself: the alarm is the sound.
        nm.createNotificationChannel(
            NotificationChannel(CH_RING, "Ring my phone", NotificationManager.IMPORTANCE_HIGH).apply { setSound(null, null) },
        )
        val show = Intent(app, RingActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val open = PendingIntent.getActivity(app, RING_ID, show, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val stop = PendingIntent.getBroadcast(
            app, RING_ID, Intent(app, TransferReceiver::class.java).putExtra("do", "stopRing"),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        nm.notify(
            RING_ID,
            Notification.Builder(app, CH_RING)
                .setSmallIcon(R.drawable.ic_stat_bridge)
                .setContentTitle("$pc is ringing this phone")
                .setContentIntent(open)
                .setFullScreenIntent(open, true)
                .setCategory(Notification.CATEGORY_ALARM)
                .setOngoing(true)
                .setDeleteIntent(stop)
                .setTimeoutAfter(RING_MS)
                .addAction(Notification.Action.Builder(null, "Stop", stop).build())
                .build(),
        )
        runCatching { app.startActivity(show) }.onFailure { Log.i(TAG, "RING window not allowed") }
    }

    private fun alarm(ctx: Context): () -> Unit {
        val uri = RingtoneManager.getActualDefaultRingtoneUri(ctx, RingtoneManager.TYPE_ALARM)
            ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
        val player = MediaPlayer()
        return try {
            player.setAudioAttributes(
                AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build(),
            )
            player.setDataSource(ctx, uri)
            player.isLooping = true
            player.setWakeMode(ctx, PowerManager.PARTIAL_WAKE_LOCK)
            player.prepare()
            player.start()
            val end: () -> Unit = { player.release() }
            end
        } catch (t: Exception) {
            player.release()
            throw t
        }
    }
}

/** The full-screen Stop, over the lock screen too. Closes itself when the ringing ends. */
class RingActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setShowWhenLocked(true)
        setTurnScreenOn(true)
        ThemeChoice.loadFrom(Prefs(this))
        setContent {
            RelayTheme {
                val pc = Ring.by
                LaunchedEffect(pc) { if (pc == null) finish() }
                Surface(Modifier.fillMaxSize()) {
                    Column(
                        Modifier.fillMaxSize().padding(Spacing.xl),
                        verticalArrangement = Arrangement.spacedBy(Spacing.xl, Alignment.CenterVertically),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text("${pc.orEmpty()} is ringing this phone", style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
                        RelayButton(onClick = { Ring.stop(this@RingActivity) }, modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp)) { Text("Stop") }
                    }
                }
            }
        }
    }
}
