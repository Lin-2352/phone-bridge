package dev.phonebridge.app

import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import android.app.Activity
import android.app.PendingIntent
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.util.Log
import android.view.WindowManager
import androidx.fragment.app.FragmentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.TextButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

private const val TAG = "PhoneBridge"

/** Turn Phone Bridge on (service up, phone reachable) or off (service and notification gone). */
fun setBridgeEnabled(ctx: Context, on: Boolean) {
    // The keys can't be opened: a start would only fail (and sound its notification again). Relay opens on the reset.
    if (on && !startsOnOpen(enabled = true, identityLost = Prefs(ctx).identityLost)) {
        if (ctx !is MainActivity) {
            ctx.startActivity(Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }
        refreshTile(ctx)
        return
    }
    Prefs(ctx).enabled = on
    Bridge.startingSince = if (on && !Bridge.running.value) android.os.SystemClock.uptimeMillis() else 0L
    if (on) {
        consumeUserStop(ctx)
        ctx.startForegroundService(Intent(ctx, PbService::class.java))
    } else {
        ctx.stopService(Intent(ctx, PbService::class.java))
        cancelRecovery(ctx)
        ctx.getSystemService(android.app.NotificationManager::class.java).cancel(STOPPED_ID)
    }
    refreshTile(ctx)
}

/**
 * Repaints the Relay tile now if the shade shows it (the system binds the tile only then). Android's
 * `requestListeningState` would do nothing here: it works only for tiles declared ACTIVE_TILE, and an active tile is
 * not bound when the shade opens, so after a kill without onDestroy it would say "On" until some later start. While
 * the shade is closed nothing is drawn, and the next opening paints from the real state.
 */
fun refreshTile(@Suppress("UNUSED_PARAMETER") ctx: Context) {
    tileMain.post { BridgeTileService.listening?.repaint() }
}

private val tileMain = android.os.Handler(android.os.Looper.getMainLooper())

/** Clipboard text and whether its app marked it sensitive. Only works while we have focus. */
fun readClipboard(ctx: Context): Pair<String, Boolean>? {
    val clip = ctx.getSystemService(ClipboardManager::class.java).primaryClip ?: return null
    val sensitive = clip.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true
    // Plain text only: coerceToText would read a copied file's whole content
    // through its provider, on the main thread.
    val text = clip.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
    return if (text.isNullOrEmpty()) null else text to sensitive
}

/**
 * Quick Settings tile "Phone Bridge": tap turns the whole app on or off.
 * Long-press opens [QuickPanelActivity] (QS_TILE_PREFERENCES).
 */
class BridgeTileService : TileService() {
    private val main = android.os.Handler(android.os.Looper.getMainLooper())

    override fun onStartListening() {
        listening = this
        paint()
    }

    override fun onStopListening() {
        if (listening === this) listening = null
        main.removeCallbacksAndMessages(null)
    }

    override fun onDestroy() {
        if (listening === this) listening = null
        main.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    /** [refreshTile]: the state changed while the shade shows the tile. Main thread. */
    fun repaint() {
        if (listening === this) paint()
    }

    /**
     * What is running (or starting), not the saved wish: a tap must do what
     * the tile shows. The service starts and stops asynchronously, and some
     * systems (realme) ignore later refresh requests, so the tile is painted
     * from the real state on every listen and again shortly after a tap.
     */
    private fun paint() {
        val on = Bridge.shownOn()
        qsTile?.apply {
            state = if (on) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            if (Build.VERSION.SDK_INT >= 29) {
                subtitle = tileSubtitle(
                    wished = Prefs(this@BridgeTileService).enabled,
                    running = Bridge.running.value,
                    starting = on && !Bridge.running.value,
                    linked = Bridge.linked.value,
                    link = Bridge.defaultLink(),
                    nodeReady = Bridge.nodeReady.value,
                    identityLost = Prefs(this@BridgeTileService).identityLost,
                )
            }
            updateTile()
        }
        // A start that never comes up sends no event: paint again once "Starting…" lapses (cleared when the shade closes).
        startingRepaintMs(Bridge.startingSince, android.os.SystemClock.uptimeMillis())?.let { main.postDelayed({ repaint() }, it) }
    }

    override fun onClick() {
        val plan = tileClick(Bridge.shownOn(), isLocked, Prefs(this).identityLost)
        Log.i(TAG, "TILE tap: $plan")
        val viaActivity = {
            val i = Intent(this, StarterActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            if (Build.VERSION.SDK_INT >= 34) {
                startActivityAndCollapse(PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE))
            } else {
                collapseAndStartLegacy(i)
            }
        }
        when (plan) {
            TileClick.Stop -> setBridgeEnabled(this, false)
            TileClick.OpenReset -> {
                val i = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                if (Build.VERSION.SDK_INT >= 34) {
                    startActivityAndCollapse(PendingIntent.getActivity(this, 1, i, PendingIntent.FLAG_IMMUTABLE))
                } else {
                    collapseAndStartLegacy(i)
                }
            }
            TileClick.StartViaActivity -> viaActivity()
            TileClick.StartDirect -> try {
                setBridgeEnabled(this, true)
            } catch (t: Throwable) {
                // Refused on the lock screen: start after the user unlocks.
                Log.i(TAG, "TILE direct start refused: $t")
                unlockAndRun { viaActivity() }
            }
        }
        paint()
        // While the panel keeps us bound, catch the service coming up or down.
        for (d in longArrayOf(500, 1500, 3000)) main.postDelayed({ paint() }, d)
    }

    companion object {
        /** The tile while the shade shows it (between onStartListening and onStopListening), else null. Main thread. */
        @Volatile var listening: BridgeTileService? = null
    }
}

/** The only form API 29..33 has; the PendingIntent one is API 34+. */
@android.annotation.SuppressLint("StartActivityAndCollapseDeprecated")
@Suppress("DEPRECATION")
private fun TileService.collapseAndStartLegacy(i: Intent) = startActivityAndCollapse(i)

/** Starts the service from the foreground, then disappears. */
class StarterActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setBridgeEnabled(this, true)
        finish()
    }
}
/**
 * Tile detail panel, laid out like the system's own (DND, Bluetooth): blurred
 * shade behind, a card with close, title and master switch, the options, and
 * MORE. Reading the clipboard requires a tap on Send clipboard now, even
 * though the panel has focus.
 */
class QuickPanelActivity : FragmentActivity() {
    private lateinit var prefs: Prefs

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        prefs = Prefs(this)
        ThemeChoice.loadFrom(prefs)
        if (Build.VERSION.SDK_INT >= 31) {
            window.addFlags(WindowManager.LayoutParams.FLAG_BLUR_BEHIND)
            window.attributes = window.attributes.apply { blurBehindRadius = 80 }
        }
        setContent {
            RelayTheme {
                Box(
                    Modifier
                        .fillMaxSize()
                        .background(Color.Black.copy(alpha = 0.35f))
                        .clickable(remember { MutableInteractionSource() }, null) { finish() },
                    contentAlignment = Alignment.Center,
                ) {
                    Panel()
                }
            }
        }
    }

    // Any app can open this panel, so it never reads the clipboard by itself on focus (S8):
    // "Send clipboard now" below does, on a tap.

    @Composable
    private fun Panel() {
        // What is running (or starting), not the saved wish; follows the service.
        var on by remember(Bridge.running.value, Bridge.startingSince) { mutableStateOf(Bridge.shownOn()) }
        var clip by remember { mutableStateOf(prefs.clipboardSyncAll) }
        var sens by remember { mutableStateOf(prefs.sendSensitive) }
        var auto by remember { mutableStateOf(prefs.autoAcceptAll) }
        val clipboard = clipboardPanel(on, prefs.clipboardSync, clip)
        val itemColors = ListItemDefaults.colors(containerColor = Color.Transparent)
        Column(
            Modifier
                .padding(horizontal = 14.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(32.dp))
                .background(MaterialTheme.colorScheme.surfaceContainer)
                .clickable(remember { MutableInteractionSource() }, null) {}
                .verticalScroll(rememberScrollState())
                .padding(vertical = Spacing.lg),
        ) {
            Row(Modifier.fillMaxWidth().padding(start = Spacing.md, end = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { finish() }) { Icon(Icons.Filled.Close, "Close") }
                Text("$APP_NAME", style = MaterialTheme.typography.titleLarge, modifier = Modifier.weight(1f).padding(start = Spacing.sm))
                // With the keys lost nothing starts (Relay opens on the reset): the switch must not read on.
                dev.phonebridge.app.ui.components.RelaySwitch(on, { on = startsOnOpen(it, Prefs(this@QuickPanelActivity).identityLost); setBridgeEnabled(this@QuickPanelActivity, it) })
            }
            Text(
                when {
                    !on -> "Off. Your PC cannot reach this phone"
                    else -> Bridge.status(this@QuickPanelActivity, serviceUp = on).line
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 72.dp, bottom = Spacing.sm),
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Share clipboard",
                supporting = "Copy on one device, paste on the other",
                checked = clipboard.checked,
                onChecked = { v ->
                    // The same unlock as Settings before it turns on; a cancelled one leaves the switch and the setting as they were.
                    flipSwitch(SwitchKey.ShareClipboard, v) { clip = v; prefs.clipboardSync = v; Bridge.node?.setClipboardSync(v); requestClipboardOverlay(this@QuickPanelActivity, v) }
                },
                switchEnabled = on,
            )
            ListItem(
                headlineContent = { Text("Send clipboard now") },
                supportingContent = { Text("Send copied text to every PC with Share clipboard on. For pictures, use the Send clipboard tile") },
                modifier = Modifier.clickable(enabled = clipboard.canSend) { shareClipboardIfChanged(this@QuickPanelActivity, prefs, manual = true) },
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Passwords and codes",
                supporting = "Share them too. Kept out of clipboard history",
                checked = sens,
                onChecked = { v -> flipSwitch(SwitchKey.PasswordsAndCodes, v) { sens = v; prefs.sendSensitive = v } },
                switchEnabled = clipboard.canSend,
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Accept files automatically",
                supporting = "From your paired PC only",
                checked = auto,
                onChecked = { v -> flipSwitch(SwitchKey.AcceptAutomatically, v) { auto = v; prefs.autoAccept = v; Bridge.node?.setAutoAccept(v) } },
                switchEnabled = on,
            )
            ListItem(
                colors = itemColors,
                headlineContent = { Text("Touchpad and keyboard") },
                supportingContent = { Text("Control your PC from this phone") },
                modifier = Modifier.clickable(enabled = on && Bridge.linked.value != null) {
                    startActivity(Intent(this@QuickPanelActivity, TouchpadActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    finish()
                },
            )
            TextButton(
                onClick = {
                    startActivity(Intent(this@QuickPanelActivity, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    finish()
                },
                modifier = Modifier.align(Alignment.CenterHorizontally).padding(top = Spacing.sm),
            ) { Text("MORE", style = MaterialTheme.typography.titleMedium) }
        }
    }
}

/** Phone -> PC Share clipboard, run whenever one of our windows gains focus. */
fun shareClipboardIfChanged(ctx: Context, prefs: Prefs, manual: Boolean = false) {
    val app = ctx.applicationContext
    fun feedback(message: String) {
        if (manual) android.os.Handler(android.os.Looper.getMainLooper()).post {
            android.widget.Toast.makeText(app, message, android.widget.Toast.LENGTH_LONG).show()
        }
    }
    if (!prefs.clipboardSync) {
        feedback("Turn on Share clipboard for a paired PC first")
        return
    }
    val (text, sensitive) = readClipboard(ctx) ?: run {
        feedback("No copied text to send. For a picture, use the Send clipboard tile")
        return
    }
    if (sensitive && !prefs.sendSensitive) {
        feedback("Not sent: Passwords and codes is off")
        return
    }
    if (manual && clipTooLong(text)) {
        feedback(CLIP_TOO_LONG)
        return
    }
    // Taken together with the text: a text that arrives from the PC meanwhile must not make this one look new.
    val last = ClipFingerprints.last(app)
    Bridge.scope.launch {
        // Only when it changed since the last sync in either direction.
        if (!manual && ClipFingerprints.unchanged(app, text, last)) return@launch
        if (!Bridge.shownOn()) {
            feedback("$APP_NAME is off. Turn it on first")
            return@launch
        }
        feedback("Sending copied text to your enabled PCs")
        // Opened cold: the node may still be starting.
        val node = Bridge.awaitNode() ?: run {
            feedback("$APP_NAME did not start. Try again")
            return@launch
        }
        runCatching { node.syncClipboard(text, sensitive) }
            .onSuccess {
                // Only an actual delivery counts; skipped/failed sends are retried next focus.
                ClipFingerprints.remember(app, text)
                Log.i(TAG, if (sensitive) "CLIPSYNC sent (marked sensitive)" else "CLIPSYNC sent ${text.length} chars")
                feedback("Copied text sent to your enabled PCs")
            }
            .onFailure {
                Log.i(TAG, "CLIPSYNC deferred: ${it.message}")
                feedback("Not sent to every enabled PC. Check the connection and clipboard switches, then try again")
            }
    }
}
