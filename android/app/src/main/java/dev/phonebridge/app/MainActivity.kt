package dev.phonebridge.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color as AColor
import android.os.Build
import android.os.Bundle
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.draganddrop.dragAndDropTarget
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draganddrop.toAndroidDragEvent
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity
import dev.phonebridge.app.devices.isLargeScreen
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.RelayNavHost
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.TAB_EXTRA
import dev.phonebridge.app.ui.Tab
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.components.animationsEnabled
import dev.phonebridge.app.ui.isDark
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.pairing.CONFIRM_ON_PC
import dev.phonebridge.app.ui.pairing.PairPhase
import dev.phonebridge.app.ui.pairing.PairingFlow
import dev.phonebridge.app.ui.pairing.pairingProgressText
import dev.phonebridge.app.ui.settings.NewPcSheet
import dev.phonebridge.app.ui.startTab
import dev.phonebridge.app.widget.RelayWidget
import kotlinx.coroutines.launch

/**
 * Host for the UI over the [PbService]-owned node: the theme, the four-tab [RelayNavHost]
 * (screens live under ui/), and the pairing code check, which shows over any tab.
 *
 * In debug builds the intent extra `tab` (a [Tab] route) opens that tab, at launch or on a new intent.
 */
class MainActivity : FragmentActivity() {
    private val sas = Bridge.sas
    private lateinit var prefs: Prefs
    /** Bumped on every resume: rows showing system settings re-read them. */
    private val resumed = mutableIntStateOf(0)
    /** The tab a launch or a new intent asked for; [tabRequest] changes with each ask. */
    private val requestedTab = mutableStateOf(Tab.Home)
    private val tabRequest = mutableIntStateOf(0)
    /** Counts the taps on a transfer's notification; each opens the Transfers screen once. */
    private val transfersRequest = mutableIntStateOf(0)
    private val debuggable get() = applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0

    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (sas.value != null && isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AppLog.init(this)
        prefs = Prefs(this)
        OutgoingShare.restore(applicationContext)
        if (Bridge.node == null) Bridge.pcsChanged(this)
        // Kept across rotation and process death so a handled request is not replayed.
        tabRequest.intValue = savedInstanceState?.getInt(TAB_REQUEST) ?: 0
        if (savedInstanceState == null) requestedTab.value = startTab(intent, debuggable)
        transfersRequest.intValue = savedInstanceState?.getInt(SHOW_TRANSFERS) ?: if (intent.hasExtra(SHOW_TRANSFERS)) 1 else 0
        if (savedInstanceState == null) cancelFilesNote(this, intent)
        Timeline.init(this)
        ThemeChoice.loadFrom(prefs)
        Bridge.allowControl.value = prefs.allowControl
        // A process killed without onDestroy left the widget's last state behind: opening the app corrects it.
        RelayWidget.update(this)
        // Only on a fresh start: a recreation (dark mode, font size) must not ask again. Two questions in one call, since
        // Android may drop a second one, and a word about them first.
        if (savedInstanceState == null) {
            val ask = missingPermissions()
            if (ask.size > 1) explaining = true else ask(ask)
        } else {
            explaining = savedInstanceState.getBoolean(EXPLAINING)
        }
        honourUserStop(this)
        // A stop from the system's active-apps list can land mid-share, and with Relay now off no service
        // starts to put the volume back. A live share is left alone.
        if (!AudioShare.sessions.isActive(dev.phonebridge.app.audio.AudioDirection.PHONE_TO_PC)) {
            val app = applicationContext
            dev.phonebridge.app.audio.VolumeJobs.shared.submit { PhoneSpeaker.restore(app) }
        }
        setContent {
            // A text the eye opened stays out of the Recents picture; it is let back in once none is open.
            if (android.os.Build.VERSION.SDK_INT >= 33) {
                val eyeOpen = Texts.eyeOpen
                androidx.compose.runtime.LaunchedEffect(eyeOpen) { setRecentsScreenshotEnabled(!eyeOpen) }
            }
            RelayTheme {
                val dark = isDark()
                LaunchedEffect(dark) {
                    val bars = if (dark) SystemBarStyle.dark(AColor.TRANSPARENT) else SystemBarStyle.light(AColor.TRANSPARENT, AColor.TRANSPARENT)
                    enableEdgeToEdge(statusBarStyle = bars, navigationBarStyle = bars)
                }
                Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
                    CompositionLocalProvider(LocalResumeCount provides resumed.intValue) { App() }
                }
            }
        }
    }

    /** The word before Android's two questions is on screen. */
    private var explaining by mutableStateOf(false)

    private fun missingPermissions() = permissionsToAsk(
        Build.VERSION.SDK_INT,
        applicationInfo.targetSdkVersion,
        Build.VERSION.SDK_INT < 33 || checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED,
        checkSelfPermission(ACCESS_LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED,
    )

    private fun ask(permissions: List<String>) {
        if (permissions.isNotEmpty()) requestPermissions(permissions.toTypedArray(), 1)
    }

    override fun onStart() {
        super.onStart()
        // At every open, so "Open Relay to try again" is true. With the identity lost, Home shows the reset card; a
        // start would only fail and notify again.
        if (!Bridge.running.value && startsOnOpen(prefs.enabled, prefs.identityLost)) {
            startForegroundService(Intent(this, PbService::class.java))
            Bridge.noteStarting()
        }
        PbService.instance?.lookAtNetwork()
        Bridge.uiVisible.incrementAndGet()
        Bridge.refreshActivity()
        Timeline.expire()
    }

    override fun onStop() {
        // A turn of the phone is not leaving.
        if (!isChangingConfigurations) Texts.hide()
        Bridge.uiVisible.updateAndGet { (it - 1).coerceAtLeast(0) }
        Bridge.refreshActivity()
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        // A visible window may set the volume: finish a restore Android 17 refused in the background.
        if (Prefs(this).pendingVolumeRestore) {
            val app = applicationContext
            dev.phonebridge.app.audio.VolumeJobs.shared.submit { PhoneSpeaker.restore(app) }
            Prefs(this).pendingVolumeRestore = false
        }
        AppLog.permissionsChanged(this)
        resumed.intValue++
        // Picture access may have been granted or taken away in Android's settings.
        ScreenshotWatcher.sync(this)
        // So may Display over other apps, which "Send copies right away" needs.
        syncTouchWatch(this)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.hasExtra(SHOW_TRANSFERS)) transfersRequest.intValue++
        cancelFilesNote(this, intent)
        // Only an explicit `tab` moves the bar: other re-launches (notification, pairing) keep the tab.
        if (debuggable && intent.hasExtra(TAB_EXTRA)) {
            requestedTab.value = startTab(intent, debuggable)
            tabRequest.intValue++
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt(TAB_REQUEST, tabRequest.intValue)
        outState.putInt(SHOW_TRANSFERS, transfersRequest.intValue)
        outState.putBoolean(EXPLAINING, explaining)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Share clipboard, phone -> PC: readable only while we have focus.
        if (hasFocus) shareClipboardIfChanged(this, prefs)
    }

    @OptIn(ExperimentalFoundationApi::class)
    @Composable
    private fun App() {
        // On a large window (tablet, foldable, desktop mode) files can be dragged in from another window and are
        // sent to the default PC; a phone-sized window takes no drops.
        val large = isLargeScreen(androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp)
        val dropReceiver = androidx.compose.runtime.remember { dev.phonebridge.app.devices.DropReceiver(this@MainActivity) }
        androidx.compose.foundation.layout.Box(
            if (large) {
                androidx.compose.ui.Modifier.dragAndDropTarget(
                    shouldStartDragAndDrop = { it.toAndroidDragEvent().clipDescription?.hasMimeType("*/*") == true },
                    target = dropReceiver,
                )
            } else {
                androidx.compose.ui.Modifier
            },
        ) {
            RelayNavHost(requestedTab.value, tabRequest.intValue, transfersRequest.intValue)
        }
        sas.value?.let { code ->
            // The comparison is a consent prompt: no overlays, no remote taps while it shows.
            androidx.compose.runtime.DisposableEffect(Unit) {
                if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) window.setHideOverlayWindows(true)
                ConsentGuard.begin("sas", android.os.SystemClock.elapsedRealtime())
                onDispose {
                    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) window.setHideOverlayWindows(false)
                    ConsentGuard.end("sas")
                }
            }
            // The guard lapses after 120 s (a lost prompt must not block input for good); the
            // comparison can stay open longer, so it renews itself while shown.
            androidx.compose.runtime.LaunchedEffect(Unit) {
                while (true) {
                    kotlinx.coroutines.delay(60_000)
                    ConsentGuard.begin("sas", android.os.SystemClock.elapsedRealtime())
                }
            }
            RelayDialog(
                // The PC's name is not known until pairing completes, so the heading stays generic.
                title = "Pair with this PC?",
                onDismissRequest = {},
                confirmText = "Yes, it matches",
                // Pairing adds a trusted PC: it asks for the unlock (THREAT_MODEL). A failed or cancelled unlock leaves
                // the code on screen, still waiting for "Yes, it matches" or "No", as for every other gated answer. An
                // unlock answered after this pairing ended (or another began) confirms nothing.
                onConfirm = { gated(Guarded.ConfirmPairing, "Pair with this PC") { if (sas.value == code) PairingFlow.answer(this@MainActivity, true) } },
                dismissText = "No",
                onDismiss = { PairingFlow.answer(this@MainActivity, false) },
            ) {
                // The dialog is its own window: a tap through another app's overlay never confirms.
                IgnoreObscuredTouches()
                Text("Check that your PC shows this code.", style = MaterialTheme.typography.bodyMedium)
                Text(
                    groupCode(code),
                    fontSize = 40.sp,
                    fontWeight = FontWeight.Medium,
                    letterSpacing = 2.sp,
                    // The digits carry the contrast (onSurface on the tint, tested in ContrastTest); the tint is decoration.
                    color = MaterialTheme.colorScheme.onSurface,
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(Radius.card))
                        .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.10f))
                        .padding(vertical = Spacing.lg)
                        .semantics { contentDescription = "Pairing code ${code.toList().joinToString(" ")}" },
                )
                Text("If it shows another one, choose No: someone may be in between.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        when (val ph = PairingFlow.phase.value) {
            is PairPhase.Joining -> PairingProgress(ph.startedAt)
            PairPhase.Confirming -> PairingProgress(startedAt = null)
            is PairPhase.Failed -> RelayDialog(
                title = "Pairing did not work",
                onDismissRequest = { PairingFlow.dismiss() },
                confirmText = "Scan again",
                onConfirm = { PairingFlow.dismiss(); startActivity(Intent(this@MainActivity, ScanActivity::class.java)) },
                dismissText = "Close",
                onDismiss = { PairingFlow.dismiss() },
            ) { Text(ph.text, style = MaterialTheme.typography.bodyMedium) }
            PairPhase.Idle -> {}
        }
        if (explaining) {
            val go = {
                explaining = false
                ask(missingPermissions())
            }
            RelayDialog(title = "Two questions from Android", onDismissRequest = go, confirmText = "Continue", onConfirm = go) {
                Text(
                    "Notifications show what arrives and what needs your answer. Nearby devices lets $APP_NAME reach your PC on this network.",
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
        }
        PairingFlow.added.value?.let { id ->
            Bridge.pcs.value.name(id)?.let { NewPcSheet(id, it) { PairingFlow.added.value = null } }
        }
    }
}

/** What is happening, with a way out: from the scan until the code check, and ([startedAt] null) while the PC has to confirm. */
@Composable
private fun PairingProgress(startedAt: Long?) {
    var elapsed by remember { mutableLongStateOf(0L) }
    LaunchedEffect(startedAt) {
        while (startedAt != null) {
            elapsed = android.os.SystemClock.elapsedRealtime() - startedAt
            kotlinx.coroutines.delay(1000)
        }
    }
    val animate = animationsEnabled(androidx.compose.ui.platform.LocalContext.current)
    RelayDialog(
        title = if (startedAt != null) "Pairing with your PC…" else "Confirm on your PC",
        // Back stops the wait, as Cancel does; a stray tap beside the question does not.
        onDismissRequest = { PairingFlow.cancel() },
        dismissOnClickOutside = false,
        // Its only action is to stop waiting: a text button, not the filled main action (C2.3).
        confirmText = null,
        dismissText = "Cancel",
        onDismiss = { PairingFlow.cancel() },
    ) {
        if (animate) androidx.compose.material3.LinearProgressIndicator(Modifier.fillMaxWidth())
        Text(
            if (startedAt != null) pairingProgressText(elapsed) else CONFIRM_ON_PC,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.semantics { liveRegion = androidx.compose.ui.semantics.LiveRegionMode.Polite },
        )
    }
}

/** The permissions still to ask for at the start, all of them for one call. */
internal fun permissionsToAsk(sdkInt: Int, targetSdk: Int, notifications: Boolean, localNetwork: Boolean): List<String> = listOfNotNull(
    Manifest.permission.POST_NOTIFICATIONS.takeIf { sdkInt >= 33 && !notifications },
    ACCESS_LOCAL_NETWORK.takeIf { needsLocalNetworkRequest(sdkInt, targetSdk, localNetwork) },
)

private const val EXPLAINING = "explaining"
private const val TAB_REQUEST = "tab_request"