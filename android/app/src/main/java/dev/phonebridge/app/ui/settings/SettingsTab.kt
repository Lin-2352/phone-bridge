package dev.phonebridge.app.ui.settings

import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.ScreenShare
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.BatteryFull
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.ScreenShare
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Videocam
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.Group
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.ScreenShare
import dev.phonebridge.app.SettingsNav
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.StatusInput
import dev.phonebridge.app.groupTitle
import dev.phonebridge.app.hasNotifyAccess
import dev.phonebridge.app.isBatteryUnrestricted
import dev.phonebridge.app.searchSettings
import dev.phonebridge.app.statusLine
import dev.phonebridge.app.treeLabel
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.LocalModes
import dev.phonebridge.app.ui.components.underBarPadding
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.OnTabAgain
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.comesIn
import dev.phonebridge.app.ui.components.CategoryRow
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalSought
import dev.phonebridge.app.ui.components.PillSearch
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelaySnackbarHost
import dev.phonebridge.app.ui.components.RelayTint
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.components.pageRows
import dev.phonebridge.app.ui.components.tintColor
import dev.phonebridge.app.ui.leaves
import kotlinx.coroutines.launch

/** Says something at the foot of the page: the text, an action's word if there is one, and what it does. */
internal typealias Say = (String, String?, () -> Unit) -> Unit

private val GroupIcon: Map<Group, ImageVector> = mapOf(
    Group.Connection to Icons.Filled.Computer,
    Group.Clipboard to Icons.Filled.ContentPaste,
    Group.Files to Icons.Filled.Folder,
    Group.Notifications to Icons.Filled.Notifications,
    Group.Screen to Icons.AutoMirrored.Filled.ScreenShare,
    Group.Camera to Icons.Filled.Videocam,
    Group.Audio to Icons.AutoMirrored.Filled.VolumeUp,
    Group.Appearance to Icons.Filled.Palette,
    Group.Security to Icons.Filled.Lock,
    Group.Background to Icons.Filled.BatteryFull,
    Group.About to Icons.Filled.Info,
)

private val Sections = listOf(
    "Your PC" to listOf(Group.Connection),
    "Share with your PC" to listOf(Group.Clipboard, Group.Files, Group.Notifications, Group.Screen, Group.Camera, Group.Audio),
    "This phone" to listOf(Group.Appearance, Group.Security, Group.Background, Group.About),
)

/** A quiet line at the foot of a card. */
@Composable
internal fun Note(text: String) = Text(
    text,
    style = MaterialTheme.typography.bodySmall,
    color = MaterialTheme.colorScheme.onSurfaceVariant,
    modifier = Modifier.padding(horizontal = Spacing.lg).padding(top = Spacing.xs, bottom = Spacing.md),
)

@Composable
internal fun Chevron() = Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)

/**
 * The Settings tab: the list of pages with search, one page per group and one per paired PC. A page slides in and goes
 * back the same way. Back closes a page or clears the search first; at the top level it is the nav host's (to Home).
 */
@Composable
fun SettingsTab(openPc: String? = null, onOpened: () -> Unit = {}) {
    var nav by rememberSaveable(stateSaver = listSaver<SettingsNav, String>(save = { it.toSaved() }, restore = { settingsNavFromSaved(it) })) { mutableStateOf(SettingsNav()) }
    // Asked for from Home: that PC's page, once.
    LaunchedEffect(openPc) { if (openPc != null) { nav = SettingsNav(Group.Connection, pc = openPc); onOpened() } }
    val goBack: () -> Unit = { nav.back()?.let { nav = it } }
    BackHandler(enabled = nav.back() != null) { goBack() }
    val snack = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    val say: Say = { text, action, onAction ->
        scope.launch {
            snack.currentSnackbarData?.dismiss()
            if (snack.showSnackbar(text, action, duration = SnackbarDuration.Long) == SnackbarResult.ActionPerformed) onAction()
        }
    }
    val pcs = Bridge.pcs.value
    // A PC's page closes when that PC is gone (C1.5); while Relay is still starting the list is not read yet.
    LaunchedEffect(pcs, Bridge.nodeReady.value) {
        if (Bridge.nodeReady.value && nav.pc != null && pcs.peers.none { it.id == nav.pc }) nav = nav.copy(pc = null)
    }
    val top = rememberScrollState()
    OnTabAgain { if (nav.page == null) top.animateScrollTo(0) else nav = SettingsNav() }
    val modes = LocalModes.current
    Scaffold(
        containerColor = pageColor(MaterialTheme.colorScheme.surface),
        // The bar of each page keeps clear of the status bar itself.
        contentWindowInsets = ScaffoldDefaults.contentWindowInsets.only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom),
        snackbarHost = { RelaySnackbarHost(snack) },
    ) { pad ->
        AnimatedContent(
            // What is typed in the search is not another page.
            nav.copy(query = ""),
            Modifier.padding(pad),
            transitionSpec = { (if (targetState.depth > initialState.depth) 1 else -1).let { comesIn(it, modes) togetherWith leaves(-it, modes) } },
            label = "settings page",
        ) { at ->
            CompositionLocalProvider(LocalSought provides at.sought) {
                val pc = at.pc?.let { id -> pcs.peers.firstOrNull { it.id == id } }
                when {
                    pc != null -> Page(pcs.name(pc.id) ?: pc.name, Bridge.linkLine(pc.id), goBack) { PcPage(pc) { nav = nav.copy(pc = null) } }
                    at.page != null -> Page(groupTitle(at.page), null, goBack) { GroupPage(at.page, say) { nav = nav.copy(pc = it) } }
                    else -> Page("Settings", null, null, top) { Overview(nav, { nav = nav.copy(query = it) }) { g, title -> nav = nav.open(g, title) } }
                }
            }
        }
    }
}

/** A bar and rows under it. All rows are there at once, so a search can bring any of them into view. */
@Composable
private fun Page(title: String, state: String?, onBack: (() -> Unit)?, scroll: ScrollState = rememberScrollState(), rows: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxSize()) {
        RelayTopBar(title, state, navigationIcon = onBack?.let { back -> { IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } } })
        val lit = LocalLit.current
        Column(
            Modifier.fillMaxSize().pageRows { scroll.canScrollBackward }.verticalScroll(scroll)
                .padding(underBarPadding(top = if (lit) Spacing.sm else 0.dp) { if (lit) it.room else Spacing.xl }),
            content = rows,
        )
    }
}

@Composable
private fun GroupPage(g: Group, say: Say, onPc: (String) -> Unit) = when (g) {
    Group.Connection -> PcsPage(onPc)
    Group.Clipboard -> ClipboardPage(say)
    Group.Files -> FilesPage()
    Group.Notifications -> NotificationsPage()
    Group.Screen -> ScreenPage()
    Group.Camera -> CameraPage(onPc)
    Group.Audio -> AudioPage()
    Group.Appearance -> AppearancePage()
    Group.Security -> SecurityPage()
    Group.Background -> BackgroundPage()
    Group.About -> AboutPage(say)
}

/** The pages, each with its state in a line, or the settings that match what is typed. */
@Composable
private fun Overview(nav: SettingsNav, onQuery: (String) -> Unit, open: (Group, String?) -> Unit) {
    PillSearch(nav.query, onQuery)
    if (nav.query.isNotBlank()) {
        val ctx = LocalContext.current
        val hidden = remember(nav.query) { hiddenAddRows(ctx) }
        val hits = searchSettings(nav.query, dev.phonebridge.app.settingEntries.filterNot { it.title in hidden })
        if (hits.isEmpty()) return EmptyState("No setting matches", "Try another word.", icon = Icons.Filled.Search)
        RelayCard {
            hits.forEachIndexed { i, h ->
                if (i > 0) RowDivider(inset = true)
                CategoryRow(GroupIcon.getValue(h.group), tintColor(RelayTint.Primary), h.title, "${groupTitle(h.group)}: ${h.subtitle}") { open(h.group, h.title) }
            }
        }
        return
    }
    val ctx = LocalContext.current
    val pcs = Bridge.pcs.value
    // Live status lines: read again on resume, and whenever the list is shown again after a page.
    val status = remember(LocalResumeCount.current, pcs, Bridge.answersChanged.intValue, Bridge.allowControl.value, ControlService.running.value, Bridge.shownOn()) {
        val prefs = Prefs(ctx)
        StatusInput(
            pairedNames = pcs.peers.map { pcs.name(it.id) ?: it.name },
            clipboardAll = prefs.clipboardSyncAll,
            clipboardAny = prefs.clipboardSync,
            audioSkipAsk = prefs.audioSkipConfirmPhoneToPc,
            cameraAllowedCount = prefs.allowedCameraPcs.size,
            controlAllowed = Bridge.allowControl.value,
            controlServiceOn = ControlService.running.value,
            notifyOn = prefs.notifyToPc,
            notifyAccess = hasNotifyAccess(ctx),
            saveLabel = treeLabel(prefs.saveTree),
            themeName = listOf("System", "Light", "Dark").getOrElse(ThemeChoice.mode.intValue) { "System" },
            unlock = prefs.unlockGate && ctx.getSystemService(android.app.KeyguardManager::class.java)?.isDeviceSecure == true,
            running = Bridge.shownOn(),
            unrestricted = isBatteryUnrestricted(ctx),
            version = runCatching { ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName }.getOrNull().orEmpty(),
        )
    }
    for ((header, groups) in Sections) {
        SectionHeader(header)
        RelayCard {
            groups.forEachIndexed { i, g ->
                if (i > 0) RowDivider(inset = true)
                CategoryRow(GroupIcon.getValue(g), tintColor(RelayTint.Primary), groupTitle(g), statusLine(g, status)) { open(g, null) }
            }
        }
    }
}
