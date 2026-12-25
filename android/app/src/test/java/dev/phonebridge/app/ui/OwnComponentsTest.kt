package dev.phonebridge.app.ui

import androidx.compose.ui.test.hasText
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.junit4.createComposeRule
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Pcs
import org.junit.Before
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.Config
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * COMPONENTS C1.3: every popup on the phone is Relay's own. The stock Material parts may be called only inside
 * the Relay wrapper that restyles them, so an old-style bar or menu cannot come back by accident.
 */
class OwnComponentsTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }

    private val sources: List<File> by lazy {
        root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList().also { assertTrue("no Kotlin sources under $root", it.isNotEmpty()) }
    }

    /** Files (name and line) that call [name]( directly, not as part of a longer name such as RelaySnackbarHost(. */
    private fun callsOf(name: String): List<Pair<File, Int>> {
        val call = Regex("(?<![A-Za-z0-9_])$name\\(")
        return sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                val code = line.substringBefore("//")
                if (call.containsMatchIn(code)) f to i + 1 else null
            }
        }
    }

    private fun onlyInside(name: String, wrapper: String) {
        val calls = callsOf(name)
        assertTrue("$wrapper must itself call $name(", calls.any { it.first.name == wrapper })
        val outside = calls.filter { it.first.name != wrapper }.map { (f, line) -> "${f.path}:$line" }
        assertEquals("stock $name( outside $wrapper", emptyList<String>(), outside)
    }

    @Test fun no_stock_snackbar_host_outside_the_relay_one() = onlyInside("SnackbarHost", "RelaySnackbar.kt")

    @Test fun no_stock_dropdown_menu_outside_the_relay_one() = onlyInside("DropdownMenu", "RelayMenu.kt")

    /** One shape for each thing: the field, the buttons and the chosen one of a row each come from one place. */
    @Test fun one_text_field() = onlyInside("OutlinedTextField", "Blocks.kt")
    @Test fun one_filled_button() = onlyInside("Button", "Blocks.kt")
    @Test fun one_tonal_button() = onlyInside("FilledTonalButton", "Blocks.kt")
    @Test fun one_outlined_button() = onlyInside("OutlinedButton", "Blocks.kt")
    @Test fun one_text_button() = onlyInside("TextButton", "Blocks.kt")
    @Test fun one_segmented_button() = onlyInside("SegmentedButton", "Blocks.kt")

    @Test fun dialog_titles_are_the_title_size() {
        val small = sources.flatMap { f -> f.readLines().mapIndexedNotNull { i, l -> if ("typography.headlineSmall" in l) "${f.name}:${i + 1}" else null } }
        assertEquals(emptyList<String>(), small)
    }

    @Test fun the_quick_panel_has_the_sheets_corners_and_margin() {
        val panel = sources.first { it.name == "Quick.kt" }.readText().substringAfter("private fun Panel()")
        assertTrue(".padding(horizontal = Spacing.lg)" in panel)
        assertTrue(".clip(RoundedCornerShape(Radius.hero))" in panel)
    }

    @Test fun homes_title_has_no_weight_of_its_own() =
        assertTrue("FontWeight.SemiBold" !in sources.first { it.name == "CombinedHome.kt" }.readText())

    /** A row that opens another page, a window or a screen of Android's says so with the arrow; a row that only counts does not. */
    @Test fun rows_that_open_something_have_the_arrow() {
        fun row(title: String): String {
            val (text, at) = sources.firstNotNullOf { f ->
                val t = f.readText()
                Regex("title = [^\\n]*\"" + Regex.escape(title) + "\"").find(t)?.let { t to it.range.first }
            }
            val start = text.lastIndexOf("RelayRow(", at) + "RelayRow".length
            var depth = 0
            val end = (start until text.length).first { i ->
                if (text[i] == '(') depth++ else if (text[i] == ')') depth--
                depth == 0
            }
            return text.substring(start, end)
        }
        val opens = listOf(
            "Pair a new PC", "Apps on your PC", "Save files to", "Your phone's background settings", "Keep running in background",
            "Open the release page", "Open \$APP_NAME control settings", "Start from the PC with nothing to tap", "Rename", "Export logs",
            "Hide the status notification", "Allow clipboard requests from PC", "Touchpad and keyboard",
        )
        assertEquals(emptyList<String>(), opens.filter { "Chevron()" !in row(it) })
        assertTrue("Chevron()" !in row("Log size"))
    }

    @Test fun the_line_under_the_answers_says_what_always_and_never_do() =
        assertTrue("Note(\"“Always” allows it without asking. “Never” refuses it without asking.\")" in sources.first { it.name == "PcPages.kt" }.readText())

    /** C1.3: the phone maker's dialog style never shows; comments count too, so the name cannot creep back in. */
    @Test fun no_platform_alert_dialog() {
        val banned = listOf("android.app." + "AlertDialog", "AlertDialog." + "Builder")
        val kotlinAndJava = root.walkTopDown().filter { it.isFile && it.extension in setOf("kt", "java") }.toList()
        val hits = kotlinAndJava.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line -> if (banned.any { it in line }) "${f.path}:${i + 1}" else null }
        }
        assertEquals("platform dialog in use", emptyList<String>(), hits)
    }

    /** C1.1: a window Relay draws itself shows the look and theme the person chose, so it loads that choice first. */
    @Test fun every_activity_that_draws_loads_the_theme_choice() {
        val activity = Regex("class\\s+\\w+\\s*:\\s*[\\w.]*Activity\\s*\\(")
        val drawing = sources.filter { f -> f.readText().let { activity.containsMatchIn(it) && "RelayTheme {" in it } }
        assertTrue("no activity draws with RelayTheme under $root", drawing.isNotEmpty())
        // Loaded before the window is first drawn: the first setContent (Activity or ComposeView) comes after it.
        val firstDraw = Regex("setContent\\s*[({]")
        val missing = drawing.filter { f ->
            val text = f.readText()
            val load = text.indexOf("ThemeChoice.loadFrom(")
            val draw = firstDraw.find(text)?.range?.first ?: Int.MAX_VALUE
            load < 0 || load > draw
        }.map { it.path }
        assertEquals("draws RelayTheme without ThemeChoice.loadFrom before its first setContent", emptyList<String>(), missing)
    }

    /** A screen that drops a tap made through another app's overlay must first hide those overlays where Android
     *  can (12 and later): otherwise a screen dimmer, which covers everything, makes every button dead. The
     *  popup guard does it for its own window; an activity that filters its taps applies [SecureWindow]. */
    @Test fun every_screen_that_drops_covered_taps_hides_overlays_first() {
        val ui = sources.first { it.name == "Ui.kt" }.readText()
        val guard = ui.substringAfter("fun IgnoreObscuredTouches()").substringBefore("\n}\n")
        assertTrue("IgnoreObscuredTouches hides overlays on its popup window", "setHideOverlayWindows(true)" in guard)
        val filtering = Regex("""override fun dispatchTouchEvent[^\n]*\n?[^\n]*isObscured\(""")
        val missing = sources.filter { f ->
            val t = f.readText()
            // ConsentGuard.kt is the filter itself; MainActivity hides overlays only while the pairing code
            // shows (it cannot hide them for the whole app).
            f.name !in setOf("ConsentGuard.kt", "MainActivity.kt") &&
                filtering.containsMatchIn(t) && "SecureWindow.apply(this)" !in t
        }.map { it.path }
        assertEquals("filters covered taps without hiding overlays", emptyList<String>(), missing)
    }

    /** A screen that guards a question with ConsentGuard also guards its popup's own window (a tap through
     *  another app's overlay, even partly covering it, never answers): ConsentDialog does it, any other
     *  dialog calls IgnoreObscuredTouches(). */
    @Test fun every_guarded_question_drops_overlaid_taps_in_its_popup() {
        val missing = sources.filter { f ->
            val t = f.readText()
            t.contains("ConsentGuard.begin(") && !t.contains("IgnoreObscuredTouches()") &&
                !Regex("""(?<![A-Za-z0-9_])ConsentDialog\(""").containsMatchIn(t)
        }.map { it.path }
        assertEquals(emptyList<String>(), missing)
    }
}

/**
 * Two of basics.tsv's rows for every surface at once: whatever can be tapped has a name a screen reader says, and is at
 * least 48 dp each way to the finger.
 */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class BasicsSweepTest {
    @get:Rule
    val compose = createComposeRule()

    private val peer = uniffi.pb_ffi.PbPeer("pc", "Desk PC", "4f2a 91c0")

    @Before fun paired() {
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        org.robolectric.Shadows.shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        Bridge.pcs.value = Pcs(listOf(peer), mapOf("pc" to "Desk PC"), "pc")
        ThemeChoice.look.intValue = 1
        // Connected, so that Home has its message box and Remote its touchpad.
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.linked.value = "Desk PC"
        Bridge.links.value = mapOf("pc" to dev.phonebridge.app.PcLink(dev.phonebridge.app.LinkState.Connected))
    }

    @org.junit.After fun clear() {
        Bridge.pcs.value = Pcs()
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.linked.value = null
        Bridge.links.value = emptyMap()
        Transfers.items.clear()
        dev.phonebridge.app.Timeline.clear()
    }

    private fun words(n: SemanticsNode): String = listOfNotNull(
        n.config.getOrNull(SemanticsProperties.Text)?.joinToString(),
        n.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString(),
        n.config.getOrNull(SemanticsProperties.EditableText)?.text,
    ).joinToString().ifBlank { n.children.joinToString("") { words(it) } }

    private fun faults(surface: String): List<String> {
        val nodes = compose.onAllNodes(hasClickAction() or SemanticsMatcher.keyIsDefined(SemanticsActions.SetText)).fetchSemanticsNodes()
        assertTrue("nothing to tap on $surface", nodes.isNotEmpty())
        return nodes.flatMap { n ->
            val d = n.layoutInfo.density.density
            val name = words(n)
            val touch = n.touchBoundsInRoot
            // A node cut by the edge of a scrolling page is measured where it is whole.
            val whole = n.boundsInRoot.height >= n.size.height - 1
            listOfNotNull(
                "$surface: a control without a name".takeIf { name.isBlank() },
                "$surface: '$name' is ${(touch.width / d).toInt()} x ${(touch.height / d).toInt()} dp".takeIf { whole && (touch.width / d < 47.5f || touch.height / d < 47.5f) },
            )
        }
    }

    private val scene = mutableStateOf(0)

    private fun sweep(scenes: List<Pair<String, @Composable () -> Unit>>) {
        compose.mainClock.autoAdvance = false
        compose.setContent { key(scene.value) { RelayTheme { Box(Modifier.fillMaxSize()) { scenes[scene.value].second() } } } }
        val found = scenes.indices.flatMap { i ->
            compose.runOnUiThread { scene.value = i }
            repeat(2) { compose.mainClock.advanceTimeBy(2_000); org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle() }
            faults(scenes[i].first)
        }
        assertEquals(emptyList<String>(), found)
    }

    @Test fun tabs_and_transfers() {
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        dev.phonebridge.app.Timeline.init(app)
        dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPhone, "Desk PC", System.currentTimeMillis() - 60_000, "notes.txt", 10))
        Transfers.items.addAll(TransferState.entries.mapIndexed { i, st -> TransferItem(i + 1L, i + 1L, "", "Desk PC", "notes-$i.txt", 100, 50, true, st, asked = true, retry = st == TransferState.Failed) })
        sweep(
            listOf<Pair<String, @Composable () -> Unit>>("Transfers" to { TransfersScreen(onBack = {}) }) +
                Tab.entries.map { t -> t.label to @Composable { RelayNavHost(t, t.ordinal) } },
        )
    }

    @Test fun settings_pages_and_the_pc_page() {
        val pages = listOf<Pair<String, @Composable () -> Unit>>(
            "PCs" to { dev.phonebridge.app.ui.settings.PcsPage {} },
            "PC page" to { dev.phonebridge.app.ui.settings.PcPage(peer) {} },
            "Clipboard" to { dev.phonebridge.app.ui.settings.ClipboardPage { _, _, _ -> } },
            "Files" to { dev.phonebridge.app.ui.settings.FilesPage() },
            "Notifications" to { dev.phonebridge.app.ui.settings.NotificationsPage() },
            "Screen" to { dev.phonebridge.app.ui.settings.ScreenPage() },
            "Camera" to { dev.phonebridge.app.ui.settings.CameraPage {} },
            "Audio" to { dev.phonebridge.app.ui.settings.AudioPage() },
            "Appearance" to { dev.phonebridge.app.ui.settings.AppearancePage() },
            "Security" to { dev.phonebridge.app.ui.settings.SecurityPage() },
            "Background" to { dev.phonebridge.app.ui.settings.BackgroundPage() },
            "About" to { dev.phonebridge.app.ui.settings.AboutPage { _, _, _ -> } },
        )
        sweep(pages.map { (name, page) -> name to @Composable { Column(Modifier.verticalScroll(rememberScrollState())) { page() } } })
    }

    @Test fun history_rows_stand_on_the_lines_of_transfers() {
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        dev.phonebridge.app.Timeline.init(app)
        for (i in 1..2) {
            dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dev.phonebridge.app.TlDir.ToPhone, "Desk PC", System.currentTimeMillis() - i, "file-$i.txt", null))
            Transfers.items.add(TransferItem(i.toLong(), i.toLong(), "", "Desk PC", "file-$i.txt", 100, 100, true, TransferState.Done))
        }
        compose.mainClock.autoAdvance = false
        compose.setContent {
            key(scene.value) { RelayTheme { if (scene.value == 0) TransfersScreen(onBack = {}) else RelayNavHost(Tab.Timeline, Tab.Timeline.ordinal) } }
        }
        fun lines(at: Int): Pair<Float, Float> {
            compose.runOnUiThread { scene.value = at }
            compose.mainClock.advanceTimeBy(2_000)
            val (a, b) = listOf("file-1.txt", "file-2.txt").map { compose.onNode(hasText(it, substring = true), useUnmergedTree = true).fetchSemanticsNode().boundsInRoot }
            return a.left to kotlin.math.abs(b.top - a.top)
        }
        val transfers = lines(0)
        val history = lines(1)
        assertEquals("left edge of the words", transfers.first, history.first, 1f)
        assertEquals("from one row to the next", transfers.second, history.second, 1f)
    }

    @Test fun questions_and_the_pc_list() {
        val icon = dev.phonebridge.app.ui.home.SessionKind.Screen.icon
        sweep(
            listOf(
                "question" to { dev.phonebridge.app.ConsentDialog("Let Desk PC see this screen?", "Until you stop.", icon, {}, {}, {}) },
                "PC list" to { DevicePickerSheet(listOf(PickerRow("a", "Desk PC", "Connected", true, true)), {}, {}) },
            ),
        )
    }

    @Test fun quick_panel_scanner_and_touchpad() {
        compose.mainClock.autoAdvance = false
        val found = listOf("quick panel" to dev.phonebridge.app.QuickPanelActivity::class.java, "scanner" to dev.phonebridge.app.ScanActivity::class.java, "touchpad" to dev.phonebridge.app.TouchpadActivity::class.java).flatMap { (name, activity) ->
            val shown = org.robolectric.Robolectric.buildActivity(activity).setup()
            compose.mainClock.advanceTimeBy(2_000)
            faults(name).also { shown.pause().stop().destroy() }
        }
        assertEquals(emptyList<String>(), found)
    }
}
