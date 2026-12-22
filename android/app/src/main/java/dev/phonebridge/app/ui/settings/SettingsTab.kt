package dev.phonebridge.app.ui.settings

import dev.phonebridge.app.NoteUnit
import dev.phonebridge.app.infoTimeoutMs
import dev.phonebridge.app.noteAmount
import dev.phonebridge.app.noteTimeText
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenuItem
import dev.phonebridge.app.ui.components.RelayMenu
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material.icons.filled.ScreenShare
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.runtime.remember
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.CheckResult
import dev.phonebridge.app.checkForUpdate
import dev.phonebridge.app.updateNote
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.RESTRICTED_HELP
import dev.phonebridge.app.advancedProtectionBlocksControl
import dev.phonebridge.app.advancedProtectionOn
import dev.phonebridge.app.needsRestrictedSettingsHelp
import dev.phonebridge.app.openAppInfo
import dev.phonebridge.app.packageSource
import dev.phonebridge.app.AppLog
import dev.phonebridge.app.AudioShare
import dev.phonebridge.app.audio.AudioDirection
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.notifyInfo
import dev.phonebridge.app.CameraShare
import dev.phonebridge.app.ClipImages
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.controlSettingsIntent
import dev.phonebridge.app.Group
import dev.phonebridge.app.NotifyListener
import dev.phonebridge.app.PbService
import dev.phonebridge.app.PhoneSpeaker
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.Radius
import dev.phonebridge.app.RelayDialog
import dev.phonebridge.app.RowAction
import dev.phonebridge.app.RowId
import dev.phonebridge.app.rowAction
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.ScreenShare
import dev.phonebridge.app.ScreenshotWatcher
import dev.phonebridge.app.SettingsNav
import dev.phonebridge.app.StatusInput
import dev.phonebridge.app.groupTitle
import dev.phonebridge.app.hasNotifyAccess
import dev.phonebridge.app.isBatteryUnrestricted
import dev.phonebridge.app.pruneAllowed
import dev.phonebridge.app.searchSettings
import dev.phonebridge.app.setBridgeEnabled
import dev.phonebridge.app.statusLine
import dev.phonebridge.app.treeLabel
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.home.openSettings
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.liteSwitch
import dev.phonebridge.app.ui.oemGuide
import dev.phonebridge.app.ui.oemOf
import dev.phonebridge.app.ui.openMakerSettings
import dev.phonebridge.app.ui.rememberLiteSignals
import dev.phonebridge.app.ui.components.RelaySnackbarHost
import dev.phonebridge.app.ui.components.CategoryRow
import dev.phonebridge.app.ui.components.PillSearch
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayRow
import dev.phonebridge.app.ui.components.RelayTint
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.animationsEnabled
import dev.phonebridge.app.ui.components.tintColor

/** A "who is using this now" strip with a Stop button, shown above a page's rows while it applies. */
@Composable
private fun LiveBanner(text: String, onStop: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 4.dp)
            .clip(RoundedCornerShape(Radius.chip))
            .background(MaterialTheme.colorScheme.primaryContainer)
            .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text,
            color = MaterialTheme.colorScheme.onPrimaryContainer,
            style = MaterialTheme.typography.titleSmall,
            modifier = Modifier.weight(1f),
        )
        Button(onClick = onStop, modifier = Modifier.heightIn(min = 48.dp).semantics { contentDescription = "Stop. $text" }) { Text("Stop") }
    }
}

/**
 * Whether the accessibility service is running, re-read every second: it switches itself off after each control
 * session without the app leaving the screen, so a read on resume alone would keep saying "On".
 */
@Composable
private fun rememberControlServiceOn(): Boolean {
    val resumed = LocalResumeCount.current
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    val on by produceState(ControlService.instance != null, resumed, owner) {
        // Only while on screen: in the background nobody reads it, and the next start reads it again at once.
        owner.lifecycle.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.STARTED) {
            while (true) {
                value = ControlService.instance != null
                delay(1000)
            }
        }
    }
    return on
}

/**
 * "Let my PC control this phone": on = the PC takes over without asking;
 * off = each request asks on the phone, and turning it off during a
 * session ends control. Shows who is in control, with a Stop button.
 */
@Composable
private fun ControlFromPc() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val serviceOn = rememberControlServiceOn()
    val serviceStuck = remember(resumed, serviceOn) { !serviceOn && ControlService.enabledInSettings(ctx) }
    val restricted = remember(resumed, serviceOn) { needsRestrictedSettingsHelp(Build.VERSION.SDK_INT, packageSource(ctx), serviceOn) }
    val apBlocks = remember(resumed) { advancedProtectionBlocksControl(Build.VERSION.SDK_INT, advancedProtectionOn(ctx)) }
    val allow = Bridge.allowControl.value
    val answers = Bridge.answersChanged.intValue
    val someControl = remember(answers, allow) { Prefs(ctx).allPcs(dev.phonebridge.app.devices.ConsentKind.Control) == dev.phonebridge.app.devices.AllPcsState.Some }
    val controller = Bridge.controlledBy.value
    if (controller != null) LiveBanner("$controller is controlling this phone") { Bridge.node?.stopControl() }
    val opener = rememberAccessOpener()
    RelayRow(
        title = "Let my PC control this phone",
        supporting = when {
            apBlocks -> "Advanced Protection is on: Android doesn't let apps like $APP_NAME control the phone"
            serviceStuck -> "Android stopped “$APP_NAME control”. Tap, then turn it off and on again"
            !serviceOn && restricted -> RESTRICTED_HELP + ". Then turn this on"
            !serviceOn -> "Needs “$APP_NAME control” in Accessibility settings. Tap to turn it on"
            allow -> "On, without asking. Ctrl+Alt+P on your PC uses its mouse and keyboard here, and again to return"
            // Some PCs Always, some not: "asks you first" would be false for the Always ones.
            someControl -> dev.phonebridge.app.devices.SOME_PCS_ALLOWED
            else -> "Off. When your PC asks, this phone asks you first"
        },
        checked = allow,
        onChecked = { on ->
            // Relay control not running: the switch can't be on yet, so this only leads there and grants nothing.
            // On makes every paired PC Always for control: the unlock first (gateFor); off never asks.
            if (on && !serviceOn) opener(SpecialAccess.Control) else ctx.flipSwitch(SwitchKey.LetPcControl, on) { Bridge.setAllowControl(ctx, on) }
        },
        onClick = when {
            !serviceOn && restricted && !serviceStuck -> ({ openAppInfo(ctx) })
            !serviceOn -> ({ opener(SpecialAccess.Control) })
            else -> null
        },
    )
    val prefs = remember { Prefs(ctx) }
    var keepOn by remember(resumed) { mutableStateOf(prefs.keepControlOn) }
    RelayRow(
        title = "Keep Control on between sessions",
        supporting = if (keepOn) {
            "On. No trip to Accessibility settings each time. Your PC's input still pauses while this phone is locked. Some banking apps refuse to open while it's on"
        } else {
            "Off. $APP_NAME control switches itself off after each session, so banking apps open normally"
        },
        checked = keepOn,
        onChecked = { v ->
            keepOn = v
            prefs.keepControlOn = v
        },
    )
}

/**
 * "Audio": who hears this phone now (with Stop), and whether a PC's request needs Relay's own yes first.
 * Android's capture prompt always shows. PC audio playing here is asked on the PC, so it has no switch here;
 * the microphone is never offered by the PC and has no switch either.
 */
@Composable
private fun AudioToPc() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    // Re-read when a PC's own answer changes (its permissions dialog, a question's "Always allow"): minor 9.
    val answers = Bridge.answersChanged.intValue
    var skip by remember(answers) { mutableStateOf(prefs.audioSkipConfirmPhoneToPc) }
    val someAudio = remember(answers, skip) { prefs.allPcs(dev.phonebridge.app.devices.ConsentKind.Audio) == dev.phonebridge.app.devices.AllPcsState.Some }
    var silence by remember { mutableStateOf(prefs.audioSilencePhone) }
    var silenceEarphones by remember { mutableStateOf(prefs.audioSilenceEarphones) }
    val listener = AudioShare.sharingWith.value
    if (listener != null) LiveBanner("$listener can hear this phone") { AudioShare.stop(AudioDirection.PHONE_TO_PC) }
    val from = AudioShare.playingFrom.value
    if (from != null) LiveBanner("Playing audio from $from") { AudioShare.stop(AudioDirection.PC_TO_PHONE) }
    val held = AudioShare.heldFor.value
    if (held != null) LiveBanner("Waiting for $held to reconnect") { AudioShare.stop(AudioDirection.PHONE_TO_PC) }
    RelayRow(
        title = "Share this phone's audio without asking",
        supporting = when {
            skip -> "On. $APP_NAME's own question is skipped. The microphone is never skipped"
            someAudio -> dev.phonebridge.app.devices.SOME_PCS_ALLOWED
            else -> "Off. This phone asks you first, then Android asks to capture"
        },
        checked = skip,
        onChecked = { v ->
            // Read back: the switch shows what every paired PC now has, not only what was tapped.
            val apply = { prefs.audioSkipConfirmPhoneToPc = v; skip = prefs.audioSkipConfirmPhoneToPc }
            // Skipping the question lets a PC start listening without asking: turning it on is guarded (gateFor); off only removes access.
            ctx.flipSwitch(SwitchKey.ShareAudioWithoutAsking, v) { apply() }
        },
    )
    if (dev.phonebridge.app.audio.HELPER_OFFERED) HelperRow()
    // Re-read when the row is drawn: the user comes back from Android's page.
    val overDisplay = android.provider.Settings.canDrawOverlays(ctx)
    val captureAllowed = runCatching {
        ctx.getSystemService(android.app.AppOpsManager::class.java).unsafeCheckOpNoThrow(
            "android:project_media",
            android.os.Process.myUid(),
            ctx.packageName,
        ) == android.app.AppOpsManager.MODE_ALLOWED
    }.getOrDefault(false)
    // The helper needs neither of these, so this row is only for phones without it.
    if (!prefs.audioHelperPaired) {
        RelayRow(
            title = "Start from the PC with nothing to tap",
            supporting = dev.phonebridge.app.handsFreeAudioText(overDisplay, captureAllowed),
            onClick = {
                val i = android.content.Intent(
                    android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                    android.net.Uri.parse("package:${ctx.packageName}"),
                )
                runCatching { ctx.startActivity(i) }
            },
        )
    }
    RelayRow(
        title = "Silence this phone while streaming",
        supporting = dev.phonebridge.app.audio.silenceRowText(silence, prefs.audioSilenceUnsupported),
        checked = silence,
        onChecked = { v ->
            silence = v
            prefs.audioSilencePhone = v
            if (v) {
                prefs.audioSilenceUnsupported = false
            }
            val app = ctx.applicationContext
            dev.phonebridge.app.audio.VolumeJobs.shared.submit { PhoneSpeaker.settingChanged(app) }
        },
    )
    if (silence) {
        var keysEverywhere by remember { mutableStateOf(prefs.audioKeysViaControl) }
        // Read again when the user comes back from Android's Accessibility page.
        val back = LocalResumeCount.current
        val controlOn = remember(back) { ControlService.enabledInSettings(ctx) }
        RelayRow(
            title = "Volume keys in every app",
            supporting = when {
                !keysEverywhere -> "Off. In YouTube and Instagram the keys move the phone's own bar. Turn on to set the PC's level there too, through $APP_NAME control"
                controlOn -> "On. $APP_NAME control holds the keys while a share runs, then switches itself off so banking apps work again"
                else -> "On, but $APP_NAME control is off. Tap here to turn it on before sharing; it switches itself off after the share"
            },
            checked = keysEverywhere,
            onChecked = { v ->
                keysEverywhere = v
                prefs.audioKeysViaControl = v
                if (v && !ControlService.enabledInSettings(ctx)) ctx.startActivity(controlSettingsIntent(ctx))
            },
        )
        if (keysEverywhere && !controlOn) {
            RelayRow(
                title = "Open $APP_NAME control settings",
                supporting = "Android's Accessibility page, at $APP_NAME control",
                onClick = { ctx.startActivity(controlSettingsIntent(ctx)) },
            )
        }
        RelayRow(
            title = "Silence earphones too",
            supporting = if (silenceEarphones) {
                "On. Earphones, wired or wireless, stay silent as well"
            } else {
                "Off. Connected earphones keep playing, and the audio also goes to the PC. The speaker stays silent"
            },
            checked = silenceEarphones,
            onChecked = { v ->
                silenceEarphones = v
                prefs.audioSilenceEarphones = v
                val app2 = ctx.applicationContext
                dev.phonebridge.app.audio.VolumeJobs.shared.submit { PhoneSpeaker.settingChanged(app2) }
            },
        )
    }
}

/**
 * "Screen to PC": who sees this screen right now (with Stop), and whether
 * a PC's request needs a yes first (Android's own prompt always shows).
 */
@Composable
private fun ScreenToPc() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    // Re-read when a PC's own answer changes (its permissions dialog, a question's "Always allow"): minor 9.
    val answers = Bridge.answersChanged.intValue
    var always by remember(answers) { mutableStateOf(prefs.allowScreen) }
    val someScreen = remember(answers, always) { prefs.allPcs(dev.phonebridge.app.devices.ConsentKind.Screen) == dev.phonebridge.app.devices.AllPcsState.Some }
    val viewer = ScreenShare.sharingWith.value
    if (viewer != null) LiveBanner("$viewer can see this screen") { ScreenShare.stop(userStopped = true) }
    var instant by remember { mutableStateOf(prefs.instantScreen) }
    RelayRow(
        title = "Instant screen",
        supporting = when {
            !instant -> "Off. Android asks each time your PC shows this screen"
            ScreenShare.ready.value -> "Ready. Android shows its cast icon while ready"
            else -> "On. After the next share, later ones skip Android's prompt"
        },
        checked = instant,
        onChecked = { v ->
            instant = v
            prefs.instantScreen = v
            if (!v) ScreenShare.disarm()
        },
    )
    RowDivider()
    RelayRow(
        title = "Show my screen on my PC without asking",
        supporting = when {
            !always && someScreen -> dev.phonebridge.app.devices.SOME_PCS_ALLOWED
            !always -> "Off. This phone asks you first"
            instant -> "On. With Instant screen on, your PC's shares start with no prompt at all"
            else -> "On. Android still asks before each share"
        },
        checked = always,
        onChecked = { v ->
            // On makes every paired PC Always for screen: the unlock first (gateFor); a cancel changes nothing.
            // Read back: the switch shows what every paired PC now has, not only what was tapped. Without Instant
            // screen Android's own prompt still shows on every share, so asking for "no prompt" turns it on too.
            val apply = { prefs.allowScreen = v; always = prefs.allowScreen; if (v && !instant) { instant = true; prefs.instantScreen = true } }
            ctx.flipSwitch(SwitchKey.ShowScreenWithoutAsking, v) { apply() }
        },
    )
}

/** "Camera for my PC": who uses it now (with Stop), and the opt-in to skip the question. */
@Composable
private fun CameraForPc(say: (String, String?, () -> Unit) -> Unit) {
    val resumed = LocalResumeCount.current
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    var allowed by remember(resumed) { mutableStateOf(prefs.allowedCameraPcs) }
    val user = CameraShare.usedBy.value
    if (user != null) LiveBanner("$user is using the camera") { CameraShare.stop(userStopped = true) }
    RelayRow(
        title = "PCs always allowed to use the camera",
        supporting = if (allowed.isNotEmpty()) "${pcCount(allowed.size)} skip${if (allowed.size == 1) "s" else ""} the question. Android's camera indicator still shows"
        else "None. This phone asks you first (choose Always allow in the question)",
        // Turning off forgets every PC; a PC is added from the question.
        checked = allowed.isNotEmpty(),
        onChecked = { _ ->
            val before = allowed
            allowed = emptySet()
            prefs.allowedCameraPcs = emptySet()
            // Switching off forgets every PC at once: offer the way back.
            say("Camera question is back on for ${pcCount(before.size)}", "Undo") {
                allowed = before
                prefs.allowedCameraPcs = before
            }
        },
        switchEnabled = allowed.isNotEmpty(),
    )
}

/**
 * "Notifications on PC": phone notifications appear in the PC's
 * notification centre. Needs Notification access, granted in Settings.
 */
fun openNotifyAccess(ctx: Context) {
    val i = if (Build.VERSION.SDK_INT >= 30) {
        Intent(Settings.ACTION_NOTIFICATION_LISTENER_DETAIL_SETTINGS).putExtra(
            Settings.EXTRA_NOTIFICATION_LISTENER_COMPONENT_NAME,
            android.content.ComponentName(ctx, NotifyListener::class.java).flattenToString(),
        )
    } else {
        Intent("android.settings.ACTION_NOTIFICATION_LISTENER_SETTINGS")
    }
    runCatching { ctx.startActivity(i) }
        .onFailure { openSettings(ctx, Intent("android.settings.ACTION_NOTIFICATION_LISTENER_SETTINGS")) }
}

@Composable
private fun NotificationsOnPc() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    var on by remember { mutableStateOf(prefs.notifyToPcAll) }
    val access = remember(resumed) { hasNotifyAccess(ctx) }
    val opener = rememberAccessOpener()
    val openAccess = { opener(SpecialAccess.Notifications) }
    RelayRow(
        title = "Notifications on PC",
        supporting = when {
            !on -> "Off"
            !access && needsRestrictedSettingsHelp(Build.VERSION.SDK_INT, packageSource(ctx), false) ->
                "Not allowed yet. Tap Grant and turn on $APP_NAME. If Android says “Restricted setting”: App info › ⋮ › Allow restricted settings first"
            !access -> "Not allowed yet. Tap Grant, then turn on $APP_NAME"
            !NotifyListener.connected.value -> "Allowed, but Android hasn't connected it yet. Turn it off and on if this stays"
            // Android 15+ hides one-time codes from notification listeners (A2).
            Build.VERSION.SDK_INT >= 35 -> "Showing on your PC. Android hides one-time codes from apps like this one"
            else -> "Showing on your PC"
        },
        checked = on,
        onChecked = { v ->
            on = v
            prefs.notifyToPc = v
            Bridge.node?.setNotifyEnabled(v)
            if (v) NotifyListener.instance?.seedAll()
        },
        onClick = if (on && !access) openAccess else null,
        trailing = if (on && !access) ({ TextButton(onClick = openAccess, modifier = Modifier.heightIn(min = 48.dp)) { Text("Grant") } }) else null,
    )
}

/** Whether Relay's own information notes remove themselves, and after how long. */
@Composable
private fun NoteTimeout() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    var on by remember { mutableStateOf(prefs.noteTimeoutOn) }
    var unit by remember { mutableStateOf(prefs.noteTimeoutUnit) }
    var amount by remember { mutableStateOf(prefs.noteTimeoutAmount) }
    var typed by remember { mutableStateOf(amount.toString()) }
    RelayRow(
        title = "Remove information notifications automatically",
        supporting = infoTimeoutMs(on, amount, unit)
            ?.let { "Files, clipboard, links and other notes go after ${noteTimeText(it)}. Questions and anything that needs you stay." }
            ?: "Off: $APP_NAME's file, link and clipboard notes stay until you swipe them away",
        checked = on,
        onChecked = { on = it; prefs.noteTimeoutOn = it },
    )
    if (!on) return
    RowDivider()
    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        androidx.compose.material3.OutlinedTextField(
            value = typed,
            onValueChange = { v ->
                typed = v.filter(Char::isDigit).take(4)
                amount = noteAmount(typed, amount)
                prefs.noteTimeoutAmount = amount
            },
            label = { Text("Remove after (10 seconds to 60 minutes)") },
            singleLine = true,
            keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = androidx.compose.ui.text.input.KeyboardType.Number),
            modifier = Modifier.fillMaxWidth(),
        )
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            NoteUnit.entries.forEachIndexed { i, u ->
                SegmentedButton(
                    selected = unit == u,
                    onClick = { unit = u; prefs.noteTimeoutUnit = u },
                    shape = SegmentedButtonDefaults.itemShape(i, NoteUnit.entries.size),
                ) { Text(u.name) }
            }
        }
    }
}

private val GroupIcon: Map<Group, ImageVector> = mapOf(
    Group.Connection to Icons.Filled.Link,
    Group.Camera to Icons.Filled.PhotoCamera,
    Group.Screen to Icons.Filled.ScreenShare,
    Group.Audio to Icons.AutoMirrored.Filled.VolumeUp,
    Group.Notifications to Icons.Filled.Notifications,
    Group.Files to Icons.Filled.Folder,
    Group.Settings to Icons.Filled.Tune,
)

@Composable
private fun groupTint(g: Group): Color = tintColor(
    when (g) {
        Group.Connection, Group.Files -> RelayTint.Primary
        Group.Camera -> RelayTint.Attention
        Group.Screen -> RelayTint.Success
        Group.Audio -> RelayTint.Attention
        Group.Notifications -> RelayTint.Warning
        Group.Settings -> RelayTint.Muted
    },
)

/**
 * The Settings tab: the group list with search, and one page per group. Back closes a page or
 * clears the search first; at the top level it is the nav host's (to Home). [onDone] leaves the
 * tab after removing a PC.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsTab(onDone: () -> Unit) {
    // What turns lite on besides its switch (battery saver, slow frames ...): the switch shows the state in effect (C10.2).
    val liteSignals = rememberLiteSignals(forced = ThemeChoice.liteForced.value, slowFrames = dev.phonebridge.app.ui.LocalSlowFrames.current)
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    var nav by rememberSaveable(stateSaver = androidx.compose.runtime.saveable.listSaver<SettingsNav, String>(save = { it.toSaved() }, restore = { settingsNavFromSaved(it) })) { mutableStateOf(SettingsNav()) }
    val goBack = { nav.back()?.let { nav = it } }
    BackHandler(enabled = nav.back() != null) { goBack() }
    val snack = remember { androidx.compose.material3.SnackbarHostState() }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    val say: (String, String?, () -> Unit) -> Unit = { text, action, onAction ->
        scope.launch {
            snack.currentSnackbarData?.dismiss()
            if (snack.showSnackbar(text, action, duration = androidx.compose.material3.SnackbarDuration.Long) == androidx.compose.material3.SnackbarResult.ActionPerformed) onAction()
        }
    }
    var clipOn by remember(resumed) { mutableStateOf(prefs.clipboardSyncAll) }
    var confirmDisconnect by rememberSaveable { mutableStateOf(false) }
    var sens by remember(resumed) { mutableStateOf(prefs.sendSensitive) }
    var images by remember(resumed) { mutableStateOf(prefs.clipboardImages) }
    var touchPush by remember(resumed) { mutableStateOf(prefs.clipboardTouchPush) }
    var shots by remember(resumed) { mutableStateOf(prefs.shareScreenshots && ClipImages.hasImageAccess(ctx)) }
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
    var auto by remember(resumed) { mutableStateOf(prefs.autoAcceptAll) }
    var tree by remember { mutableStateOf(prefs.saveTree) }
    var sendNow by remember(resumed) { mutableStateOf(prefs.sendWithoutConfirm) }
    val peers = remember(resumed, Bridge.linked.value, Bridge.links.value.keys, Bridge.nodeReady.value) { Bridge.node?.peers().orEmpty() }
    // Which PC a dialog is open for, by id so it survives rotation (AND-11); the PC itself is looked up in the list.
    var removingId by rememberSaveable { mutableStateOf<String?>(null) }
    var renamingId by rememberSaveable { mutableStateOf<String?>(null) }
    var pcPrefsTick by remember { mutableStateOf(0) }
    var permsForId by rememberSaveable { mutableStateOf<String?>(null) }
    fun pcById(id: String?) = id?.let { i -> peers.firstOrNull { it.id == i } }
    // A dialog opened for a PC closes when that PC is gone (C1.5); while Relay is still starting the list is not read yet.
    androidx.compose.runtime.LaunchedEffect(peers, Bridge.nodeReady.value) {
        if (Bridge.nodeReady.value) {
            if (pcById(removingId) == null) removingId = null
            if (pcById(renamingId) == null) renamingId = null
            if (pcById(permsForId) == null) permsForId = null
        }
    }
    // The name a dialog shows: the nickname or name, with the start of the fingerprint when two PCs share one.
    fun pcLabel(p: uniffi.pb_ffi.PbPeer): String =
        dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })[p.id] ?: p.name
    pcById(permsForId)?.let { p ->
        val kinds = dev.phonebridge.app.devices.ConsentKind.entries
        val shown = pcLabel(p)
        RelayDialog(
            title = "$shown permissions",
            onDismissRequest = { permsForId = null; pcPrefsTick++ },
            confirmText = "Done",
            onConfirm = { permsForId = null; pcPrefsTick++ },
        ) {
            var tick by remember { mutableStateOf(0) }
            val gateActivity = ctx as? androidx.fragment.app.FragmentActivity
            fun guarded(g: Guarded, why: String, change: () -> Unit) {
                if (gateActivity != null) gateActivity.gated(g, why) { change(); tick++ } else { change(); tick++ }
            }
            Column {
                Text(
                    "Ask asks you each time. Always allows without asking. Never refuses without asking.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                for (k in kinds) {
                    val cur = remember(tick) { prefs.pcAllow(p.id, k) }
                    val label = when (k) {
                        dev.phonebridge.app.devices.ConsentKind.Control -> "Control this phone"
                        dev.phonebridge.app.devices.ConsentKind.Screen -> "See the screen"
                        dev.phonebridge.app.devices.ConsentKind.Camera -> "Use the camera"
                        dev.phonebridge.app.devices.ConsentKind.Audio -> "Hear the audio"
                    }
                    // The three answers side by side, the one in effect chosen; a tap sets that answer (it used to cycle).
                    Column(Modifier.padding(vertical = 8.dp)) {
                        Text(label, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
                        val choices = permissionChoices(cur)
                        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(top = 8.dp)) {
                            choices.forEachIndexed { i, c ->
                                SegmentedButton(
                                    selected = c.selected,
                                    onClick = {
                                        val next = permissionAfterTap(cur, c.allow)
                                        // A screen share already running learns a new Control answer at once (Never = view only).
                                        // setPcAllow also puts "Let my PC control this phone" (Bridge.allowControl) right (G8).
                                        fun apply() {
                                            if (next == null) return
                                            prefs.setPcAllow(p.id, k, next)
                                            if (k == dev.phonebridge.app.devices.ConsentKind.Control) dev.phonebridge.app.ScreenShare.controlChanged()
                                        }
                                        when (next) {
                                            null -> {} // already chosen: nothing changes, no unlock asked
                                            // Always is guarded: the choice moves only once the unlock succeeds (read back by tick).
                                            dev.phonebridge.app.devices.Allow.Always -> guarded(Guarded.AlwaysAllow, "Always allow: $label") { apply() }
                                            else -> { apply(); tick++ }
                                        }
                                    },
                                    shape = SegmentedButtonDefaults.itemShape(i, choices.size),
                                    modifier = Modifier.heightIn(min = 48.dp).semantics { contentDescription = "$label: ${c.label}" },
                                ) { Text(c.label, maxLines = 1) }
                            }
                        }
                    }
                }
                for ((key, name) in listOf("clipboard_sync" to "Share the clipboard", "notifications" to "Show phone notifications", "auto_accept" to "Accept files automatically")) {
                    val on = remember(tick) { prefs.pcFlag(p.id, key) }
                    RelayRow(
                        title = name,
                        supporting = if (key == "clipboard_sync" && !on) "Off for this PC. Enable here and in Relay on the PC to share copies" else null,
                        trailing = {
                            dev.phonebridge.app.ui.components.RelaySwitch(checked = on, onCheckedChange = { v ->
                                val apply = { prefs.setPcFlag(p.id, key, v); Bridge.applyPeerSwitches(ctx); if (key == "clipboard_sync") dev.phonebridge.app.requestClipboardOverlay(ctx, v); tick++ }
                                // One PC's own switch asks for the same unlock as the all-PCs one (gateFor); Notifications is not gated.
                                val gate = when (key) { "clipboard_sync" -> SwitchKey.ShareClipboard; "auto_accept" -> SwitchKey.AcceptAutomatically; else -> null }
                                if (gate != null) ctx.flipSwitch(gate, v) { apply() } else apply()
                            })
                        },
                    )
                }
            }
        }
    }
    pcById(renamingId)?.let { p ->
        // What is typed survives rotation (AND-11).
        var text by rememberSaveable(p.id) { mutableStateOf(prefs.pcNickname(p.id).orEmpty()) }
        RelayDialog(
            title = "Rename ${pcLabel(p)}",
            onDismissRequest = { renamingId = null },
            confirmText = "Save",
            onConfirm = {
                prefs.setPcNickname(p.id, text)
                renamingId = null
                pcPrefsTick++
                Bridge.linked.value = Bridge.defaultLabel(ctx)
                dev.phonebridge.app.publishShareTargets(ctx)
                dev.phonebridge.app.PbService.refresh(ctx)
            },
            dismissText = "Cancel",
        ) {
            androidx.compose.material3.OutlinedTextField(
                value = text,
                onValueChange = { text = it.take(dev.phonebridge.app.devices.MAX_NICKNAME) },
                singleLine = true,
                label = { Text("Name on this phone") },
                supportingText = { Text("Only you see it. Leave it empty to use ${p.name}.") },
            )
        }
    }
    pcById(removingId)?.let { p ->
        RelayDialog(
            title = "Remove ${pcLabel(p)}?",
            onDismissRequest = { removingId = null },
            confirmText = "Remove",
            destructive = true,
            onConfirm = {
                removingId = null
                val removeIt = {
                    // A failed save keeps the PC paired; the list below is re-read either way.
                    runCatching { Bridge.node?.tryUnpair(p.id) }.exceptionOrNull()?.let {
                        notifyInfo(ctx, "Couldn't remove ${pcLabel(p)}", "It is still paired. Try again.")
                    }
                    dev.phonebridge.app.afterPcRemoved(ctx, p.id, "settings")
                    onDone()
                }
                // Unpairing is guarded: an unlock first (a failed or cancelled one leaves the PC paired).
                val gateActivity = (ctx as? androidx.fragment.app.FragmentActivity)
                if (gateActivity != null) gateActivity.gated(Guarded.Unpair, "Remove ${pcLabel(p)}") { removeIt() } else removeIt()
            },
            dismissText = "Cancel",
        ) {
            Text("It will no longer be able to connect. You can pair again later by scanning its QR code.", style = MaterialTheme.typography.bodyMedium)
        }
    }
    if (confirmDisconnect) {
        ConfirmRow(rowAction(RowId.DisconnectEverything), onDone = { confirmDisconnect = false }) {
            dev.phonebridge.app.disconnectEverything(ctx)
        }
    }
    val pickFolder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) {
            // Some document providers refuse to keep the grant; that must not crash, and the folder would be forgotten after a restart.
            val kept = runCatching { ctx.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) }.isSuccess
            if (!kept) {
                android.widget.Toast.makeText(ctx, "That folder cannot be kept. Choose another one", android.widget.Toast.LENGTH_LONG).show()
                return@rememberLauncherForActivityResult
            }
            prefs.saveTree?.let { old -> runCatching { ctx.contentResolver.releasePersistableUriPermission(old, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) } }
            prefs.saveTree = uri
            tree = uri
        }
    }
    val controlServiceOn = rememberControlServiceOn()
    // Live status lines; re-read on resume and whenever a page is left, so they follow what was changed there.
    val status = remember(resumed, nav.page, peers, tree, Bridge.allowControl.value, controlServiceOn) {
        StatusInput(
            audioSkipAsk = prefs.audioSkipConfirmPhoneToPc,
            pairedNames = peers.map { it.name },
            cameraAllowedCount = prefs.allowedCameraPcs.size,
            controlAllowed = Bridge.allowControl.value,
            controlServiceOn = controlServiceOn,
            notifyOn = prefs.notifyToPc,
            notifyAccess = hasNotifyAccess(ctx),
            saveLabel = treeLabel(tree),
            themeName = listOf("System", "Light", "Dark").getOrElse(ThemeChoice.mode.intValue) { "System" },
            keepLogs = prefs.keepLogs,
            logSize = dev.phonebridge.app.sizeText(AppLog.sizeBytes()),
        )
    }
    val fadeMs = if (animationsEnabled(ctx)) 160 else 0
    Scaffold(
        containerColor = dev.phonebridge.app.ui.components.pageColor(MaterialTheme.colorScheme.surface),
        snackbarHost = { RelaySnackbarHost(snack) },
        topBar = {
            RelayTopBar(
                title = nav.page?.let(::groupTitle) ?: "Settings",
                // A top-level tab: the arrow shows only on a group's page.
                navigationIcon = {
                    if (nav.page != null) IconButton(onClick = { goBack() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
            )
        },
    ) { pad ->
        Crossfade(targetState = nav.page, animationSpec = tween(fadeMs), label = "settings page", modifier = Modifier.padding(pad)) { page ->
            LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 24.dp)) {
                if (page == null) {
                    item { PillSearch(nav.query, { nav = nav.copy(query = it) }) }
                    if (nav.query.isNotBlank()) {
                        val hits = searchSettings(nav.query)
                        if (hits.isEmpty()) {
                            item { Text("No settings match", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp)) }
                        } else {
                            item {
                                RelayCard {
                                    hits.forEachIndexed { i, h ->
                                        if (i > 0) RowDivider(inset = true)
                                        CategoryRow(GroupIcon.getValue(h.group), groupTint(h.group), h.title, "${groupTitle(h.group)}: ${h.subtitle}") { nav = nav.open(h.group) }
                                    }
                                }
                            }
                        }
                    } else {
                        for ((header, groups) in listOf(
                            "Your PC" to listOf(Group.Connection),
                            "Share with your PC" to listOf(Group.Camera, Group.Screen, Group.Audio, Group.Notifications, Group.Files),
                            "This phone" to listOf(Group.Settings),
                        )) {
                            item { SectionHeader(header) }
                            item {
                                RelayCard {
                                    groups.forEachIndexed { i, g ->
                                        if (i > 0) RowDivider(inset = true)
                                        CategoryRow(GroupIcon.getValue(g), groupTint(g), groupTitle(g), statusLine(g, status)) { nav = nav.open(g) }
                                    }
                                }
                            }
                        }
                    }
                } else when (page) {
                    Group.Connection -> {
                        item { SectionHeader("Paired PCs") }
                        item {
                            RelayCard {
                                // The row below says how to pair; this one only states the fact.
                                if (peers.isEmpty()) RelayRow("No PC paired")
                                val links = Bridge.links.value
                                val names = remember(peers, pcPrefsTick) {
                                    dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
                                }
                                val defaultId = remember(peers, pcPrefsTick) {
                                    prefs.defaultPc?.takeIf { d -> peers.any { it.id == d } } ?: peers.firstOrNull()?.id
                                }
                                peers.forEachIndexed { i, p ->
                                    if (i > 0) RowDivider()
                                    androidx.compose.runtime.key(p.id) {
                                        val status = dev.phonebridge.app.devices.pcStatus(link = links[p.id]?.state, paired = true, pc = names[p.id] ?: p.name)
                                        val shownName = names[p.id] ?: p.name
                                        // The menu lives in the row, so it closes when the PC goes (C1.5).
                                        var menu by remember { mutableStateOf(false) }
                                        RelayRow(
                                            onClick = { permsForId = p.id },
                                            // The name gets the room: one line, cut with an ellipsis; the actions sit in the row's menu.
                                            title = shownName,
                                            titleMaxLines = 1,
                                            supporting = (if (p.id == defaultId) "Default \u00B7 " else "") + status +
                                                " \u00B7 Fingerprint ${p.fingerprint.take(9)}",
                                            trailing = {
                                                androidx.compose.foundation.layout.Box {
                                                    IconButton(onClick = { menu = true }) {
                                                        Icon(Icons.Filled.MoreVert, "Actions for $shownName")
                                                    }
                                                    RelayMenu(expanded = menu, onDismiss = { menu = false }) {
                                                        if (peers.size > 1 && p.id != defaultId) {
                                                            DropdownMenuItem(
                                                                text = { Text("Make default") },
                                                                onClick = {
                                                                    menu = false
                                                                    prefs.defaultPc = p.id
                                                                    pcPrefsTick++
                                                                    // Every surface names the default PC with its own state.
                                                                    Bridge.linked.value = Bridge.defaultLabel(ctx)
                                                                    dev.phonebridge.app.PbService.refresh(ctx)
                                                                },
                                                            )
                                                        }
                                                        DropdownMenuItem(text = { Text("Rename") }, onClick = { menu = false; renamingId = p.id })
                                                        DropdownMenuItem(
                                                            text = { Text("Remove", color = MaterialTheme.colorScheme.error) },
                                                            onClick = { menu = false; removingId = p.id },
                                                        )
                                                    }
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                        }
                        item {
                            RelayCard {
                                RelayRow(
                                    title = "Pair a new PC",
                                    supporting = "Scan the QR code shown on your PC",
                                    titleColor = MaterialTheme.colorScheme.primary,
                                    trailing = { Icon(Icons.Filled.Add, null, tint = MaterialTheme.colorScheme.primary) },
                                    onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) },
                                )
                            }
                        }
                        item { SectionHeader("Notification") }
                        item {
                            RelayCard {
                                RelayRow(
                                    title = "Status notification",
                                    supporting = "Android keeps it while $APP_NAME runs. Hide it in Android's settings for this category",
                                    onClick = {
                                        runCatching {
                                            ctx.startActivity(
                                                Intent(android.provider.Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                                                    .putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, ctx.packageName)
                                                    .putExtra(android.provider.Settings.EXTRA_CHANNEL_ID, "status"),
                                            )
                                        }
                                    },
                                )
                            }
                        }
                    }
                    Group.Camera -> item { RelayCard { CameraForPc(say) } }
                    Group.Screen -> {
                        item { SectionHeader("Control from your PC") }
                        item { RelayCard { ControlFromPc() } }
                        item { SectionHeader("Showing this screen") }
                        item { RelayCard { ScreenToPc() } }
                    }
                    Group.Audio -> {
                        item { SectionHeader("Audio") }
                        item { RelayCard { AudioToPc() } }
                    }
                    Group.Notifications -> { item { RelayCard { NotificationsOnPc() } }; item { RelayCard { NotifyBlockRow() } }; item { RelayCard { NoteTimeout() } } } // F7 (features agent): per-app block row, ui/settings/NotifyBlockRow.kt
                    Group.Files -> {
                        item { SectionHeader("Receiving") }
                        item {
                            RelayCard {
                                RelayRow(
                                    title = "Accept from my devices automatically",
                                    supporting = "Only paired devices can send",
                                    checked = auto,
                                    onChecked = { on ->
                                        val apply = { auto = on; prefs.autoAccept = on; Bridge.node?.setAutoAccept(on) }
                                        // Turning it on lets devices send without asking, so it is guarded (gateFor); off only removes access.
                                        ctx.flipSwitch(SwitchKey.AcceptAutomatically, on) { apply() }
                                    },
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Send without confirming",
                                    supporting = "Files and text you share to a PC go straight there. Turning this on asks for your unlock.",
                                    checked = sendNow,
                                    onChecked = { on ->
                                        // On skips the "Send to PC?" question, so it is guarded (gateFor); off only removes access.
                                        ctx.flipSwitch(SwitchKey.SendWithoutConfirm, on) { sendNow = on; prefs.sendWithoutConfirm = on }
                                    },
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Save files to",
                                    supporting = treeLabel(tree),
                                    trailing = if (tree != null) ({
                                        TextButton(
                                            onClick = {
                                                tree?.let { runCatching { ctx.contentResolver.releasePersistableUriPermission(it, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) } }
                                                prefs.saveTree = null
                                                tree = null
                                            },
                                            modifier = Modifier.heightIn(min = 48.dp),
                                        ) { Text("Reset") }
                                    }) else null,
                                    onClick = { pickFolder.launch(null) },
                                )
                            }
                        }
                    }
                    Group.Settings -> {
                        item { SectionHeader("Appearance") }
                        item {
                            RelayCard {
                                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(16.dp)) {
                                    listOf("System", "Light", "Dark").forEachIndexed { i, label ->
                                        SegmentedButton(
                                            selected = ThemeChoice.mode.intValue == i,
                                            onClick = { ThemeChoice.mode.intValue = i; prefs.theme = i },
                                            shape = SegmentedButtonDefaults.itemShape(i, 3),
                                            modifier = Modifier.heightIn(min = 48.dp),
                                        ) { Text(label) }
                                    }
                                }
                            }
                        }
                        item {
                            RelayCard {
                                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(16.dp)) {
                                    listOf("Wallpaper colours", "Relay colours").forEachIndexed { i, label ->
                                        SegmentedButton(
                                            selected = ThemeChoice.look.intValue == i,
                                            onClick = { ThemeChoice.look.intValue = i; prefs.themeLook = i; dev.phonebridge.app.widget.RelayWidget.update(ctx) },
                                            shape = SegmentedButtonDefaults.itemShape(i, 2),
                                            modifier = Modifier.heightIn(min = 48.dp),
                                        ) { Text(label) }
                                    }
                                }
                                // No "Reduce transparency" row: no surface on the phone draws glass (C7.5, C10.1); its stored value is kept.
                                val lite = liteSwitch(ThemeChoice.liteForced.value, liteSignals)
                                RelayRow(
                                    title = "Lite mode",
                                    supporting = lite.supporting,
                                    checked = lite.checked,
                                    // While something else forces it the switch is disabled and the manual choice is left as it was.
                                    onChecked = { if (lite.enabled) { ThemeChoice.liteForced.value = it; prefs.liteForced = it } },
                                    switchEnabled = lite.enabled,
                                )
                            }
                        }
                        item { SectionHeader("Security") }
                        item {
                            RelayCard {
                                // An unlock needs a screen lock; without one the switch says so and stays off.
                                val secure = remember { ctx.getSystemService(android.app.KeyguardManager::class.java)?.isDeviceSecure == true }
                                var gateOn by remember { mutableStateOf(prefs.unlockGate && secure) }
                                RelayRow(
                                    title = "Ask for unlock before sensitive actions",
                                    supporting = if (secure) "Allowing, always-allow and pairing ask for your fingerprint or screen lock"
                                    else "Set a screen lock first",
                                    checked = gateOn,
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
                                BankingAppsRow(onSwitchedOff = { touchPush = false })
                                RowDivider()
                                var follow by remember { mutableStateOf(prefs.followRemoval) }
                                RelayRow(
                                    title = "Remove on both devices",
                                    supporting = "When a PC removes this phone, remove the PC here too",
                                    checked = follow,
                                    onChecked = { on -> follow = on; prefs.followRemoval = on; Bridge.node?.setFollowRemoval(on) },
                                )
                                RowDivider()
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
                        item { SectionHeader("Clipboard") }
                        item {
                            RelayCard {
                                RelayRow(
                                    title = "Share clipboard",
                                    supporting = "Share what you copy with your paired PC",
                                    checked = clipOn,
                                    onChecked = { on ->
                                        val apply = { clipOn = on; prefs.clipboardSync = on; Bridge.node?.setClipboardSync(on); dev.phonebridge.app.requestClipboardOverlay(ctx, on); dev.phonebridge.app.syncTouchWatch(ctx) }
                                        // Turning it on sends what you copy to a PC without asking: guarded (gateFor); off only removes access.
                                        ctx.flipSwitch(SwitchKey.ShareClipboard, on) { apply() }
                                    },
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Allow clipboard requests from PC",
                                    supporting = if (android.provider.Settings.canDrawOverlays(ctx)) "Display over other apps is allowed. Your PC can ask while this phone is unlocked" else "Allow Display over other apps so a paired PC can ask for the clipboard. You approve it in Android Settings",
                                    onClick = { dev.phonebridge.app.requestClipboardOverlay(ctx, true) },
                                )
                                RowDivider()
                                val touchRowOn = dev.phonebridge.app.touchPushRowEnabled(prefs.clipboardSync, touchPush)
                                RelayRow(
                                    title = "Send copies right away",
                                    supporting = (if (!touchRowOn) "Turn on Share clipboard first. " else "") + "A copy reaches your PC in about a second. It can briefly interrupt text selection, and Android shows a notice while it is on",
                                    checked = touchPush,
                                    onChecked = { touchPush = it; prefs.clipboardTouchPush = it; dev.phonebridge.app.syncTouchWatch(ctx) },
                                    switchEnabled = touchRowOn,
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Passwords and codes",
                                    supporting = (if (!clipOn) "Turn on Share clipboard first. " else "") + "Off: text an app marks sensitive never leaves this phone. On: it is sent, kept out of clipboard history and hidden in notifications on the PC",
                                    checked = sens,
                                    onChecked = { v -> ctx.flipSwitch(SwitchKey.PasswordsAndCodes, v) { sens = v; prefs.sendSensitive = v } },
                                    switchEnabled = clipOn,
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Share copied images",
                                    supporting = "Pictures copied on your PC land on this phone's clipboard. Needs Share clipboard, and Share images on your PC",
                                    checked = images,
                                    onChecked = { images = it; prefs.clipboardImages = it; Bridge.node?.setClipboardImages(it) },
                                    switchEnabled = clipOn,
                                )
                                RowDivider()
                                RelayRow(
                                    title = "Send new screenshots to PC",
                                    supporting = "Each screenshot you take is copied to your PC's clipboard. Only screenshots are sent, never other photos. Needs Share images on your PC",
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
                        }
                        item {
                            Text(
                                "Android only lets a focused app read the clipboard. New text copied on this phone is shared when you open $APP_NAME. In its Quick Settings panel, tap Send clipboard now; opening the panel alone sends nothing. Use the Send clipboard tile for pictures. Copies from enabled PCs can arrive in the background.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = 32.dp, vertical = 4.dp),
                            )
                        }
                        item { SectionHeader("Background") }
                        item {
                            RelayCard {
                                RelayRow(
                                    title = APP_NAME,
                                    supporting = dev.phonebridge.app.relayRowLine(Bridge.running.value, dev.phonebridge.app.Prefs(ctx).identityLost),
                                    checked = Bridge.running.value,
                                    onChecked = { setBridgeEnabled(ctx, it) },
                                )
                                val maker = oemGuide(oemOf(android.os.Build.MANUFACTURER, android.os.Build.BRAND))
                                RelayRow(
                                    title = "Your phone's background settings",
                                    supporting = maker.steps.joinToString(" "),
                                    onClick = { openMakerSettings(ctx) },
                                )
                                RowDivider()
                                val unrestricted = remember(resumed) { mutableStateOf(isBatteryUnrestricted(ctx)) }
                                RelayRow(
                                    title = "Keep running in background",
                                    supporting = if (unrestricted.value) "Android lets $APP_NAME come back by itself if the phone runs low on memory"
                                    else "Recommended. Without it, Android may stop $APP_NAME when memory is low until you open it again",
                                    trailing = { Text(if (unrestricted.value) "On" else "Off", color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.labelLarge) },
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
                                RowDivider()
                                RelayRow(
                                    title = "Hide the status notification",
                                    supporting = "Android needs it while $APP_NAME runs in the background. You can turn it off for this app; $APP_NAME keeps working",
                                    onClick = {
                                        openSettings(
                                            ctx,
                                            Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                                                .putExtra(Settings.EXTRA_APP_PACKAGE, ctx.packageName)
                                                .putExtra(Settings.EXTRA_CHANNEL_ID, "status"),
                                        )
                                    },
                                )
                            }
                        }
                        item { SectionHeader("Logs") }
                        item { RelayCard { LogRows(say) } }
                        item { SectionHeader("Updates") }
                        item { RelayCard { UpdateRow() } }
                    }
                }
            }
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

/** Keep logs, Log size, Export logs and Clear all logs: the day-by-day log on this phone. */
@Composable
private fun LogRows(say: (String, String?, () -> Unit) -> Unit) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var keep by remember { mutableStateOf(prefs.keepLogs) }
    var size by remember { mutableStateOf(AppLog.sizeBytes()) }
    var days by remember { mutableStateOf(AppLog.dayCount()) }
    var confirming by rememberSaveable { mutableStateOf(false) }
    var note by rememberSaveable { mutableStateOf<String?>(null) }
    fun refresh() {
        note = null // a stale "No logs to export" must not hide the real size
        size = AppLog.sizeBytes()
        days = AppLog.dayCount()
    }
    if (confirming) {
        ConfirmRow(rowAction(RowId.ClearAllLogs, logSize = dev.phonebridge.app.sizeText(size)), onDone = { confirming = false }) {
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
        supporting = note ?: "${dev.phonebridge.app.sizeText(size)} in $days ${if (days == 1) "day" else "days"}",
        onClick = { refresh() },
    )
    RowDivider()
    RelayRow(
        title = "Export logs",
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
private fun BankingAppsRow(onSwitchedOff: () -> Unit) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val resumed = LocalResumeCount.current
    val control = rememberControlServiceOn()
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
            onSwitchedOff()
            tapped++
        },
    )
}
