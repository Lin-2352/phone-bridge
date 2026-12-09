package dev.phonebridge.app.ui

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
            tab.value = t
            for ((mode, name) in listOf(1 to "light", 2 to "dark")) {
                choice.mode.intValue = mode
                compose.mainClock.advanceTimeBy(2_000)
                compose.onRoot().captureRoboImage("$dir/${t.name.lowercase()}-$name.png")
            }
        }
    }
}
