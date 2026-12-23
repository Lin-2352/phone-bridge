package dev.phonebridge.app.ui.settings

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.RelayTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowSettings

/** Coming back from Android's "Display over other apps" page, the row that sent you there says what you did. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class OverlayRowTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun the_row_reads_the_permission_again_on_return() {
        ShadowSettings.setCanDrawOverlays(false)
        val resumed = mutableIntStateOf(0)
        compose.setContent {
            CompositionLocalProvider(LocalResumeCount provides resumed.intValue) { RelayTheme { AudioToPc() } }
        }
        // Whatever the capture permission reads, this is how the row starts while the other one is missing.
        fun asks() = compose.onAllNodesWithText("Tap to allow Display over other apps", substring = true, useUnmergedTree = true)
        asks().assertCountEquals(1)
        ShadowSettings.setCanDrawOverlays(true)
        compose.runOnUiThread { resumed.intValue++ }
        compose.waitForIdle()
        asks().assertCountEquals(0)
    }
}
