package dev.phonebridge.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import dev.phonebridge.app.ui.pairing.PairingFlow
import kotlinx.coroutines.launch

/**
 * Debug only: `am broadcast -n dev.phonebridge.app/.TestHookReceiver` with the extras `pair_code`, `confirm`
 * ("yes"/"no"), `send_text`, `audio_test_tone`, `audio_encoder`, `audio_net_boost`. They drive the same code paths as
 * the UI. The manifest lets only a sender that holds DUMP reach it, as adb does. Relay must be running already.
 */
class TestHookReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.hasExtra("audio_test_tone")) AudioShare.debugTone = intent.getBooleanExtra("audio_test_tone", false)
        if (intent.hasExtra("audio_encoder")) AudioShare.debugEncoder = intent.getStringExtra("audio_encoder")
        if (intent.hasExtra("audio_net_boost")) AudioShare.netBoostOn = intent.getBooleanExtra("audio_net_boost", true)
        if (!intent.hasExtra("pair_code") && !intent.hasExtra("confirm") && !intent.hasExtra("send_text")) return
        val app = context.applicationContext
        val pending = goAsync()
        Bridge.scope.launch {
            try {
                val node = Bridge.awaitNode() ?: return@launch
                intent.getStringExtra("pair_code")?.let { PairingFlow.start(app, it) }
                intent.getStringExtra("confirm")?.let { PairingFlow.confirm(app, it == "yes") }
                intent.getStringExtra("send_text")?.let { t ->
                    val peer = node.peers().firstOrNull() ?: return@let
                    runCatching { node.sendText(peer.id, t, false) }.onSuccess { Log.i("PhoneBridge", "SENT ${t.length} chars") }
                }
            } finally {
                pending.finish()
            }
        }
    }
}
