package dev.phonebridge.app

import dev.phonebridge.app.ui.components.RelayTonalButton
import dev.phonebridge.app.ui.components.RelayTextButton
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectTapGestures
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
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.fragment.app.FragmentActivity
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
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
    if (on) Bridge.noteStarting() else Bridge.startingSince = 0L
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

    override fun onTileAdded() {
        Prefs(this).tileAdded = true
    }

    override fun onTileRemoved() {
        Prefs(this).tileAdded = false
    }

    override fun onStartListening() {
        // A tile added before this was noted listens too: it is there.
        Prefs(this).tileAdded = true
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
 * shade behind, a card with the master switch, the options, *Open Relay* and
 * *Done*. Reading the clipboard requires a tap on Send clipboard now, even
 * though the panel has focus.
 */
class QuickPanelActivity : FragmentActivity() {
    private lateinit var prefs: Prefs

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SecureWindow.apply(this)
        prefs = Prefs(this)
        if (Bridge.node == null) Bridge.pcsChanged(this)
        ThemeChoice.loadFrom(prefs)
        if (Build.VERSION.SDK_INT >= 31) {
            window.addFlags(WindowManager.LayoutParams.FLAG_BLUR_BEHIND)
            window.attributes = window.attributes.apply { blurBehindRadius = 80 }
        }
        setContent {
            RelayTheme {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    // Beside the panel, not round it: round it, this would take every word in it for its own name.
                    Box(
                        Modifier
                            .fillMaxSize()
                            .background(Color.Black.copy(alpha = 0.35f))
                            .clickable(remember { MutableInteractionSource() }, null) { finish() }
                            .semantics { contentDescription = "Close" },
                    )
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
        // Before the first pairing nothing is shared with anyone, whatever the stored choices say.
        val paired = Bridge.pcs.value.peers.isNotEmpty()
        var clip by remember(paired) { mutableStateOf(paired && prefs.clipboardSyncAll) }
        var sens by remember { mutableStateOf(prefs.sendSensitive) }
        var auto by remember(paired) { mutableStateOf(paired && prefs.autoAcceptAll) }
        val clipboard = clipboardPanel(on, prefs.clipboardSync, clip)
        val linked = Bridge.linked.value != null
        // Why a row cannot be used, said in place of what it does; null while it can.
        val blocked = when {
            !on -> "Turn on $APP_NAME first"
            !paired -> dev.phonebridge.app.ui.settings.PAIR_FIRST
            else -> null
        }
        val noClip = blocked ?: if (!prefs.clipboardSync) dev.phonebridge.app.ui.settings.CLIPBOARD_FIRST else null
        val away = "Your PC is not connected".takeUnless { linked }
        Column(
            Modifier
                .padding(horizontal = Spacing.lg)
                .fillMaxWidth()
                .clip(RoundedCornerShape(Radius.hero))
                .background(MaterialTheme.colorScheme.surfaceContainer)
                // A tap on the panel stays on it, without being a button.
                .pointerInput(Unit) { detectTapGestures {} }
                .verticalScroll(rememberScrollState())
                .padding(vertical = Spacing.lg),
        ) {
            // What Relay says and its switch are one row, on the same lines as those below it.
            dev.phonebridge.app.ui.components.RelayRow(
                title = APP_NAME,
                supporting = if (on) Bridge.status(this@QuickPanelActivity, serviceUp = on).line else "Off. Your PC cannot reach this phone",
                checked = on,
                // With the keys lost nothing starts (Relay opens on the reset): the switch must not read on.
                onChecked = { on = startsOnOpen(it, Prefs(this@QuickPanelActivity).identityLost); setBridgeEnabled(this@QuickPanelActivity, it) },
            )
            dev.phonebridge.app.ui.components.RowDivider()
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Share clipboard",
                supporting = blocked ?: "Copy on one device, paste on the other",
                checked = clipboard.checked,
                onChecked = { v ->
                    // The same unlock as Settings before it turns on; a cancelled one leaves the switch and the setting as they were.
                    flipSwitch(SwitchKey.ShareClipboard, v) { clip = v; prefs.clipboardSync = v; Bridge.node?.setClipboardSync(v); requestClipboardOverlay(this@QuickPanelActivity, v) }
                },
                switchEnabled = on && paired,
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Send clipboard now",
                supporting = noClip ?: "Text only. For a picture, use the Send clipboard tile",
                onClick = { shareClipboardIfChanged(this@QuickPanelActivity, prefs, manual = true) },
                enabled = clipboard.canSend,
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Passwords and codes",
                supporting = noClip ?: "Share them too. Kept out of clipboard history",
                checked = sens,
                onChecked = { v -> flipSwitch(SwitchKey.PasswordsAndCodes, v) { sens = v; prefs.sendSensitive = v } },
                switchEnabled = clipboard.canSend,
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Accept files automatically",
                supporting = blocked ?: "From your paired PC only",
                checked = auto,
                onChecked = { v -> flipSwitch(SwitchKey.AcceptAutomatically, v) { auto = v; prefs.autoAccept = v; Bridge.node?.setAutoAccept(v) } },
                switchEnabled = on && paired,
            )
            dev.phonebridge.app.ui.components.RelayRow(
                title = "Touchpad and keyboard",
                trailing = { dev.phonebridge.app.ui.settings.Chevron() },
                supporting = blocked ?: away ?: "Control your PC from this phone",
                onClick = {
                    startActivity(Intent(this@QuickPanelActivity, TouchpadActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    finish()
                },
                enabled = on && linked,
            )
            Row(Modifier.fillMaxWidth().padding(start = Spacing.xs, end = Spacing.lg, top = Spacing.sm), Arrangement.SpaceBetween, Alignment.CenterVertically) {
                RelayTextButton(onClick = {
                    startActivity(Intent(this@QuickPanelActivity, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    finish()
                }) { Text("Open $APP_NAME") }
                RelayTonalButton(onClick = { finish() }) { Text("Done") }
            }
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
    val copiedAt = ctx.getSystemService(ClipboardManager::class.java).primaryClipDescription?.timestamp ?: 0L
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
        if (Bridge.awaitNode() == null) {
            feedback("$APP_NAME did not start. Try again")
            return@launch
        }
        // Asked for by hand, it goes to every PC, also to one that has this copy.
        runCatching {
            val out = PullClip.sendText(app, text, sensitive, copiedAt, again = manual)
            // Without a tap it is said once until a copy is taken again; a tap is always answered.
            val news = autoRefusal.say(out.refused)
            if (out.refused && manual) feedback(CLIP_REFUSED) else if (news) notifyInfo(app, "Couldn't send the clipboard", CLIP_REFUSED)
            check(!out.missed) { "a PC missed it" }
            out
        }
            .onSuccess {
                if (it.refused) return@onSuccess
                Log.i(TAG, if (sensitive) "CLIPSYNC sent (marked sensitive)" else "CLIPSYNC sent ${text.length} chars")
                feedback("Copied text sent to your enabled PCs")
            }
            // Only an actual delivery counts; skipped/failed sends are retried next focus.
            .onFailure {
                Log.i(TAG, "CLIPSYNC deferred: ${it.message}")
                feedback("Not sent to every enabled PC. Check the connection and clipboard switches, then try again")
            }
    }
}
