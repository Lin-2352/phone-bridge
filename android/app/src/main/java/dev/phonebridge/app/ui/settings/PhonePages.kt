package dev.phonebridge.app.ui.settings

import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.ui.Alignment
import androidx.compose.foundation.layout.Row
import dev.phonebridge.app.ui.components.RelaySegmentedButton
import dev.phonebridge.app.ui.components.RelayTextButton
import android.content.Intent
import android.app.StatusBarManager
import android.content.Context
import android.graphics.drawable.Icon
import android.widget.Toast
import androidx.annotation.RequiresApi
import dev.phonebridge.app.BridgeTileService
import dev.phonebridge.app.R
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.AppLog
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.CheckResult
import dev.phonebridge.app.ClipImages
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.RelayDialog
import dev.phonebridge.app.RowAction
import dev.phonebridge.app.RowId
import dev.phonebridge.app.ScreenshotWatcher
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.checkForUpdate
import dev.phonebridge.app.isBatteryUnrestricted
import dev.phonebridge.app.letGoOfOldFolders
import dev.phonebridge.app.rowAction
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.setBridgeEnabled
import dev.phonebridge.app.treeLabel
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayRow
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.sought
import dev.phonebridge.app.ui.home.openSettings
import dev.phonebridge.app.ui.liteSwitch
import dev.phonebridge.app.ui.oemGuide
import dev.phonebridge.app.ui.oemOf
import dev.phonebridge.app.ui.openMakerSettings
import dev.phonebridge.app.ui.rememberLiteSignals
import dev.phonebridge.app.updateNote
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import dev.phonebridge.app.KeepText
import dev.phonebridge.app.SHOW_TEXT
import dev.phonebridge.app.Texts
import androidx.compose.foundation.layout.Column

/** Said under a switch that needs a PC, before there is one. */
internal const val PAIR_FIRST = "Pair a PC first"
internal const val CLIPBOARD_FIRST = "Turn on Share clipboard first"

@Composable
internal fun ClipboardPage(say: Say) {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    // A PC's own page, a new pairing and a removal change what the all-PCs switch says.
    val answers = Bridge.answersChanged.intValue
    val paired = Bridge.pcs.value.peers.isNotEmpty()
    var clipOn by remember(resumed, answers, paired) { mutableStateOf(paired && prefs.clipboardSyncAll) }
    val clipAny = clipOn || remember(resumed, answers, paired) { paired && prefs.clipboardSync }
    var sens by remember(resumed) { mutableStateOf(prefs.sendSensitive) }
    var images by remember(resumed) { mutableStateOf(prefs.clipboardImages) }
    var touchPush by remember(resumed) { mutableStateOf(prefs.clipboardTouchPush) }
    var shots by remember(resumed) { mutableStateOf(prefs.shareScreenshots && ClipImages.hasImageAccess(ctx)) }
    // Read again on every return: the person grants it on a page of Android's.
    val overlay = remember(resumed) { android.provider.Settings.canDrawOverlays(ctx) }
    // Android's own picture-access prompt: the user answers it, the switch follows the answer.
    val askPictures = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ ->
        val access = ClipImages.imageAccess(ctx)
        val granted = access == dev.phonebridge.app.ImageAccess.FULL
        shots = granted
        prefs.shareScreenshots = granted
        ScreenshotWatcher.sync(ctx)
        // The switch snapped back off: say why, and once Android will not ask again, open its settings page.
        val act = ctx as? android.app.Activity
        if (access == dev.phonebridge.app.ImageAccess.PARTIAL) {
            say(dev.phonebridge.app.PARTIAL_PHOTOS_TEXT, null) {}
            dev.phonebridge.app.ui.home.openAppDetails(ctx)
            return@rememberLauncherForActivityResult
        }
        when (photoDenial(granted, act?.shouldShowRequestPermissionRationale(ClipImages.imagePermission) ?: false)) {
            PhotoDenial.None -> {}
            PhotoDenial.Explain -> say("Screenshots need access to photos. Try again and choose Allow.", null) {}
            PhotoDenial.OpenSettings -> {
                say("Allow Photos in $APP_NAME's Android settings to send screenshots.", null) {}
                dev.phonebridge.app.ui.home.openAppDetails(ctx)
            }
        }
    }
    RelayCard {
        RelayRow(
            title = "Share clipboard",
            supporting = if (paired) "What you copy goes to your PC, and back" else PAIR_FIRST,
            checked = clipOn,
            switchEnabled = paired,
            onChecked = { on ->
                val apply = { clipOn = on; prefs.clipboardSync = on; Bridge.node?.setClipboardSync(on); dev.phonebridge.app.requestClipboardOverlay(ctx, on); dev.phonebridge.app.syncTouchWatch(ctx) }
                ctx.flipSwitch(SwitchKey.ShareClipboard, on) { apply() }
            },
        )
        RowDivider()
        val touchRowOn = dev.phonebridge.app.touchPushRowEnabled(prefs.clipboardSync, touchPush)
        RelayRow(
            title = "Send copies right away",
            supporting = if (!touchRowOn) CLIPBOARD_FIRST else if (touchPush && !overlay) "Needs Display over other apps. Turn this off and on to allow it" else "A copy arrives in about a second. It can briefly interrupt text selection, and Android shows a notice while it is on",
            checked = touchPush,
            onChecked = { touchPush = it; prefs.clipboardTouchPush = it; dev.phonebridge.app.requestClipboardOverlay(ctx, it); dev.phonebridge.app.syncTouchWatch(ctx) },
            switchEnabled = touchRowOn,
        )
        RowDivider()
        RelayRow(
            title = "Allow clipboard requests from PC",
            trailing = { Chevron() },
            supporting = if (overlay) "Allowed. Your PC can ask while this phone is unlocked" else "Tap to allow Display over other apps, so your PC can ask for what you copied",
            onClick = { dev.phonebridge.app.requestClipboardOverlay(ctx, true) },
        )
        Note("Android lets only the open app read the clipboard, so a new copy is sent when you open $APP_NAME. From anywhere else, use the Send clipboard tile or the Quick Settings panel. Copies from your PC arrive at any time.")
    }
    SectionHeader("Pictures")
    RelayCard {
        RelayRow(
            title = "Share copied images",
            supporting = if (!clipAny) CLIPBOARD_FIRST else "Pictures copied on your PC land here. Needs Share images on your PC",
            checked = images,
            onChecked = { images = it; prefs.clipboardImages = it; Bridge.node?.setClipboardImages(it) },
            switchEnabled = clipAny,
        )
        RowDivider()
        RelayRow(
            title = "Send new screenshots to PC",
            supporting = "Each screenshot goes to your PC's clipboard. Other photos never do. Needs Share images on your PC",
            checked = shots,
            onChecked = {
                if (!it) {
                    shots = false
                    prefs.shareScreenshots = false
                    ScreenshotWatcher.sync(ctx)
                } else if (ClipImages.hasImageAccess(ctx)) {
                    shots = true
                    prefs.shareScreenshots = true
                    ScreenshotWatcher.sync(ctx)
                } else {
                    askPictures.launch(ClipImages.imagePermissions)
                }
            },
        )
    }
    SectionHeader("Privacy")
    RelayCard {
        RelayRow(
            title = "Passwords and codes",
            supporting = if (!clipAny) CLIPBOARD_FIRST else if (sens) "On. Sent too, but kept out of clipboard history and notifications" else "Off. Text an app marks as sensitive never leaves this phone",
            checked = sens,
            onChecked = { v -> ctx.flipSwitch(SwitchKey.PasswordsAndCodes, v) { sens = v; prefs.sendSensitive = v } },
            switchEnabled = clipAny,
        )
    }
    MessageText()
}

/** "Show message text" and how long a text sent on purpose is kept (7.1), in the PC's words. */
@Composable
private fun MessageText() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    val secure = remember(resumed) { dev.phonebridge.app.Timeline.hasLock(ctx) }
    var keep by remember(resumed) { mutableStateOf(prefs.keepText) }
    SectionHeader("Message text")
    RelayCard {
        RelayRow(
            title = SHOW_TEXT,
            supporting = "Off shows the length, with an eye to read it",
            checked = Texts.all,
            onChecked = { on ->
                val apply = { prefs.showText = on; Texts.showAll(on) }
                // Turning it on asks for the unlock, as the eye does; off never asks.
                if (on) Texts.ask(ctx, apply) else apply()
            },
        )
        RowDivider()
        Column(Modifier.fillMaxWidth().sought("Keep message text for").padding(horizontal = Spacing.lg, vertical = Spacing.md)) {
            Text("Keep message text for", style = MaterialTheme.typography.bodyLarge)
            // One height for all four: "Until closed" takes two lines where the others take one.
            SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = Spacing.sm).height(IntrinsicSize.Min)) {
                KeepText.entries.forEachIndexed { i, k ->
                    RelaySegmentedButton(
                        // Without a screen lock nothing is saved, whatever was chosen before.
                        selected = k == if (secure) keep else KeepText.Closed,
                        onClick = { if (secure) { keep = k; dev.phonebridge.app.Timeline.setKeep(ctx, k) } },
                        shape = SegmentedButtonDefaults.itemShape(i, KeepText.entries.size),
                        modifier = Modifier.fillMaxHeight().heightIn(min = 48.dp),
                    ) { Text(k.label) }
                }
            }
        }
        if (!secure) Note("Message text stays in memory. Without a screen lock it is never saved.")
    }
}

@Composable
internal fun FilesPage() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    val answers = Bridge.answersChanged.intValue
    val paired = Bridge.pcs.value.peers.isNotEmpty()
    var auto by remember(resumed, answers, paired) { mutableStateOf(paired && prefs.autoAcceptAll) }
    var tree by remember(resumed) { mutableStateOf(prefs.saveTree) }
    var sendNow by remember(resumed) { mutableStateOf(prefs.sendWithoutConfirm) }
    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) {
            // Some document providers refuse to keep the grant; that must not crash, and the folder would be forgotten after a restart.
            val kept = runCatching { ctx.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) }.isSuccess
            if (!kept) {
                android.widget.Toast.makeText(ctx, "That folder cannot be kept. Choose another one", android.widget.Toast.LENGTH_LONG).show()
                return@rememberLauncherForActivityResult
            }
            prefs.saveTree = uri
            tree = uri
            letGoOfOldFolders(ctx, uri)
        }
    }
    SectionHeader("Receiving")
    RelayCard {
        RelayRow(
            title = "Accept from my devices automatically",
            supporting = if (paired) "Only paired devices can send" else PAIR_FIRST,
            checked = auto,
            switchEnabled = paired,
            onChecked = { on ->
                val apply = { auto = on; prefs.autoAccept = on; Bridge.node?.setAutoAccept(on) }
                ctx.flipSwitch(SwitchKey.AcceptAutomatically, on) { apply() }
            },
        )
        RowDivider()
        RelayRow(
            title = "Save files to",
            supporting = treeLabel(tree),
            trailing = if (tree != null) ({
                RelayTextButton(
                    onClick = {
                        prefs.saveTree = null
                        tree = null
                        letGoOfOldFolders(ctx, null)
                    },
                    modifier = Modifier.heightIn(min = 48.dp),
                ) { Text("Reset") }
            }) else ({ Chevron() }),
            onClick = { pickFolder.launch(null) },
        )
    }
    SectionHeader("Sending")
    RelayCard {
        RelayRow(
            title = "Send without confirming",
            supporting = "Files and text you share to a PC go straight there",
            checked = sendNow,
            onChecked = { on ->
                ctx.flipSwitch(SwitchKey.SendWithoutConfirm, on) { sendNow = on; prefs.sendWithoutConfirm = on }
            },
        )
    }
}

@Composable
internal fun AppearancePage() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    // What turns lite on besides its switch (battery saver, animations off ...): the switch shows the state in effect (C10.2).
    val liteSignals = rememberLiteSignals(forced = ThemeChoice.liteForced.value, slowFrames = dev.phonebridge.app.ui.LocalSlowFrames.current)
    AddRows()
    SectionHeader("Theme")
    RelayCard {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().sought("Theme").padding(horizontal = Spacing.lg, vertical = Spacing.md)) {
            listOf("System", "Light", "Dark").forEachIndexed { i, label ->
                RelaySegmentedButton(
                    selected = ThemeChoice.mode.intValue == i,
                    onClick = { ThemeChoice.mode.intValue = i; prefs.theme = i },
                    shape = SegmentedButtonDefaults.itemShape(i, 3),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) { Text(label) }
            }
        }
    }
    SectionHeader("Colours")
    RelayCard {
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().sought("Look").padding(horizontal = Spacing.lg, vertical = Spacing.md)) {
            listOf("Wallpaper colours", "Relay colours").forEachIndexed { i, label ->
                RelaySegmentedButton(
                    selected = ThemeChoice.look.intValue == i,
                    onClick = { ThemeChoice.look.intValue = i; prefs.themeLook = i; dev.phonebridge.app.widget.RelayWidget.update(ctx) },
                    shape = SegmentedButtonDefaults.itemShape(i, 2),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) { Text(label) }
            }
        }
    }
    SectionHeader("Movement and effects")
    RelayCard {
        val lite = liteSwitch(ThemeChoice.liteForced.value, liteSignals)
        RelayRow(
            title = "Lite mode",
            supporting = lite.supporting,
            checked = lite.checked,
            onChecked = { if (lite.enabled) { ThemeChoice.liteForced.value = it; prefs.liteForced = it } },
            switchEnabled = lite.enabled,
        )
    }
}

@Composable
internal fun SecurityPage() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    var confirmDisconnect by rememberSaveable { mutableStateOf(false) }
    if (confirmDisconnect) {
        ConfirmRow(rowAction(RowId.DisconnectEverything), onDone = { confirmDisconnect = false }) {
            dev.phonebridge.app.disconnectEverything(ctx)
        }
    }
    RelayCard {
        // An unlock needs a screen lock; without one the switch says so and stays off.
        val secure = remember(resumed) { ctx.getSystemService(android.app.KeyguardManager::class.java)?.isDeviceSecure == true }
        var gateOn by remember(resumed) { mutableStateOf(prefs.unlockGate && secure) }
        RelayRow(
            title = "Ask for unlock before sensitive actions",
            supporting = if (secure) "Allowing, always-allow and pairing ask for your fingerprint or screen lock"
            else "Set a screen lock first",
            checked = gateOn,
            switchEnabled = secure,
            onChecked = { on ->
                val apply = { gateOn = on; prefs.unlockGate = on }
                val a = (ctx as? androidx.fragment.app.FragmentActivity)
                // Turning the gate off takes one unlock; turning it on needs none.
                if (secure && !on && a != null) a.gated(Guarded.GateOff, "Turn off the unlock gate") { apply() }
                else if (secure) apply()
            },
        )
        RowDivider()
        var askFiles by remember { mutableStateOf(prefs.askUnlockForFiles) }
        RelayRow(
            title = "Ask to unlock before accepting a file",
            supporting = if (gateOn) "Accept on a file's notification asks for your fingerprint or screen lock" else "Needs the unlock above to be on",
            checked = askFiles,
            switchEnabled = gateOn,
            onChecked = { on ->
                val apply = { askFiles = on; prefs.askUnlockForFiles = on }
                val a = (ctx as? androidx.fragment.app.FragmentActivity)
                // Turning it off lets files in with a tap, so it takes one unlock; turning it on needs none.
                if (!on && a != null) a.gated(Guarded.GateOff, "Stop asking to unlock before accepting a file") { apply() }
                else if (on) apply()
            },
        )
        RowDivider()
        BankingAppsRow()
    }
    RelayCard {
        RelayRow(
            title = "Disconnect everything",
            supporting = "Closes every connection, stops every share, turns every \"always allow\" off and pauses $APP_NAME until you turn it on again",
            danger = true,
            // It ends every connection and every "always allow" at once, so it asks first (C2.4, rowAction).
            onClick = {
                if (rowAction(RowId.DisconnectEverything) is RowAction.Confirm) confirmDisconnect = true
                else dev.phonebridge.app.disconnectEverything(ctx)
            },
        )
    }
}

@Composable
internal fun BackgroundPage() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    RelayCard {
        RelayRow(
            title = APP_NAME,
            supporting = dev.phonebridge.app.relayRowLine(
                Bridge.running.value, dev.phonebridge.app.Prefs(ctx).identityLost, starting = !Bridge.running.value && Bridge.shownOn(),
            ),
            checked = Bridge.shownOn(),
            onChecked = { setBridgeEnabled(ctx, it) },
        )
        RowDivider()
        val maker = oemGuide(oemOf(android.os.Build.MANUFACTURER, android.os.Build.BRAND))
        RelayRow(
            title = "Your phone's background settings",
            trailing = { Chevron() },
            supporting = maker.steps.joinToString(" "),
            onClick = { openMakerSettings(ctx) },
        )
        RowDivider()
        val unrestricted = remember(resumed) { mutableStateOf(isBatteryUnrestricted(ctx)) }
        RelayRow(
            title = "Keep running in background",
            supporting = if (unrestricted.value) "Android lets $APP_NAME come back by itself if the phone runs low on memory"
            else "Recommended. Without it, Android may stop $APP_NAME when memory is low until you open it again",
            trailing = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(if (unrestricted.value) "On" else "Off", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge)
                    Chevron()
                }
            },
            onClick = {
                if (!unrestricted.value) {
                    openSettings(
                        ctx,
                        Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
                            .setData(Uri.parse("package:${ctx.packageName}")),
                    )
                } else {
                    openSettings(ctx, Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                }
            },
        )
    }
}

@Composable
internal fun AboutPage(say: Say) {
    RelayCard {
        UpdateRow()
        RowDivider()
        AboutRows(say)
    }
    SectionHeader("Logs")
    RelayCard { LogRows(say) }
}

/** The texts Relay carries with it, and the way to report a problem. */
@Composable
private fun AboutRows(say: Say) {
    val ctx = LocalContext.current
    // The open text's file and title; kept across rotation.
    var open by rememberSaveable { mutableStateOf<String?>(null) }
    AboutText.entries.forEach { t ->
        if (t != AboutText.entries.first()) RowDivider()
        RelayRow(title = t.title, trailing = { Chevron() }, onClick = { open = t.name })
    }
    RowDivider()
    RelayRow(
        title = "Report a problem",
        supporting = "Opens the project's issue page. Export logs below to attach them",
        trailing = { Chevron() },
        onClick = {
            val page = Intent(Intent.ACTION_VIEW, Uri.parse(REPORT_URL))
            if (runCatching { ctx.startActivity(page) }.isFailure) say("No app can open the page", null) {}
        },
    )
    val shown = AboutText.entries.firstOrNull { it.name == open } ?: return
    val text = remember(shown) { ctx.assets.open(shown.asset).bufferedReader().use { it.readText() } }
    RelayDialog(title = shown.title, onDismissRequest = { open = null }, confirmText = "Close", onConfirm = { open = null }) {
        Text(text, style = MaterialTheme.typography.bodyMedium)
    }
}

internal const val REPORT_URL = "https://github.com/Lin-2352/phone-bridge/issues/new"

internal enum class AboutText(val title: String, val asset: String) {
    WhatsNew("What's new", "whats_new.txt"),
    Help("Help", "help.txt"),
    Licences("Licences", "licences.txt"),
}

/** The add rows that are not drawn now, so search does not offer them. */
internal fun hiddenAddRows(ctx: android.content.Context): Set<String> = buildSet {
    if (Build.VERSION.SDK_INT < 33 || Prefs(ctx).tileAdded) add("Add quick tile")
    if (!canAddWidget(ctx)) add("Add widget")
}

private fun canAddWidget(ctx: android.content.Context): Boolean {
    val manager = android.appwidget.AppWidgetManager.getInstance(ctx) ?: return false
    val widget = android.content.ComponentName(ctx, dev.phonebridge.app.widget.RelayWidgetReceiver::class.java)
    return manager.isRequestPinAppWidgetSupported && manager.getAppWidgetIds(widget).isEmpty()
}

/** "Add quick tile" (Android 13 can be asked) and "Add widget" (the launcher can), each only while it is not there yet. */
@Composable
internal fun AddRows() {
    val ctx = LocalContext.current
    val manager = remember { android.appwidget.AppWidgetManager.getInstance(ctx) }
    val widget = remember { android.content.ComponentName(ctx, dev.phonebridge.app.widget.RelayWidgetReceiver::class.java) }
    val resumed = LocalResumeCount.current
    // Read again on resume: the launcher's own dialog is what adds it.
    val noWidget = remember(resumed) { canAddWidget(ctx) }
    // Android's tile dialog need not pause the screen, so its answer sets this as well.
    var tileThere by remember(resumed) { mutableStateOf(Prefs(ctx).tileAdded) }
    val noTile = Build.VERSION.SDK_INT >= 33 && !tileThere
    if (!noWidget && !noTile) return
    RelayCard {
        if (Build.VERSION.SDK_INT >= 33 && !tileThere) {
            RelayRow(
                title = "Add quick tile",
                supporting = "Turn $APP_NAME on or off from Quick Settings",
                onClick = { askForTile(ctx) { tileThere = true } },
            )
        }
        if (noTile && noWidget) RowDivider()
        if (noWidget) {
            RelayRow(
                title = "Add widget",
                supporting = "Send from the home screen",
                onClick = { manager?.requestPinAppWidget(widget, null, null) },
            )
        }
    }
}

@RequiresApi(33)
private fun askForTile(ctx: Context, added: () -> Unit) {
    ctx.getSystemService(StatusBarManager::class.java).requestAddTileService(
        android.content.ComponentName(ctx, BridgeTileService::class.java),
        APP_NAME,
        Icon.createWithResource(ctx, R.drawable.ic_stat_bridge),
        ctx.mainExecutor,
    ) { result ->
        when (result) {
            StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED, StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED -> {
                Prefs(ctx).tileAdded = true
                added()
            }
            StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_NOT_ADDED -> Unit
            // Android refused to ask at all: say how to do it by hand.
            else -> Toast.makeText(ctx, "Add the $APP_NAME tile from the Quick Settings edit button", Toast.LENGTH_LONG).show()
        }
    }
}

/** An update check's answer as strings ("up" / "found", tag, url / "failed", why); nothing saved means no answer. */
private val CheckResultSaver = androidx.compose.runtime.saveable.listSaver<CheckResult?, String>(
    save = { r ->
        when (r) {
            null -> emptyList()
            CheckResult.UpToDate -> listOf("up")
            is CheckResult.Found -> listOf("found", r.tag, r.url)
            is CheckResult.Failed -> listOf("failed", r.why)
        }
    },
    restore = { l ->
        when (l.getOrNull(0)) {
            "up" -> CheckResult.UpToDate
            "found" -> CheckResult.Found(l[1], l[2])
            "failed" -> CheckResult.Failed(l[1])
            else -> null
        }
    },
)

/** Check for updates: asks GitHub's release list only when tapped; a found release opens its page. */
@Composable
private fun UpdateRow() {
    val ctx = LocalContext.current
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val installed = remember {
        runCatching { ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName }.getOrNull() ?: ""
    }
    // The answer stays on screen across rotation, saved as plain strings.
    var result by rememberSaveable(stateSaver = CheckResultSaver) { mutableStateOf<CheckResult?>(null) }
    var checking by remember { mutableStateOf(false) }
    RelayRow(
        title = if (result is CheckResult.Found) "Open the release page" else "Check for updates",
        trailing = if (result is CheckResult.Found) ({ Chevron() }) else null,
        supporting = if (checking) "Checking\u2026" else updateNote(result, installed),
        onClick = {
            val found = result as? CheckResult.Found
            if (found != null) {
                runCatching { ctx.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(found.url)).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)) }
            } else if (!checking) {
                checking = true
                scope.launch {
                    result = withContext(kotlinx.coroutines.Dispatchers.IO) { checkForUpdate(ctx) }
                    checking = false
                }
            }
        },
    )
}

/**
 * The question a row asks before it acts ([rowAction]): the action on the right (red when destructive), Cancel on its
 * left (C2). [onDone] closes it either way; [run] only on the confirm. A row that runs at once never shows it.
 */
@Composable
private fun ConfirmRow(action: RowAction, onDone: () -> Unit, run: () -> Unit) {
    // Only a row that asks first opens it; the row runs a RowAction.Run itself.
    val ask = action as? RowAction.Confirm ?: return
    RelayDialog(
        title = ask.title,
        onDismissRequest = onDone,
        confirmText = ask.confirmText,
        destructive = ask.destructive,
        onConfirm = { onDone(); run() },
        dismissText = "Cancel",
    ) {
        // A tap through another app's overlay never confirms it.
        dev.phonebridge.app.IgnoreObscuredTouches()
        Text(ask.body, style = MaterialTheme.typography.bodyMedium)
    }
}

/** Bytes and days of the log on disk. It reads the folder: never on the main thread. A test counts who asks. */
internal var logStats: () -> Pair<Long, Int> = { AppLog.sizeBytes() to AppLog.dayCount() }

/** Keep logs, Log size, Export logs and Clear all logs: the day-by-day log on this phone. */
@Composable
internal fun LogRows(say: Say) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var keep by remember { mutableStateOf(prefs.keepLogs) }
    // Null until it has been counted.
    var stats by remember { mutableStateOf<Pair<Long, Int>?>(null) }
    suspend fun count() { stats = withContext(kotlinx.coroutines.Dispatchers.IO) { logStats() } }
    androidx.compose.runtime.LaunchedEffect(Unit) { count() }
    var confirming by rememberSaveable { mutableStateOf(false) }
    var note by rememberSaveable { mutableStateOf<String?>(null) }
    fun refresh() {
        note = null // a stale "No logs to export" must not hide the real size
        scope.launch { count() }
    }
    if (confirming) {
        ConfirmRow(rowAction(RowId.ClearAllLogs, logSize = dev.phonebridge.app.sizeText(stats?.first ?: 0L)), onDone = { confirming = false }) {
            val cleared = AppLog.clearAll()
            refresh()
            if (!cleared) note = "Couldn't clear the logs"
        }
    }
    RelayRow(
        title = "Keep logs",
        supporting = "Technical notes about connections and transfers, to find problems. Never clipboard text, notifications or file contents",
        checked = keep,
        onChecked = { keep = it; prefs.keepLogs = it; AppLog.setEnabled(it); refresh() },
    )
    RowDivider()
    RelayRow(
        title = "Log size",
        supporting = note ?: stats?.let { (size, days) -> "${dev.phonebridge.app.sizeText(size)} in $days ${if (days == 1) "day" else "days"}" } ?: "Counting…",
        onClick = { refresh() },
    )
    RowDivider()
    RelayRow(
        title = "Export logs",
        trailing = { Chevron() },
        supporting = "Share a zip of the daily logs",
        onClick = {
            // Zipping the logs reads the disk: off the main thread.
            scope.launch {
                val i = withContext(kotlinx.coroutines.Dispatchers.IO) { runCatching { AppLog.exportIntent(ctx) }.getOrNull() }
                if (i == null) say("No logs to export", null) {}
                else if (runCatching { ctx.startActivity(i) }.isFailure) say("No app can share the logs", null) {}
            }
        },
    )
    RowDivider()
    RelayRow(
        title = "Clear all logs",
        supporting = "Delete every daily log on this phone",
        danger = true,
        onClick = {
            refresh()
            if (rowAction(RowId.ClearAllLogs) is RowAction.Confirm) confirming = true
            else if (!AppLog.clearAll()) note = "Couldn't clear the logs" else refresh()
        },
    )
}

/** One tap that switches off what Relay has on that banking apps commonly refuse (see [bankingLine]). */
@Composable
private fun BankingAppsRow() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val resumed = LocalResumeCount.current
    val control = ControlService.running.value
    var tapped by remember { mutableStateOf(0) }
    val relay = remember(control, resumed, tapped) {
        dev.phonebridge.app.relayThingsOn(control, prefs.keepControlOn, prefs.audioKeysViaControl, prefs.clipboardTouchPush)
    }
    val phone = remember(resumed) {
        fun on(name: String) = android.provider.Settings.Global.getInt(ctx.contentResolver, name, 0) == 1
        dev.phonebridge.app.phoneThingsOn(
            usbDebugging = on(android.provider.Settings.Global.ADB_ENABLED),
            developerOptions = on(android.provider.Settings.Global.DEVELOPMENT_SETTINGS_ENABLED),
            overlay = android.provider.Settings.canDrawOverlays(ctx),
        )
    }
    RelayRow(
        title = "Make way for banking apps",
        supporting = dev.phonebridge.app.bankingLine(relay, phone),
        onClick = {
            prefs.keepControlOn = false
            prefs.audioKeysViaControl = false
            prefs.clipboardTouchPush = false
            dev.phonebridge.app.syncTouchWatch(ctx)
            ControlService.instance?.let {
                Bridge.node?.stopControl()
                it.disableSelf()
            }
            tapped++
        },
    )
}
