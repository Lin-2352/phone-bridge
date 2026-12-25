package dev.phonebridge.app.ui.remote

import dev.phonebridge.app.ui.components.RelayButton
import android.content.Intent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.Scaffold
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.RelayTopBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.setBridgeEnabled

enum class RemoteState { Off, Starting, NeedsPairing, Ready }

/** What the tab shows. "Pair" only once the node is up and really has no peer, never from a cold start. */
fun remoteState(running: Boolean, ready: Boolean, peerCount: Int?): RemoteState = when {
    !running -> RemoteState.Off
    !ready || peerCount == null -> RemoteState.Starting
    peerCount == 0 -> RemoteState.NeedsPairing
    else -> RemoteState.Ready
}

/** Remote tab: header, then the touchpad filling the rest; the Phase E button deck goes below it. */
@Composable
fun RemoteTab() {
    val ctx = LocalContext.current
    val running = Bridge.shownOn()
    val ready = Bridge.nodeReady.value
    // null until the node is up: the tab says Starting, never a flash of "No PC paired".
    val peers = if (ready) Bridge.pcs.value.peers.size else null
    val state = remoteState(running, ready, peers)
    if (state == RemoteState.Ready) return TouchpadPad("Remote")
    Scaffold(containerColor = dev.phonebridge.app.ui.components.pageColor(), topBar = { RelayTopBar("Remote") }) { pad ->
        Box(Modifier.fillMaxSize().padding(pad).verticalScroll(rememberScrollState()), contentAlignment = Alignment.Center) {
            when (state) {
                RemoteState.Off -> if (dev.phonebridge.app.Prefs(ctx).identityLost) {
                    EmptyState("$APP_NAME can't open its keys", "Reset and pair again from $APP_NAME's Home screen.", icon = Icons.Filled.TouchApp)
                } else EmptyState("$APP_NAME is off", "Your PC cannot reach this phone.", icon = Icons.Filled.TouchApp) {
                    RelayButton(onClick = { setBridgeEnabled(ctx, true) }) { Text("Turn on") }
                }
                RemoteState.Starting -> EmptyState("Starting\u2026", icon = Icons.Filled.TouchApp)
                else -> EmptyState("No PC paired", "On your PC, open $APP_NAME and choose Pair a phone, then tap Scan code.", icon = Icons.Filled.TouchApp) {
                    RelayButton(onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) }) { Text("Scan code") }
                }
            }
        }
    }
}
