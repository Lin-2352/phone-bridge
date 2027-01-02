package dev.phonebridge.app.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.LocalWall
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.rememberWall
import dev.phonebridge.app.ui.components.wallpaper
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onNodeWithContentDescription
import com.github.takahirom.roborazzi.captureRoboImage
import dev.phonebridge.app.ui.home.HomeTab
import org.junit.Assume.assumeTrue
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.onNodeWithText
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode

/**
 * Review pictures of the phone's screens, written only when `RELAY_SHOTS` names a folder (they are for eyes, not
 * golden files). Run: RELAY_SHOTS=<dir> gradlew :app:testDebugUnitTest --tests *ShotTest
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
open class ShotTest {
    /** The text size of the run; the subclasses below picture the same scenes turned and with large text. */
    protected open val textScale = 1f
    /** Where this run's pictures go, under `RELAY_SHOTS`. */
    protected open val folder = ""

    // Before the Compose rule, which starts the activity that reads the text size.
    @get:Rule(order = 0)
    val sized = object : org.junit.rules.ExternalResource() {
        override fun before() {
            if (textScale != 1f) org.robolectric.RuntimeEnvironment.setFontScale(textScale)
        }
    }

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private fun dir(): String? = System.getenv("RELAY_SHOTS")?.let { (it + folder).also { d -> java.io.File(d).mkdirs() } }

    /** A picture, and beside it in cut.txt every text on it that did not fit. */
    private fun snap(path: String) {
        compose.onRoot().captureRoboImage(path)
        sweep(path)
    }

    @OptIn(com.github.takahirom.roborazzi.ExperimentalRoborazziApi::class)
    private fun snapScreen(path: String) {
        com.github.takahirom.roborazzi.captureScreenRoboImage(path)
        sweep(path)
    }

    private fun sweep(path: String) {
        val action = androidx.compose.ui.semantics.SemanticsActions.GetTextLayoutResult
        val cut = compose.onAllNodes(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(action), useUnmergedTree = true)
            .fetchSemanticsNodes(atLeastOneRootRequired = false)
            .mapNotNull { node ->
                val found = mutableListOf<androidx.compose.ui.text.TextLayoutResult>()
                compose.runOnUiThread { node.config[action].action?.invoke(found) }
                found.firstOrNull()?.takeIf { l ->
                    // Words that end in "…", stop before their last line, or are taller than their place.
                    (0 until l.lineCount).any { l.isLineEllipsized(it) } || l.multiParagraph.didExceedMaxLines || l.multiParagraph.height > l.size.height + 1
                }?.layoutInput?.text?.text
            }
        if (cut.isNotEmpty()) java.io.File(path).resolveSibling("cut.txt").appendText(cut.joinToString("") { "${java.io.File(path).name}: $it\n" })
    }

    /** A phone with room for the glass: the test phone's 0 bytes of memory would draw every screen in Lite mode. */
    @org.junit.Before
    fun enough_memory() {
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        val info = android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 }
        org.robolectric.Shadows.shadowOf(app.getSystemService(android.app.ActivityManager::class.java)).setMemoryInfo(info)
        // Every sheet and question hides other apps' overlays while it shows.
        org.robolectric.Shadows.shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
    }

    @Test
    fun every_tab_in_light_and_dark() {
        val dir = dir()
        assumeTrue(dir != null)
        val choice = ThemeChoice
        choice.look.intValue = 1
        choice.mode.intValue = 1
        val tab = androidx.compose.runtime.mutableStateOf(Tab.Home)
        // Home keeps a clock running, so it is never "idle": the test moves the time itself.
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(tab.value, tab.value.ordinal) } }
        for (t in Tab.entries) {
            change { tab.value = t }
            for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                change { choice.mode.intValue = mode }
                compose.mainClock.advanceTimeBy(2_000)
                snap("$dir/${t.name.lowercase()}-$name.png")
            }
        }
    }

    /** The combined Home with a PC to talk to, faked: connected and out of reach, tall and at large text. */
    @Test
    fun combined_home() {
        val dir = dir()
        assumeTrue(dir != null)
        val choice = ThemeChoice
        choice.look.intValue = 1
        choice.mode.intValue = 1
        val bridge = dev.phonebridge.app.Bridge
        bridge.running.value = true
        bridge.nodeReady.value = true
        bridge.linked.value = "Studio PC"
        bridge.pcs.value = dev.phonebridge.app.Pcs(listOf(uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        val link = { s: dev.phonebridge.app.LinkState -> bridge.links.value = mapOf("pc" to dev.phonebridge.app.PcLink(s)) }
        link(dev.phonebridge.app.LinkState.Connected)
        // Yesterday at noon, so that a picture reads the same whenever it is taken.
        val at = java.time.LocalDate.now().minusDays(1).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        val Pc = "Studio PC"
        dev.phonebridge.app.Timeline.init(androidx.test.core.app.ApplicationProvider.getApplicationContext())
        // The "needs attention" card has its own scene; elsewhere it would hide the conversation.
        val prefs = dev.phonebridge.app.Prefs(androidx.test.core.app.ApplicationProvider.getApplicationContext())
        prefs.notifyToPc = false
        compose.mainClock.autoAdvance = false
        // Composed afresh for each scene: a scene must not inherit the last one's scroll.
        val scene = androidx.compose.runtime.mutableStateOf(0)
        val fontScale = androidx.compose.runtime.mutableStateOf(1f)
        compose.setContent {
            val density = androidx.compose.ui.platform.LocalDensity.current.density
            androidx.compose.runtime.CompositionLocalProvider(androidx.compose.ui.platform.LocalDensity provides androidx.compose.ui.unit.Density(density, textScale * fontScale.value)) {
                androidx.compose.runtime.key(scene.value) { RelayTheme { RelayNavHost(Tab.Home) } }
            }
        }
        fun shot(name: String) {
            change { scene.value++ }
            for ((mode, theme) in listOf(1 to "light", 2 to "dark")) {
                change { choice.mode.intValue = mode }
                compose.mainClock.advanceTimeBy(2_000)
                snap("$dir/combined-$name-$theme.png")
            }
        }
        fun state(s: dev.phonebridge.app.LinkState) = change { link(s) }
        shot("empty")
        change { dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPhone, Pc, at - 3_600_000, "Invoice-October.pdf", 340_000)) }
        change { dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.ClipText, dev.phonebridge.app.TlDir.ToPc, Pc, at - 600_000, chars = 14)) }
        change { dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPc, Pc, at - 60_000, "IMG_2041.jpg", 2_100_000)) }
        shot("on")
        state(dev.phonebridge.app.LinkState.Connecting)
        shot("connecting")
        state(dev.phonebridge.app.LinkState.Away)
        shot("away")
        state(dev.phonebridge.app.LinkState.Connected)
        change { bridge.running.value = false }
        shot("paused")
        change { bridge.running.value = true }
        change { dev.phonebridge.app.AudioShare.sharingWith.value = Pc }
        dev.phonebridge.app.ui.Transfers.items.add(dev.phonebridge.app.ui.TransferItem(1, 1, "", Pc, "Holiday.mp4", 148_000_000, 62_000_000, true, dev.phonebridge.app.ui.TransferState.Running))
        shot("sending")
        change { dev.phonebridge.app.AudioShare.sharingWith.value = null }
        dev.phonebridge.app.ui.Transfers.items.clear()
        for (i in 1..14) dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, if (i % 3 == 0) dev.phonebridge.app.TlDir.ToPhone else dev.phonebridge.app.TlDir.ToPc, Pc, at - 1_000L * i, "photo-$i.jpg", 1_000_000))
        prefs.notifyToPc = true
        shot("full")
        // Scrolled back, so that the newest lines lie under the dock: what the lens bends.
        prefs.notifyToPc = false
        change { scene.value++ }
        change { choice.mode.intValue = 1 }
        compose.mainClock.advanceTimeBy(2_000)
        compose.onNodeWithText("photo-2.jpg").performTouchInput { down(center); moveBy(androidx.compose.ui.geometry.Offset(0f, 330f), 400); up() }
        compose.mainClock.advanceTimeBy(2_000)
        snap("$dir/combined-scrolled-light.png")
        change { choice.mode.intValue = 2 }
        compose.mainClock.advanceTimeBy(2_000)
        snap("$dir/combined-scrolled-dark.png")
        prefs.notifyToPc = true
        prefs.notifyToPc = false
        change { choice.reduceTransparency.value = true }
        shot("solid")
        change { choice.reduceTransparency.value = false }
        change { fontScale.value = 1.3f }
        shot("large")
        change { fontScale.value = 1f }
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        change { bridge.pcsChanged(app); bridge.links.value = emptyMap(); dev.phonebridge.app.Timeline.clear() }
        shot("no-pc")
        bridge.running.value = false
        bridge.links.value = emptyMap()
        dev.phonebridge.app.Timeline.clear()
    }

    /** The Native look is not meant to change: these are for comparing before and after a redraw. */
    @Test
    @Config(sdk = [30])
    fun native_tabs_in_light_and_dark() {
        val dir = dir()
        assumeTrue(dir != null)
        val choice = ThemeChoice
        choice.look.intValue = 0
        val tab = androidx.compose.runtime.mutableStateOf(Tab.Home)
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(tab.value, tab.value.ordinal) } }
        for (t in Tab.entries) {
            change { tab.value = t }
            for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                change { choice.mode.intValue = mode }
                compose.mainClock.advanceTimeBy(2_000)
                snap("$dir/native-${t.name.lowercase()}-$name.png")
            }
        }
    }

    @Test
    fun transfers_and_every_light() {
        val dir = dir()
        assumeTrue(dir != null)
        val choice = ThemeChoice
        choice.look.intValue = 1
        val shown = androidx.compose.runtime.mutableStateOf<Mood?>(null)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            RelayTheme {
                val mood = shown.value
                val wall = rememberWall(mood ?: Mood.On, isDark())
                androidx.compose.runtime.CompositionLocalProvider(LocalLit provides true, LocalWall provides wall) {
                    Box(Modifier.fillMaxSize().wallpaper(wall)) {
                        if (mood == null) {
                            TransfersScreen(onBack = {})
                        } else {
                            Column(Modifier.padding(16.dp)) {
                                Text("${mood.name}: text on the light", color = MaterialTheme.colorScheme.onSurface)
                                Text("A link on the light", color = MaterialTheme.colorScheme.primary)
                                RelayCard {
                                    Column(Modifier.padding(16.dp)) {
                                        Text("Text on a card", color = MaterialTheme.colorScheme.onSurface)
                                        Text("Quiet text on a card", color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for (mood in listOf(null) + Mood.entries) {
            change { shown.value = mood }
            for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                change { choice.mode.intValue = mode }
                compose.mainClock.advanceTimeBy(2_000)
                snap("$dir/mood-${mood?.name?.lowercase() ?: "transfers"}-$name.png")
            }
        }
    }

    /** The rows of every Settings page, composed by themselves: walking there through the list stalls under the test clock. */
    @Test
    fun settings_rows_of_every_page() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        val bridge = dev.phonebridge.app.Bridge
        val peer = uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")
        bridge.pcs.value = dev.phonebridge.app.Pcs(listOf(peer), mapOf("pc" to "Studio PC"), "pc")
        val pages = listOf<Pair<String, @androidx.compose.runtime.Composable () -> Unit>>(
            "pcs" to { dev.phonebridge.app.ui.settings.PcsPage {} },
            "one-pc" to { dev.phonebridge.app.ui.settings.PcPage(peer) {} },
            "clipboard" to { dev.phonebridge.app.ui.settings.ClipboardPage { _, _, _ -> } },
            "files" to { dev.phonebridge.app.ui.settings.FilesPage() },
            "notifications" to { dev.phonebridge.app.ui.settings.NotificationsPage() },
            "screen" to { dev.phonebridge.app.ui.settings.ScreenPage() },
            "camera" to { dev.phonebridge.app.ui.settings.CameraPage {} },
            "audio" to { dev.phonebridge.app.ui.settings.AudioPage() },
            "appearance" to { dev.phonebridge.app.ui.settings.AppearancePage() },
            "security" to { dev.phonebridge.app.ui.settings.SecurityPage() },
            "background" to { dev.phonebridge.app.ui.settings.BackgroundPage() },
            "about" to { dev.phonebridge.app.ui.settings.AboutPage { _, _, _ -> } },
        )
        val at = androidx.compose.runtime.mutableStateOf(0)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            RelayTheme {
                androidx.compose.material3.Surface(androidx.compose.ui.Modifier.fillMaxSize()) {
                    androidx.compose.foundation.layout.Column(androidx.compose.ui.Modifier.verticalScroll(androidx.compose.foundation.rememberScrollState())) {
                        androidx.compose.runtime.key(at.value) { pages[at.value].second() }
                    }
                }
            }
        }
        for ((i, page) in pages.withIndex()) {
            for ((mode, theme) in listOf(1 to "light", 2 to "dark")) {
                change { at.value = i; ThemeChoice.mode.intValue = mode }
                compose.mainClock.advanceTimeBy(2_000)
                snap("$dir/set-${page.first}-$theme.png")
            }
        }
        bridge.pcs.value = dev.phonebridge.app.Pcs()
    }

    /** A still screen asks for no frames. */
    /** The sheets and questions that open over a page: each in its own window, so the whole screen is pictured. */
    @OptIn(com.github.takahirom.roborazzi.ExperimentalRoborazziApi::class)
    @Test
    fun sheets_and_dialogs() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        val icon = dev.phonebridge.app.ui.home.SessionKind.Screen.icon
        val rows = listOf(
            dev.phonebridge.app.ui.PickerRow("a", "Studio PC", "Connected", true, true),
            dev.phonebridge.app.ui.PickerRow("b", "Living room laptop with a long name", "Not connected", false, false),
        )
        val scenes = listOf<Pair<String, @androidx.compose.runtime.Composable () -> Unit>>(
            "consent" to { dev.phonebridge.app.ConsentDialog("Let Studio PC see this screen?", "Everything on it, until you stop.", icon, {}, {}, {}) },
            "consent-once" to { dev.phonebridge.app.ConsentDialog("Let Studio PC use the camera?", "Until you stop it.", icon, {}, {}) },
            "remove" to { dev.phonebridge.app.RelayDialog("Remove Studio PC?", {}, "Remove", dismissText = "Cancel", destructive = true) { Text("It can no longer reach this phone.") } },
            "three" to { dev.phonebridge.app.RelayDialog("Send to Studio PC?", {}, "Send", dismissText = "Cancel", extraText = "Change PC") { Text("3 files, 12 MB") } },
            "notice" to { dev.phonebridge.app.RelayDialog("Camera in use", {}, null, dismissText = "Close") { Text("Another app has it.") } },
            "picker" to { dev.phonebridge.app.ui.DevicePickerSheet(rows, {}, {}) },
            "new-pc" to { dev.phonebridge.app.ui.settings.NewPcSheet("pc", "Studio PC") {} },
        )
        val scene = androidx.compose.runtime.mutableStateOf(0)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            androidx.compose.runtime.key(scene.value) { RelayTheme { Box(Modifier.fillMaxSize()) { scenes[scene.value].second() } } }
        }
        for ((i, s) in scenes.withIndex()) {
            for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                change { ThemeChoice.mode.intValue = mode; scene.value = i }
                // Twice: a sheet asks for its window in the first and slides into it in the second.
                repeat(2) { compose.mainClock.advanceTimeBy(2_000); org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle() }
                snapScreen("$dir/over-${s.first}-$name.png")
            }
        }
    }

    /** The screens that are activities of their own: started as Android starts them. */
    @OptIn(com.github.takahirom.roborazzi.ExperimentalRoborazziApi::class)
    @Test
    fun the_screens_that_are_activities() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        val bridge = dev.phonebridge.app.Bridge
        bridge.pcs.value = dev.phonebridge.app.Pcs(listOf(uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        compose.mainClock.autoAdvance = false
        val shown = listOf("quick-panel" to dev.phonebridge.app.QuickPanelActivity::class.java, "scanner" to dev.phonebridge.app.ScanActivity::class.java, "touchpad" to dev.phonebridge.app.TouchpadActivity::class.java)
        for ((name, activity) in shown) {
            for ((mode, theme) in listOf(1 to "light", 2 to "dark")) {
                // These load the stored choice as they start.
                val prefs = dev.phonebridge.app.Prefs(androidx.test.core.app.ApplicationProvider.getApplicationContext())
                prefs.themeLook = 1
                prefs.theme = mode
                val running = org.robolectric.Robolectric.buildActivity(activity).setup()
                compose.mainClock.advanceTimeBy(2_000)
                snapScreen("$dir/$name-$theme.png")
                running.pause().stop().destroy()
            }
        }
    }

    @Test
    fun the_relay_look_comes_to_rest() {
        ThemeChoice.look.intValue = 1
        compose.setContent { RelayTheme { Text("Still") } }
        compose.waitForIdle()
    }

    /** Transfers with files in every state, beside the empty one above. */
    @Test
    fun transfers_with_rows() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        val states = dev.phonebridge.app.ui.TransferState.entries
        dev.phonebridge.app.ui.Transfers.items.addAll(states.mapIndexed { i, st -> dev.phonebridge.app.ui.TransferItem(i + 1L, i + 1L, "", "Studio PC", listOf("Contract.pdf", "Holiday in the mountains, the long cut.mp4", "photo-2.jpg", "Backup.zip", "notes.txt", "Slides.pptx")[i], 148_000_000, 62_000_000, i % 2 == 0, st, asked = true, why = if (st.name == "Failed") "Studio PC declined it" else null, retry = st.name == "Failed" || st.name == "Cancelled") })
        // A received file, saved and one that still has to be.
        dev.phonebridge.app.ui.Transfers.items.addAll(listOf("content://media/1", "file:///x/files/incoming/a.pdf").mapIndexed { i, u -> dev.phonebridge.app.ui.TransferItem(20L + i, 20L + i, "", "Studio PC", "Report $i.pdf", 2_400_000, 2_400_000, false, dev.phonebridge.app.ui.TransferState.Done, uri = u) })
        compose.mainClock.autoAdvance = false
        compose.setContent {
            RelayTheme {
                val wall = rememberWall(Mood.On, isDark())
                androidx.compose.runtime.CompositionLocalProvider(LocalLit provides true, LocalWall provides wall) {
                    Box(Modifier.fillMaxSize().wallpaper(wall)) { TransfersScreen(onBack = {}) }
                }
            }
        }
        for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
            change { ThemeChoice.mode.intValue = mode }
            compose.mainClock.advanceTimeBy(2_000)
            snap("$dir/transfers-rows-$name.png")
        }
        dev.phonebridge.app.ui.Transfers.items.clear()
    }

    /** History with rows in both looks, and Native's Home with more than one thing to fix. */
    @Test
    fun history_rows_and_two_needs() {
        val dir = dir()
        assumeTrue(dir != null)
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        dev.phonebridge.app.Timeline.init(app)
        val at = java.time.LocalDate.now().minusDays(1).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPhone, "Studio PC", at - 90_000_000, "Invoice-October.pdf", 340_000))
        dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.ClipText, dev.phonebridge.app.TlDir.ToPc, "Studio PC", at - 600_000, chars = 14))
        dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPc, "Studio PC", at - 60_000, "IMG_2041.jpg", 2_100_000))
        val prefs = dev.phonebridge.app.Prefs(app)
        prefs.notifyToPc = true
        prefs.shareScreenshots = true
        val choice = ThemeChoice
        val tab = androidx.compose.runtime.mutableStateOf(Tab.Timeline)
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(tab.value, tab.value.ordinal) } }
        for ((look, lookName) in listOf(1 to "lit", 0 to "native")) {
            for (t in listOf(Tab.Timeline, Tab.Home)) {
                change { choice.look.intValue = look; tab.value = t }
                for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                    change { choice.mode.intValue = mode }
                    compose.mainClock.advanceTimeBy(2_000)
                    snap("$dir/filled-$lookName-${t.name.lowercase()}-$name.png")
                }
            }
        }
        dev.phonebridge.app.Timeline.clear()
        prefs.shareScreenshots = false
    }

    /** A message that did not leave, History with search, filters and rows ticked, and the + menu. */
    @Test
    fun outbox_history_selection_and_add_menu() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        ThemeChoice.mode.intValue = 1
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        val bridge = dev.phonebridge.app.Bridge
        bridge.running.value = true
        bridge.nodeReady.value = true
        bridge.linked.value = "Studio PC"
        val peer = uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")
        dev.phonebridge.app.Prefs(app).knownPcs = listOf(peer)
        bridge.pcs.value = dev.phonebridge.app.Pcs(listOf(peer), mapOf("pc" to "Studio PC"), "pc")
        bridge.links.value = mapOf("pc" to dev.phonebridge.app.PcLink(dev.phonebridge.app.LinkState.Connected))
        dev.phonebridge.app.Timeline.init(app)
        val at = java.time.LocalDate.now().minusDays(1).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        for (i in 1..12) dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPc, "Studio PC", at - 1_000L * i, "photo-$i.jpg", 1_000_000))
        kotlinx.coroutines.runBlocking {
            dev.phonebridge.app.Outbox.send(app, "pc", "See you at eight, bring the long cable", historyOn = false, scope = this, on = kotlinx.coroutines.Dispatchers.Unconfined) { "Nobody answered on Studio PC" }.join()
        }
        val tab = androidx.compose.runtime.mutableStateOf(Tab.Home)
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(tab.value, tab.value.ordinal) } }
        fun settle() = repeat(2) { compose.mainClock.advanceTimeBy(2_000); org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle() }
        settle()
        snap("$dir/piece-failed-message.png")
        compose.onNodeWithContentDescription("Add").performClick()
        settle()
        snapScreen("$dir/piece-add-menu.png")
        change { tab.value = Tab.Timeline }
        settle()
        snapScreen("$dir/piece-history-search.png")
        compose.onAllNodesWithText("photo-", substring = true)[0].performTouchInput { longClick() }
        settle()
        snapScreen("$dir/piece-history-ticked.png")
        dev.phonebridge.app.Outbox.forgetAll(app)
        dev.phonebridge.app.Timeline.clear()
        bridge.links.value = emptyMap()
        bridge.pcs.value = dev.phonebridge.app.Pcs()
    }

    /** About's three texts, the share question and the six digits of a pairing. */
    @Test
    fun about_texts_share_and_pairing() {
        val dir = dir()
        assumeTrue(dir != null)
        ThemeChoice.look.intValue = 1
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        val bridge = dev.phonebridge.app.Bridge
        val open = androidx.compose.runtime.mutableStateOf(0)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            androidx.compose.runtime.key(open.value) { RelayTheme { Column(Modifier.verticalScroll(androidx.compose.foundation.rememberScrollState())) { dev.phonebridge.app.ui.settings.AboutPage { _, _, _ -> } } } }
        }
        fun settle() = repeat(2) { compose.mainClock.advanceTimeBy(2_000); org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle() }
        for ((i, title) in listOf("What's new", "Help", "Licences").withIndex()) {
            change { open.value = i + 1 }
            settle()
            compose.onAllNodesWithText(title)[0].performClick()
            settle()
            snapScreen("$dir/about-$i.png")
            compose.onAllNodesWithText("Close")[0].performClick()
            settle()
        }
        val peer = uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")
        dev.phonebridge.app.Prefs(app).knownPcs = listOf(peer)
        bridge.pcs.value = dev.phonebridge.app.Pcs(listOf(peer), mapOf("pc" to "Studio PC"), "pc")
        val send = android.content.Intent(app, dev.phonebridge.app.ShareActivity::class.java).setAction(android.content.Intent.ACTION_SEND).setType("text/plain").putExtra(android.content.Intent.EXTRA_TEXT, "See you at eight, bring the long cable")
        val share = org.robolectric.Robolectric.buildActivity(dev.phonebridge.app.ShareActivity::class.java, send).setup()
        settle()
        snapScreen("$dir/share-question.png")
        share.pause().stop().destroy()
        bridge.sas.value = "482913"
        val pairing = org.robolectric.Robolectric.buildActivity(dev.phonebridge.app.MainActivity::class.java).setup()
        settle()
        snapScreen("$dir/pairing-digits.png")
        pairing.pause().stop().destroy()
        bridge.sas.value = null
        bridge.pcs.value = dev.phonebridge.app.Pcs()
    }

    /** With the clock driven by hand, a change is only seen once it is made on the UI thread and announced. */
    private fun change(block: () -> Unit) {
        compose.runOnUiThread {
            block()
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        }
    }
}

@Config(sdk = [34], qualifiers = "w900dp-h412dp-land-xhdpi")
class LandscapeShotTest : ShotTest() {
    override val folder = "/land"
}

@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class LargeTextShotTest : ShotTest() {
    override val textScale = 2f
    override val folder = "/large"
}

/** Tall enough that a whole Settings page is in the picture. */
@Config(sdk = [34], qualifiers = "w412dp-h3200dp-xhdpi")
class LargeTextTallShotTest : ShotTest() {
    override val textScale = 2f
    override val folder = "/large-tall"
}

/** The same for the wide window: what is below the fold is there to be read. */
@Config(sdk = [34], qualifiers = "w900dp-h2000dp-xhdpi")
class LandscapeTallShotTest : ShotTest() {
    override val folder = "/land-tall"
}
