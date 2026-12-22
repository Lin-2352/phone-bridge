package dev.phonebridge.app.ui.remote

import dev.phonebridge.app.Spacing
import android.content.Intent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.Scaffold
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.RelayTopBar
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.setBridgeEnabled
import androidx.compose.runtime.produceState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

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
    val running = Bridge.running.value
    val ready = Bridge.nodeReady.value
    val linked = Bridge.linked.value
    // null until read: the tab says Starting, never a flash of "No PC paired".
    val peers by produceState<Int?>(null, ready, linked) { value = if (ready) withContext(Dispatchers.IO) { Bridge.node?.peers()?.size ?: 0 } else null }
    val state = remoteState(running, ready, peers)
    Scaffold(containerColor = dev.phonebridge.app.ui.components.pageColor(), topBar = { RelayTopBar("Remote", "Use this phone as your PC's touchpad and keyboard.") }) { pad ->
    Column(Modifier.fillMaxSize().padding(pad), verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
        when (state) {
            RemoteState.Ready -> TouchpadPad(Modifier.weight(1f).fillMaxSize())
            else -> Box(Modifier.weight(1f).fillMaxSize().verticalScroll(rememberScrollState()), contentAlignment = Alignment.Center) {
                when (state) {
                    RemoteState.Off -> if (dev.phonebridge.app.Prefs(ctx).identityLost) {
                        EmptyState("$APP_NAME can't open its keys", "Reset and pair again from $APP_NAME's Home screen.", icon = Icons.Filled.TouchApp)
                    } else EmptyState("$APP_NAME is off", "Your PC cannot reach this phone.", icon = Icons.Filled.TouchApp) {
                        Button(onClick = { setBridgeEnabled(ctx, true) }) { Text("Turn on") }
                    }
                    RemoteState.Starting -> EmptyState("Starting\u2026", icon = Icons.Filled.TouchApp)
                    else -> EmptyState("No PC paired", "On your PC, open $APP_NAME and choose Pair a phone, then tap Scan code.", icon = Icons.Filled.TouchApp) {
                        Button(onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) }) { Text("Scan code") }
                    }
                }
            }
        }
    }
    }
}
