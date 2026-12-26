package dev.phonebridge.app.ui

import androidx.compose.ui.unit.Density
import android.content.Intent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarDefaults
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavDestination.Companion.hierarchy
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.ui.components.ClearOfBars
import dev.phonebridge.app.ui.components.Fades
import dev.phonebridge.app.ui.components.LensSource
import dev.phonebridge.app.ui.components.LocalLens
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.LocalModes
import dev.phonebridge.app.ui.components.LocalUnderBar
import dev.phonebridge.app.ui.components.LocalWall
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.Wall
import dev.phonebridge.app.ui.components.lens
import dev.phonebridge.app.ui.components.moodFor
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.components.rememberWall
import dev.phonebridge.app.ui.components.underBar
import dev.phonebridge.app.ui.components.wallpaper
import dev.phonebridge.app.ui.home.HOME_CORNER
import dev.phonebridge.app.ui.home.HOME_MARGIN
import dev.phonebridge.app.ui.home.HomeDock
import dev.phonebridge.app.ui.home.HomeTab
import dev.phonebridge.app.ui.home.conversing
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

/**
 * The Relay look's tab colours, its one selected style (THEME-FINAL rule 6): the open tab is a tonal pill, the accent
 * at 0.12, with its icon in the accent. Every word stays in the text colour, as M3 does: on glass the accent falls to
 * 4.1:1 over a bright message.
 */
data class TabInk(val indicator: Color, val icon: Color, val word: Color)

fun tabInk(s: ColorScheme): TabInk = TabInk(indicator = s.primary.copy(alpha = 0.12f), icon = s.primary, word = s.onSurface)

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
 * (onNewIntent). Each key is honoured once, so a rotation does not jump back to [start]. [transfers] grows with each
 * request for the Transfers screen.
 */
@Composable
fun RelayNavHost(start: Tab, startKey: Int = 0, transfers: Int = 0) {
    val nav = rememberNavController()
    val entry by nav.currentBackStackEntryAsState()
    val current = Tab.entries.firstOrNull { t -> entry?.destination?.hierarchy?.any { it.route == t.route } == true } ?: Tab.Home
    var again by remember { mutableIntStateOf(0) }
    val go: (Tab) -> Unit = { t ->
        // The open tab tapped again: its list glides back to where it begins.
        if (entry?.destination?.route == t.route) again++
        else nav.navigate(t.route) {
            popUpTo(nav.graph.findStartDestination().id) { saveState = true }
            launchSingleTop = true
            restoreState = true
        }
    }
    // The Relay look sits on its light; the Native look is as before.
    val lit = lookOf(ThemeChoice.look.intValue) == Look.Relay
    val wall = groundOf(lit)
    val lens = remember { LensSource() }
    // The tabs' part of the floating bar is 64 dp at the default text size; it follows the words. Above it stands Home's.
    val tabsHigh = 48.dp + with(LocalDensity.current) { MaterialTheme.typography.labelMedium.lineHeight.toDp() }
    var dockHigh by remember { mutableStateOf(0.dp) }
    CompositionLocalProvider(LocalLit provides lit, LocalWall provides wall, LocalTabAgain provides again) {
    Scaffold(
        modifier = if (wall != null) Modifier.wallpaper(wall) else Modifier,
        containerColor = pageColor(),
        // A clear container names no text colour, which left black text on the dark wallpaper.
        contentColor = if (lit) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onBackground,
        // The tabs' own Scaffolds handle the status bar and their top app bars.
        contentWindowInsets = WindowInsets(0),
        bottomBar = {
            val pill = remember { Pill() }
            val tabs: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
                Tab.entries.forEach { t ->
                    val colors = MaterialTheme.colorScheme
                    val ink = tabInk(colors)
                    NavigationBarItem(
                        colors = if (lit) NavigationBarItemDefaults.colors(indicatorColor = Color.Transparent, selectedIconColor = ink.icon, selectedTextColor = ink.word, unselectedIconColor = ink.word, unselectedTextColor = ink.word) else NavigationBarItemDefaults.colors(),
                        selected = current == t,
                        onClick = { go(t) },
                        icon = { Icon(t.icon(), null, Modifier.onGloballyPositioned { pill.at[t] = it.positionInRoot() + Offset(it.size.width / 2f, it.size.height / 2f) }) },
                        // Four words share the width: past 1.3 times they would break in the middle.
                        label = {
                            val d = LocalDensity.current
                            CompositionLocalProvider(LocalDensity provides Density(d.density, d.fontScale.coerceAtMost(1.3f))) { Text(t.label, maxLines = 1) }
                        },
                    )
                }
            }
            if (lit) {
                // One pane for Home's message box and the tabs, as wide as the cards.
                val route = entry?.destination?.route
                val travels = moves()
                val density = LocalDensity.current
                Column(
                    Modifier
                        // It floats over the pages, so it tells the Scaffold no height: else every frame of the keyboard would
                        // hand the content a new padding and compose it again.
                        .layout { bar, room ->
                            val drawn = bar.measure(room)
                            layout(drawn.width, 0) { drawn.place(0, -drawn.height) }
                        }
                        .windowInsetsPadding(NavigationBarDefaults.windowInsets.union(WindowInsets.ime))
                        .padding(horizontal = HOME_MARGIN, vertical = Spacing.sm)
                        .pane(HOME_CORNER, Tier.Floating)
                        .lens(lens, HOME_CORNER),
                ) {
                    AnimatedVisibility(
                        conversing() && (route == null || route == Tab.Home.route),
                        enter = if (travels) expandVertically(motion(Tokens.Springs.Standard), Alignment.Top) + fadeIn(tween(Tokens.Motion.NORMAL_MS)) else EnterTransition.None,
                        exit = if (travels) shrinkVertically(motion(Tokens.Springs.Standard), Alignment.Top) + fadeOut(tween(Tokens.Motion.FAST_MS)) else ExitTransition.None,
                    ) {
                        Box(Modifier.onSizeChanged { dockHigh = with(density) { it.height.toDp() } }) { HomeDock() }
                    }
                    NavigationBar(
                        Modifier.yieldsToKeyboard().height(tabsHigh).markedTab(pill, current, tabInk(MaterialTheme.colorScheme).indicator),
                        containerColor = Color.Transparent,
                        windowInsets = WindowInsets(0),
                        content = tabs,
                    )
                }
            } else {
                NavigationBar(containerColor = NavigationBarDefaults.containerColor, content = tabs)
            }
        },
    ) { pad ->
        // A composable of its own: the keyboard re-measures this Scaffold on every frame, and this is skipped then.
        // The bar's height (with the gesture inset) is consumed, so the tabs do not pad for it twice.
        // The Relay look lays its floating bar over the screens: they take the room themselves, in [Under].
        Pages(nav, if (lit) Modifier else Modifier.padding(pad).consumeWindowInsets(pad), lit, lens, tabsHigh, dockHigh, go)
        // After the NavHost so its graph is set when this runs.
        var handled by rememberSaveable { mutableIntStateOf(-1) }
        LaunchedEffect(startKey) {
            if (handled != startKey) {
                handled = startKey
                if (start != current) go(start)
            }
        }
        var opened by rememberSaveable { mutableIntStateOf(0) }
        LaunchedEffect(transfers) {
            if (opened != transfers) {
                opened = transfers
                nav.navigate(TRANSFERS_ROUTE) { launchSingleTop = true }
            }
        }
    }
    }
}

/** The screens themselves. */
@Composable
private fun Pages(nav: NavHostController, modifier: Modifier, lit: Boolean, lens: LensSource, tabsHigh: Dp, dockHigh: Dp, go: (Tab) -> Unit) {
    val modes = LocalModes.current
    // The PC whose page Home asked for, until Settings has opened it.
    var openPc by rememberSaveable { mutableStateOf<String?>(null) }
    NavHost(
        nav,
        startDestination = Tab.Home.route,
        // The bar's height (with the gesture inset) is consumed, so the tabs do not pad for it twice.
        // The Relay look lays its floating bar over the screens: they take the room themselves, below.
        modifier = modifier,
        // A tab comes in from its own side of the bar, a page above the tabs from the right; both go back that way.
        enterTransition = { comesIn(if (goesRight(initialState, targetState)) 1 else -1, modes) },
        exitTransition = { leaves(if (goesRight(initialState, targetState)) -1 else 1, modes) },
    ) {
        composable(Tab.Home.route) {
            Under(lit, lens, tabsHigh, dockHigh) { HomeTab(onTimeline = { go(Tab.Timeline) }, onTransfers = { nav.navigate(TRANSFERS_ROUTE) }, onPc = { openPc = it; go(Tab.Settings) }) }
        }
        composable(TRANSFERS_ROUTE) { Under(lit, lens, tabsHigh) { TransfersScreen(onBack = { nav.popBackStack() }) } }
        composable(Tab.Timeline.route) { Under(lit, lens, tabsHigh) { TimelineTab() } }
        composable(Tab.Remote.route) { Above(lit, tabsHigh) { RemoteTab() } }
        composable(Tab.Settings.route) { Under(lit, lens, tabsHigh) { SettingsTab(openPc) { openPc = null } } }
    }
}

/** Where each tab's icon is, and how far the marker has come, both in the window's coordinates. */
private class Pill {
    val at = mutableStateMapOf<Tab, Offset>()
    val x = Animatable(Float.NaN)
    var bar by mutableStateOf(Offset.Zero)
    /** Which tab it stands at. When the bar itself changes (rotation, text size) it is simply there. */
    var tab: Tab? = null
}

/** The one marker of the bar: a tonal pill behind the open tab's icon, that glides to the next one. */
@Composable
private fun Modifier.markedTab(pill: Pill, current: Tab, colour: Color): Modifier {
    // Only across: the keyboard moves the icons up and down on every frame, which is the drawing's business alone.
    val across by remember(pill, current) { derivedStateOf { pill.at[current]?.x } }
    val travels = moves()
    val spec = motion<Float>(Tokens.Springs.Emphasised)
    LaunchedEffect(current, across) {
        val x = across ?: return@LaunchedEffect
        val from = pill.tab
        pill.tab = current
        if (travels && from != null && from != current) pill.x.animateTo(x, spec) else pill.x.snapTo(x)
    }
    return onGloballyPositioned { pill.bar = it.positionInRoot() }.drawBehind {
        val to = pill.at[current] ?: return@drawBehind
        val y = to.y
        val x = pill.x.value.takeUnless { it.isNaN() } ?: to.x
        val s = Size(64.dp.toPx(), 32.dp.toPx())
        drawRoundRect(colour, Offset(x - pill.bar.x - s.width / 2, y - pill.bar.y - s.height / 2), s, CornerRadius(s.height / 2))
    }
}

/** Whether [to] stands to the right of [from]: by the order of the bar; a page above the tabs is right of them all. */
private fun goesRight(from: NavBackStackEntry, to: NavBackStackEntry): Boolean {
    fun place(e: NavBackStackEntry) = Tab.entries.indexOfFirst { it.route == e.destination.route }.let { if (it < 0) Tab.entries.size else it }
    return place(to) > place(from)
}

/** Grows each time the open tab is tapped again. */
val LocalTabAgain = compositionLocalOf { 0 }

/** Runs [then] when the open tab is tapped again, never when the screen merely comes back. */
@Composable
fun OnTabAgain(then: suspend () -> Unit) {
    val now = LocalTabAgain.current
    val seen = remember { intArrayOf(now) }
    LaunchedEffect(now) {
        if (seen[0] != now) { seen[0] = now; then() }
    }
}

/** What the light shows now: Relay's state, the default PC's link, and whether a file is on its way. */
@Composable
private fun shellMood(): Mood {
    // Derived: every progress step rewrites the list, and only "is anything moving" matters here.
    val passing by remember { derivedStateOf { Transfers.items.any { it.state == TransferState.Running } } }
    val bridge = dev.phonebridge.app.Bridge
    if (!bridge.running.value && bridge.shownOn()) return Mood.Connecting
    return moodFor(running = bridge.running.value, link = bridge.defaultLink(), passing = passing)
}

/** The wallpaper the Relay look lies on now; none with transparency turned down or in Lite mode, which says "No blur". */
@Composable
private fun groundOf(lit: Boolean): Wall? {
    val modes = LocalModes.current
    return if (lit && !modes.reducedTransparency && !modes.highContrast && !modes.lite) rememberWall(shellMood(), isDark()) else null
}

/** The ground of a screen outside the tabs (scanner, touchpad): the same as in them. */
@Composable
fun RelayPage(content: @Composable () -> Unit) {
    val lit = lookOf(ThemeChoice.look.intValue) == Look.Relay
    val wall = groundOf(lit)
    CompositionLocalProvider(LocalLit provides lit, LocalWall provides wall) {
        Surface(
            Modifier.fillMaxSize().then(if (wall != null) Modifier.wallpaper(wall) else Modifier),
            color = pageColor(MaterialTheme.colorScheme.surface),
            contentColor = MaterialTheme.colorScheme.onSurface,
            content = content,
        )
    }
}

/** A page whose rows run on under the floating bar. The Native look's pages are padded by the host already. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun Under(lit: Boolean, lens: LensSource, tabs: Dp, dock: Dp = 0.dp, page: @Composable () -> Unit) {
    // Both looks build the same tree and differ only in what they hand down: a page at another place in it would be
    // built again and forget which of its pages was open.
    val density = LocalDensity.current
    val nav = WindowInsets.navigationBars
    val keyboard = WindowInsets.ime
    // Derived and handed down unread: the keyboard changes it every frame, and only the layout may follow.
    val under = remember(density, nav, keyboard, tabs, dock) {
        derivedStateOf { with(density) { underBar(nav.getBottom(this).toDp(), keyboard.getBottom(this).toDp(), tabs, dock) } }
    }
    val clear = remember(density, under) { with(density) { ClearOfBars(Fades.toPx()) { under.value.room.toPx() } } }
    val barred = if (lit) Modifier.consumeWindowInsets(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)) else Modifier
    CompositionLocalProvider(
        LocalUnderBar provides if (lit) under else LocalUnderBar.current,
        LocalLens provides if (lit) lens else LocalLens.current,
        LocalBringIntoViewSpec provides if (lit) clear else LocalBringIntoViewSpec.current,
    ) {
        Box(barred, propagateMinConstraints = true) { page() }
    }
}

/** A page that ends above the floating bar, and makes room for the keyboard itself. */
@Composable
private fun Above(lit: Boolean, tabs: Dp, page: @Composable () -> Unit) {
    if (!lit) return page()
    val room = PaddingValues(bottom = underBar(WindowInsets.navigationBars.high(), 0.dp, tabs, 0.dp).all)
    Box(Modifier.padding(room).consumeWindowInsets(room)) { page() }
}

@Composable
private fun WindowInsets.high(): Dp = with(LocalDensity.current) { getBottom(this).toDp() }

/** The tabs give way to the keyboard: what stands above them stays where it is until the keyboard has come that far. */
@Composable
private fun Modifier.yieldsToKeyboard(): Modifier {
    val keyboard = WindowInsets.ime
    val nav = WindowInsets.navigationBars
    return layout { tabs, room ->
        val row = tabs.measure(room)
        val gone = (keyboard.getBottom(this) - nav.getBottom(this)).coerceIn(0, row.height)
        layout(row.width, row.height - gone) { row.placeWithLayer(0, 0) { alpha = 1f - gone.toFloat() / row.height } }
    }
}
