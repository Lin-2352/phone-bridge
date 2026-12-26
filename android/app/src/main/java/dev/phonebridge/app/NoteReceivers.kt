package dev.phonebridge.app

import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.PersistableBundle
import android.util.Log
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbEvent

private const val TAG = "PhoneBridge"

/** A clipboard note was swiped away or timed out: its text is not kept in memory for a button that is gone. */
class ClipDropReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getIntExtra("id", -1)
        synchronized(Bridge.pendingClips) { Bridge.pendingClips.remove(id) }
    }
}

/** Writes a received clip to the clipboard when the user taps "Copy". */
class CopyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getIntExtra("id", -1)
        val (text, sensitive) = synchronized(Bridge.pendingClips) { Bridge.pendingClips.remove(id) } ?: run {
            // Relay restarted since this notification was posted.
            context.getSystemService(NotificationManager::class.java).cancel(id)
            android.widget.Toast.makeText(context, "That clip is no longer available", android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        // Fingerprinted first, like every text from a PC, so the clipboard watcher never sends it back.
        pcTextToClipboard(text, { ClipFingerprints.remember(context, it) }) {
            val clip = ClipData.newPlainText("$APP_NAME", it)
            if (sensitive) {
                clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
            }
            context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        }
        context.getSystemService(NotificationManager::class.java).cancel(id)
        Log.i(TAG, "COPIED clip $id to clipboard")
    }
}

/** "Stop" and "Restore brightness" on the screen-sharing notification. */
class ScreenReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "stop" -> {
                ScreenShare.stop(userStopped = true)
                // A fresh process (the old one died) has nothing to stop; the stale bar must still go.
                context.getSystemService(NotificationManager::class.java).cancel(SCREEN_SHARE_ID)
            }
            "bright" -> {
                ControlService.instance?.setDim(false)
                ScreenShare.dimEnded()
            }
        }
    }
}

/** "Stop" and "Switch lens" on the camera notification. */
class CameraReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "stop" -> {
                CameraShare.stop(userStopped = true)
                context.getSystemService(NotificationManager::class.java).cancel(CAMERA_SHARE_ID)
            }
            "lens" -> CameraShare.switchLens()
        }
    }
}

/** "Cancel" on a progress notification and "Retry" on a failed send or screenshot. */
class TransferReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "cancel" -> {
                val incoming = intent.getBooleanExtra("incoming", false)
                if (incoming) Bridge.node?.cancelTransfers(true) else OutgoingShare.cancelAll()
                // A notice left by a process that is gone has nothing to cancel: it goes.
                TransferNotes.show(context, incoming)
                Log.i(TAG, "TRANSFER cancel requested incoming=$incoming")
            }
            "stopRing" -> Ring.stop(context)
            "save" -> {
                val app = context.applicationContext
                val e = PbEvent.FileReceived(
                    intent.getStringExtra("peer").orEmpty(), intent.getStringExtra("peerId").orEmpty(),
                    intent.getStringExtra("path") ?: return, intent.getStringExtra("name") ?: return, intent.getLongExtra("size", 0).toULong(),
                )
                EventNotes(app).saved(e.path)
                Bridge.scope.launch { ReceivedFiles(app, EventNotes(app)).saveAgain(e) }
            }
            "retry" -> {
                OutgoingShare.retry(context.applicationContext, intent.getLongArrayExtra("retry") ?: return)
            }
            "screenshot" -> ScreenshotWatcher.send(context.applicationContext, intent.data ?: return, intent.getLongExtra("shot", 0))
        }
    }
}

/** Accept/Decline buttons on an incoming-file or a control notification. */
class OfferReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val offer = intent.getLongExtra("offer", -1)
        val accept = intent.getBooleanExtra("accept", false)
        // The gate may have been turned on after this notice was posted: its button must not answer past it.
        val prefs = Prefs(context)
        val gated = if (intent.getBooleanExtra("control", false)) prefs.unlockGate else acceptNeedsUnlock(prefs.unlockGate, prefs.askUnlockForFiles)
        if (!actionMayAnswer(accept, gated)) {
            android.widget.Toast.makeText(context, "Open $APP_NAME to answer: it asks you to unlock first", android.widget.Toast.LENGTH_LONG).show()
            return
        }
        Bridge.node?.answerOffer(offer.toULong(), accept)
        PbService.instance?.askAnswered(offer.toULong())
        context.getSystemService(NotificationManager::class.java).cancel(intent.getIntExtra("nid", 0))
        // Answered from the notification: close the popup asking the same thing.
        ControlRequestActivity.answeredElsewhere(offer)
        Log.i(TAG, "OFFER $offer answered accept=$accept")
    }
}
