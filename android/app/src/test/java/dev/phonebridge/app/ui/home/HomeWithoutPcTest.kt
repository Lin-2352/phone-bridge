package dev.phonebridge.app.ui.home

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.ui.RelayNavHost
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.Tab
import dev.phonebridge.app.ui.ThemeChoice
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** Relay's Home is one screen: without a PC it keeps its layout and offers to pair one. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class HomeWithoutPcTest {
    @get:Rule
    val compose = createComposeRule()

    private fun open(running: Boolean, ready: Boolean) {
        ThemeChoice.look.intValue = 1
        Bridge.linked.value = null
        Bridge.running.value = running
        Bridge.nodeReady.value = ready
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(Tab.Home) } }
        compose.mainClock.advanceTimeBy(1_000)
    }

    @After
    fun reset() {
        ThemeChoice.look.intValue = 0
        Bridge.running.value = false
        Bridge.nodeReady.value = false
    }

    @Test
    fun without_a_pc_the_same_screen_offers_to_pair_one() {
        open(running = true, ready = true)
        for (label in listOf("Send files", "Send clipboard", "Touchpad")) compose.onNodeWithText(label).assertIsNotEnabled()
        compose.onNode(hasText("Pair a PC") and hasClickAction()).performClick()
        val app = ApplicationProvider.getApplicationContext<android.app.Application>()
        assertEquals(ScanActivity::class.java.name, shadowOf(app).nextStartedActivity.component?.className)
    }

    /** Until the node has read its pairings nobody knows whether there is a PC, so none is denied or offered. */
    @Test
    fun while_it_starts_nothing_is_said_about_pairing() {
        open(running = true, ready = false)
        compose.onNodeWithText("Starting…").assertExists()
        compose.onAllNodesWithText("Pair a PC").assertCountEquals(0)
        compose.onAllNodesWithText("No PC yet").assertCountEquals(0)
    }

    @Test
    fun switched_off_it_offers_to_turn_on_first() {
        open(running = false, ready = false)
        compose.onNode(hasText("Turn on") and hasClickAction()).assertExists()
        compose.onAllNodesWithText("Pair a PC").assertCountEquals(0)
    }
}
