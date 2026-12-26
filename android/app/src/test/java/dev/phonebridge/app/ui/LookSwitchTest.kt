package dev.phonebridge.app.ui

import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.foundation.clickable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.LensSource
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class LookSwitchTest {
    @get:Rule
    val compose = createComposeRule()

    /** The Settings tab keeps which of its pages is open: choosing other colours must not send it back to the first. */
    @Test
    fun choosing_the_other_colours_keeps_the_open_page() {
        val lit = mutableStateOf(true)
        compose.setContent {
            Under(lit.value, LensSource(), 64.dp) {
                var page by rememberSaveable { mutableStateOf("list") }
                Text(page, Modifier.clickable { page = "appearance" })
            }
        }
        compose.onNodeWithText("list").performClick()
        for (other in listOf(false, true)) {
            compose.runOnIdle { lit.value = other }
            compose.onNodeWithText("appearance").assertExists()
        }
    }
}
