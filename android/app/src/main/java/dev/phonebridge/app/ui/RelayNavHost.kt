package dev.phonebridge.app.ui

import android.content.Intent
import androidx.compose.animation.fadeIn
import dev.phonebridge.app.ui.components.LocalModes
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.cardColor
import dev.phonebridge.app.ui.components.moodFor
import dev.phonebridge.app.ui.components.relayLight
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBarDefaults
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.runtime.derivedStateOf
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.glass
import dev.phonebridge.app.ui.components.lens
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.navigation.NavDestination.Companion.hierarchy
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import dev.phonebridge.app.ui.home.HomeTab
import dev.phonebridge.app.ui.remote.RemoteTab
import dev.phonebridge.app.ui.settings.SettingsTab
import dev.phonebridge.app.ui.timeline.TimelineTab

/** The four top-level destinations, in bar order. */
enum class Tab(val route: String, val label: String) {
    Home("home", "Home"),
    Timeline("timeline", "History"),
    Remote("remote", "Remote"),
    Settings("settings", "Settings"),
}

/**
 * The tab a launch opens on: the `tab` extra's route (`am start ... --es tab timeline`), else Home.
 * A test hook like MainActivity's others: MainActivity is exported, so only debuggable builds honour it.
 */
fun startTab(route: String?, debuggable: Boolean): Tab =
    if (!debuggable) Tab.Home else Tab.entries.firstOrNull { it.route == route } ?: Tab.Home

fun startTab(intent: Intent?, debuggable: Boolean): Tab = startTab(intent?.getStringExtra(TAB_EXTRA), debuggable)

const val TAB_EXTRA = "tab"

/** The Transfers screen: a destination under the tabs, reached from Home (Back returns to it). */
const val TRANSFERS_ROUTE = "transfers"

/** Bumped by MainActivity on every resume: rows showing system settings re-read them. */
val LocalResumeCount = compositionLocalOf { 0 }

private fun Tab.icon(): ImageVector = when (this) {
    Tab.Home -> Icons.Filled.Home
    Tab.Timeline -> Icons.Filled.History
    Tab.Remote -> Icons.Filled.TouchApp
    Tab.Settings -> Icons.Filled.Settings
}

/**
 * The app shell: the bottom navigation bar over the four tabs. Home is the start destination, so
 * Back from another tab returns to Home and Back on Home leaves (the standard top-level pattern).
 * The selected tab lives in the nav controller's saved state, which survives rotation and process death.
 *
 * [start] is the tab requested by the launch; [startKey] changes when a new intent asks again
 * (onNewIntent). Each key is honoured once, so a rotation does not jump back to [start].
 */
@Composable
fun RelayNavHost(start: Tab, startKey: Int = 0) {
    val nav = rememberNavController()
    val entry by nav.currentBackStackEntryAsState()
    val current = Tab.entries.firstOrNull { t -> entry?.destination?.hierarchy?.any { it.route == t.route } == true } ?: Tab.Home
    val go: (Tab) -> Unit = { t ->
        nav.navigate(t.route) {
            popUpTo(nav.graph.findStartDestination().id) { saveState = true }
            launchSingleTop = true
            restoreState = true
        }
    }
    // The Relay look sits on its light; the Native look is as before.
    val lit = lookOf(ThemeChoice.look.intValue) == Look.Relay
    val dark = isDark()
    val ctx = androidx.compose.ui.platform.LocalContext.current
    // Derived: every progress step rewrites the list, and only "is anything moving" matters here.
    val passing by remember { derivedStateOf { Transfers.items.any { it.state == TransferState.Running } } }
    val mood = moodFor(
        running = dev.phonebridge.app.Bridge.running.value,
        link = dev.phonebridge.app.Bridge.links.value[dev.phonebridge.app.Bridge.defaultPeer(ctx)?.id ?: ""]?.state,
        passing = passing,
    )
    val light = if (lit) Modifier.relayLight(mood, dark) else Modifier
    val lens = androidx.compose.runtime.remember { dev.phonebridge.app.ui.components.LensSource() }
    CompositionLocalProvider(LocalLit provides lit, dev.phonebridge.app.ui.components.LocalMood provides mood) {
    Scaffold(
        modifier = light,
        containerColor = if (lit) androidx.compose.ui.graphics.Color.Transparent else MaterialTheme.colorScheme.background,
        // A clear container names no text colour, which left black text on the dark light.
        contentColor = if (lit) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onBackground,
        // The tabs' own Scaffolds handle the status bar and their top app bars.
        contentWindowInsets = WindowInsets(0),
        bottomBar = {
            val tabs: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
                Tab.entries.forEach { t ->
                    val colors = MaterialTheme.colorScheme
                    // Bare words on glass take the strongest ink.
                    NavigationBarItem(
                        // The selected tab is a solid pill in the Relay look.
                        colors = if (lit) NavigationBarItemDefaults.colors(indicatorColor = colors.primary, selectedIconColor = colors.onPrimary, selectedTextColor = colors.onSurface, unselectedIconColor = colors.onSurface, unselectedTextColor = colors.onSurface) else NavigationBarItemDefaults.colors(),
                        selected = current == t,
                        onClick = { go(t) },
                        icon = { Icon(t.icon(), null) },
                        label = { Text(t.label) },
                    )
                }
            }
            if (lit) {
                // The floating bar of the combined design.
                val shape = RoundedCornerShape(32.dp)
                NavigationBar(
                    Modifier
                        .windowInsetsPadding(NavigationBarDefaults.windowInsets)
                        .padding(horizontal = 24.dp, vertical = 6.dp)
                        .glass(32.dp, dev.phonebridge.app.ui.components.Tier.Floating)
                        .lens(lens, 32.dp)
                        .clip(shape),
                    containerColor = if (dev.phonebridge.app.ui.components.glassOn()) androidx.compose.ui.graphics.Color.Transparent else cardColor(),
                    windowInsets = WindowInsets(0),
                    content = tabs,
                )
            } else {
                NavigationBar(containerColor = NavigationBarDefaults.containerColor, content = tabs)
            }
        },
    ) { pad ->
        val modes = LocalModes.current
        NavHost(
            nav,
            startDestination = Tab.Home.route,
            // The bar's height (with the gesture inset) is consumed, so the tabs do not pad for it twice.
            // The Relay look lays its floating bar over the screens: they take the room themselves, below.
            modifier = if (lit) Modifier else Modifier.padding(pad).consumeWindowInsets(pad),
            enterTransition = { fadeIn(tokenSpec(Tokens.Springs.Standard, modes)) },
            exitTransition = { fadeOut(tokenSpec(Tokens.Springs.Standard, modes)) },
        ) {
            composable(Tab.Home.route) {
                CompositionLocalProvider(LocalBarInset provides if (lit) pad.calculateBottomPadding() else 0.dp, dev.phonebridge.app.ui.components.LocalLens provides lens.takeIf { lit }) {
                    HomeTab(onTimeline = { go(Tab.Timeline) }, onTransfers = { nav.navigate(TRANSFERS_ROUTE) })
                }
            }
            composable(TRANSFERS_ROUTE) { Above(lit, pad) { TransfersScreen(onBack = { nav.popBackStack() }) } }
            composable(Tab.Timeline.route) { Above(lit, pad) { TimelineTab() } }
            composable(Tab.Remote.route) { Above(lit, pad) { RemoteTab() } }
            composable(Tab.Settings.route) { Above(lit, pad) { SettingsTab(onDone = { go(Tab.Home) }) } }
        }
        // After the NavHost so its graph is set when this runs.
        var handled by rememberSaveable { mutableIntStateOf(-1) }
        LaunchedEffect(startKey) {
            if (handled != startKey) {
                handled = startKey
                if (start != current) go(start)
            }
        }
    }
    }
}

/** The room the floating tab bar takes at the bottom of a screen that lies under it. */
val LocalBarInset = androidx.compose.runtime.compositionLocalOf { 0.dp }

/** A screen that stays above the bar. The Native look's screens are padded by the host already. */
@Composable
private fun Above(lit: Boolean, pad: PaddingValues, screen: @Composable () -> Unit) {
    if (lit) Box(Modifier.padding(pad).consumeWindowInsets(pad)) { screen() } else screen()
}
