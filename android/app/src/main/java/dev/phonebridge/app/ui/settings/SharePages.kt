package dev.phonebridge.app.ui.settings

import dev.phonebridge.app.ui.components.RelaySegmentedButton
import dev.phonebridge.app.ui.components.RelayTextField
import dev.phonebridge.app.ui.components.RelayTextButton
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.ScreenShare
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.NoteUnit
import dev.phonebridge.app.NotifyListener
import dev.phonebridge.app.PhoneSpeaker
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.RESTRICTED_HELP
import dev.phonebridge.app.ScreenShare
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.advancedProtectionBlocksControl
import dev.phonebridge.app.advancedProtectionOn
import dev.phonebridge.app.controlSettingsIntent
import dev.phonebridge.app.hasNotifyAccess
import dev.phonebridge.app.infoTimeoutMs
import dev.phonebridge.app.needsRestrictedSettingsHelp
import dev.phonebridge.app.noteAmount
import dev.phonebridge.app.noteTimeText
import dev.phonebridge.app.openAppInfo
import dev.phonebridge.app.packageSource
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.Reveal
import dev.phonebridge.app.ui.components.Mark
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayRow
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.sought
import dev.phonebridge.app.ui.home.SessionKind
import dev.phonebridge.app.ui.home.liveSessions
import dev.phonebridge.app.ui.home.openSettings

/** What runs now of these kinds, each with its Stop, above a page's rows while it lasts. */
@Composable
private fun Running(vararg kinds: SessionKind) {
    val now = liveSessions().filter { it.kind in kinds }
    // What was last running stays in the card while it closes.
    val kept = remember { arrayOf(now) }
    if (now.isNotEmpty()) kept[0] = now
    Reveal(now.isNotEmpty()) {
        RelayCard {
            kept[0].forEachIndexed { i, s ->
                if (i > 0) RowDivider()
                RelayRow(
                    title = s.title,
                    supporting = s.body,
                    leading = { Mark(s.kind.icon) },
                    trailing = { RelayTextButton(onClick = s.onStop, modifier = Modifier.semantics { contentDescription = "Stop. ${s.title}" }) { Text("Stop") } },
                )
            }
        }
    }
}

@Composable
internal fun ScreenPage() {
    Running(SessionKind.Control, SessionKind.Screen)
    SectionHeader("Control from your PC")
    RelayCard { ControlFromPc() }
    SectionHeader("Showing this screen")
    RelayCard { ScreenToPc() }
}

@Composable
internal fun AudioPage() {
    Running(SessionKind.PhoneAudio, SessionKind.Microphone, SessionKind.PcAudio)
    RelayCard { AudioToPc() }
}

@Composable
internal fun NotificationsPage() {
    RelayCard {
        NotificationsOnPc()
        RowDivider()
        NotifyBlockRow()
    }
    SectionHeader("$APP_NAME's own notifications")
    RelayCard {
        NoteTimeout()
        RowDivider()
        HideStatusNote()
    }
}

/** The camera has no switch for all PCs: each one's own answer, which its page changes. */
@Composable
internal fun CameraPage(onPc: (String) -> Unit) {
    val pcs = Bridge.pcs.value
    val prefs = Prefs(LocalContext.current)
    Running(SessionKind.Camera)
    SectionHeader("Who may use the camera")
    RelayCard(Modifier.sought("Who may use the camera")) {
        if (pcs.peers.isEmpty()) RelayRow("No PC paired")
        pcs.peers.forEachIndexed { i, p ->
            if (i > 0) RowDivider()
            val answer = remember(p.id, Bridge.answersChanged.intValue) { prefs.pcAllow(p.id, dev.phonebridge.app.devices.ConsentKind.Camera) }
            RelayRow(
                title = pcs.name(p.id) ?: p.name,
                supporting = when (answer) {
                    dev.phonebridge.app.devices.Allow.Ask -> "This phone asks you each time"
                    dev.phonebridge.app.devices.Allow.Always -> "Always, without a question"
                    dev.phonebridge.app.devices.Allow.Never -> "Never"
                },
                onClick = { onPc(p.id) },
                titleMaxLines = 1,
                trailing = { Chevron() },
            )
        }
        Note("While a PC uses it, Android shows its camera dot at the top of the screen.")
    }
}

/**
 * "Let my PC control this phone": on = the PC takes over without asking;
 * off = each request asks on the phone, and turning it off during a
 * session ends control.
 */
@Composable
private fun ControlFromPc() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val serviceOn = ControlService.running.value
    val serviceStuck = remember(resumed, serviceOn) { !serviceOn && ControlService.enabledInSettings(ctx) }
    val restricted = remember(resumed, serviceOn) { needsRestrictedSettingsHelp(Build.VERSION.SDK_INT, packageSource(ctx), serviceOn) }
    val apBlocks = remember(resumed) { advancedProtectionBlocksControl(Build.VERSION.SDK_INT, advancedProtectionOn(ctx)) }
    val allow = Bridge.allowControl.value
    val answers = Bridge.answersChanged.intValue
    val someControl = remember(answers, allow) { Prefs(ctx).allPcs(dev.phonebridge.app.devices.ConsentKind.Control) == dev.phonebridge.app.devices.AllPcsState.Some }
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
    RowDivider()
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
 * "Audio": who hears this phone now, and whether a PC's request needs Relay's own yes first. PC audio playing here is asked on the PC, so it has no switch here;
 * the microphone is never offered by the PC and has no switch either.
 */
@Composable
internal fun AudioToPc() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    // Re-read when a PC's own answer changes (its page, a question's "Always allow").
    val answers = Bridge.answersChanged.intValue
    var skip by remember(answers) { mutableStateOf(prefs.audioSkipConfirmPhoneToPc) }
    val someAudio = remember(answers, skip) { prefs.allPcs(dev.phonebridge.app.devices.ConsentKind.Audio) == dev.phonebridge.app.devices.AllPcsState.Some }
    var silence by remember { mutableStateOf(prefs.audioSilencePhone) }
    var silenceEarphones by remember { mutableStateOf(prefs.audioSilenceEarphones) }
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
            ctx.flipSwitch(SwitchKey.ShareAudioWithoutAsking, v) { apply() }
        },
    )
    if (dev.phonebridge.app.audio.HELPER_OFFERED) HelperRow()
    // Read again on every return: the person comes back from Android's page.
    val back = LocalResumeCount.current
    val overDisplay = remember(back) { android.provider.Settings.canDrawOverlays(ctx) }
    val captureAllowed = remember(back) {
        runCatching {
            ctx.getSystemService(android.app.AppOpsManager::class.java).unsafeCheckOpNoThrow(
                "android:project_media",
                android.os.Process.myUid(),
                ctx.packageName,
            ) == android.app.AppOpsManager.MODE_ALLOWED
        }.getOrDefault(false)
    }
    // The helper needs neither of these, so this row is only for phones without it.
    if (!prefs.audioHelperPaired) {
        RowDivider()
        RelayRow(
            title = "Start from the PC with nothing to tap",
            trailing = { Chevron() },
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
    RowDivider()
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
    Reveal(silence) {
        var keysEverywhere by remember { mutableStateOf(prefs.audioKeysViaControl) }
        // Read again when the user comes back from Android's Accessibility page.
        val back = LocalResumeCount.current
        val controlOn = remember(back) { ControlService.enabledInSettings(ctx) }
        RowDivider()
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
        Reveal(keysEverywhere && !controlOn) {
            RowDivider()
            RelayRow(
                title = "Open $APP_NAME control settings",
                trailing = { Chevron() },
                supporting = "Android's Accessibility page, at $APP_NAME control",
                onClick = { ctx.startActivity(controlSettingsIntent(ctx)) },
            )
        }
        RowDivider()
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
 * "Screen to PC": whether a PC's request needs a yes first. Android's own prompt still shows unless Instant screen
 * is ready.
 */
@Composable
private fun ScreenToPc() {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    // Re-read when a PC's own answer changes (its page, a question's "Always allow").
    val answers = Bridge.answersChanged.intValue
    var always by remember(answers) { mutableStateOf(prefs.allowScreen) }
    val someScreen = remember(answers, always) { prefs.allPcs(dev.phonebridge.app.devices.ConsentKind.Screen) == dev.phonebridge.app.devices.AllPcsState.Some }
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

/**
 * "Notifications on PC": phone notifications appear in the PC's
 * notification centre. Needs Notification access, granted in Settings.
 */
@Composable
private fun NotificationsOnPc() {
    val ctx = LocalContext.current
    val resumed = LocalResumeCount.current
    val prefs = remember { Prefs(ctx) }
    // Before the first pairing there is nobody to show them to, whatever the stored choice says.
    val paired = Bridge.pcs.value.peers.isNotEmpty()
    var on by remember(resumed, paired) { mutableStateOf(paired && prefs.notifyToPcAll) }
    // Chosen for at least one PC, whether or not Android lets it happen yet.
    var wanted by remember(resumed, paired) { mutableStateOf(paired && prefs.notifyToPc) }
    val choose = { v: Boolean ->
        on = v
        wanted = v
        prefs.notifyToPc = v
        Bridge.node?.setNotifyEnabled(v)
    }
    val access = remember(resumed) { hasNotifyAccess(ctx) }
    val opener = rememberAccessOpener()
    val openAccess = { opener(SpecialAccess.Notifications) }
    RelayRow(
        title = "Notifications on PC",
        supporting = when {
            !paired -> PAIR_FIRST
            !on && !prefs.notifyToPc -> "Off"
            !access && needsRestrictedSettingsHelp(Build.VERSION.SDK_INT, packageSource(ctx), false) ->
                "Needs notification access. Tap to turn it on. If Android says “Restricted setting”: App info › ⋮ › Allow restricted settings first"
            !access -> "Needs notification access. Tap to turn it on"
            !NotifyListener.connected.value -> "Allowed, but Android hasn't connected it yet. Turn it off and on if this stays"
            !on -> "On for some PCs"
            // Android 15+ hides one-time codes from notification listeners (A2).
            Build.VERSION.SDK_INT >= 35 -> "Showing on your PC. Android hides one-time codes from apps like this one"
            else -> "Showing on your PC"
        },
        // On only while it happens: without access nothing is sent, so turning it on leads to Android's page.
        checked = on && access,
        switchEnabled = paired,
        onChecked = { v ->
            choose(v)
            if (v && !access) openAccess() else if (v) NotifyListener.instance?.seedAll()
        },
        trailing = if (wanted && !access) ({ RelayTextButton(onClick = { choose(false) }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Not now") } }) else null,
    )
}

/** Android insists on a notification for a service; hiding it is Android's own setting. */
@Composable
private fun HideStatusNote() {
    val ctx = LocalContext.current
RelayRow(
    title = "Hide the status notification",
    trailing = { Chevron() },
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

/** Whether Relay's own information notes remove themselves, and after how long. */
@Composable
internal fun NoteTimeout() {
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
    Reveal(on) {
        RowDivider()
        Column(Modifier.fillMaxWidth().padding(Spacing.lg), verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
            RelayTextField(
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
                    RelaySegmentedButton(
                        selected = unit == u,
                        onClick = { unit = u; prefs.noteTimeoutUnit = u },
                        shape = SegmentedButtonDefaults.itemShape(i, NoteUnit.entries.size),
                    ) { Text(u.name) }
                }
            }
        }
    }
}
