package dev.phonebridge.app.ui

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
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.Config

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
    }

    @org.junit.After fun clear() {
        Bridge.pcs.value = Pcs()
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

    @Test fun questions_and_the_pc_list() {
        val icon = dev.phonebridge.app.ui.home.SessionKind.Screen.icon
        sweep(
            listOf(
                "question" to { dev.phonebridge.app.ConsentDialog("Let Desk PC see this screen?", "Until you stop.", icon, {}, {}, {}) },
                "PC list" to { DevicePickerSheet(listOf(PickerRow("a", "Desk PC", "Connected", true, true)), {}, {}) },
            ),
        )
    }

    @Test fun quick_panel_and_scanner() {
        compose.mainClock.autoAdvance = false
        val found = listOf("quick panel" to dev.phonebridge.app.QuickPanelActivity::class.java, "scanner" to dev.phonebridge.app.ScanActivity::class.java).flatMap { (name, activity) ->
            val shown = org.robolectric.Robolectric.buildActivity(activity).setup()
            compose.mainClock.advanceTimeBy(2_000)
            faults(name).also { shown.pause().stop().destroy() }
        }
        assertEquals(emptyList<String>(), found)
    }
}
