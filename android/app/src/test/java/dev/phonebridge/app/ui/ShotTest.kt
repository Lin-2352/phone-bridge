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
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.relayLight
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.phonebridge.app.ui.home.HomeTab
import org.junit.Assume.assumeTrue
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
class ShotTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun every_tab_in_light_and_dark() {
        val dir = System.getenv("RELAY_SHOTS")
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
                compose.onRoot().captureRoboImage("$dir/${t.name.lowercase()}-$name.png")
            }
        }
    }

    /** The Native look is not meant to change: these are for comparing before and after a redraw. */
    @Test
    @Config(sdk = [30], qualifiers = "w412dp-h900dp-xhdpi")
    fun native_tabs_in_light_and_dark() {
        val dir = System.getenv("RELAY_SHOTS")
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
                compose.onRoot().captureRoboImage("$dir/native-${t.name.lowercase()}-$name.png")
            }
        }
    }

    @Test
    fun transfers_and_every_light() {
        val dir = System.getenv("RELAY_SHOTS")
        assumeTrue(dir != null)
        val choice = ThemeChoice
        choice.look.intValue = 1
        val shown = androidx.compose.runtime.mutableStateOf<Mood?>(null)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            RelayTheme {
                androidx.compose.runtime.CompositionLocalProvider(LocalLit provides true) {
                    val mood = shown.value
                    Box(Modifier.fillMaxSize().relayLight(mood ?: Mood.On, isDark())) {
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
                compose.onRoot().captureRoboImage("$dir/mood-${mood?.name?.lowercase() ?: "transfers"}-$name.png")
            }
        }
    }

    /** With the clock driven by hand, a change is only seen once it is made on the UI thread and announced. */
    private fun change(block: () -> Unit) {
        compose.runOnUiThread {
            block()
            androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        }
    }
}
