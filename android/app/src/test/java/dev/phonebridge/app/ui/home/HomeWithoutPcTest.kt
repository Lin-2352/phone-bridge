package dev.phonebridge.app.ui.home

import androidx.compose.ui.test.hasContentDescription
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
import dev.phonebridge.app.ui.TransferItem
import dev.phonebridge.app.ui.TransferState
import dev.phonebridge.app.ui.Transfers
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
        Transfers.items.clear()
    }

    @Test
    fun without_a_pc_the_same_screen_offers_to_pair_one() {
        open(running = true, ready = true)
        // One thing to do, so one button: nothing that looks alive and does nothing.
        for (label in listOf("Send files", "Send clipboard", "Touchpad", "Phone audio")) compose.onAllNodesWithText(label).assertCountEquals(0)
        compose.onNode(hasText("Pair a PC") and hasClickAction()).performClick()
        val app = ApplicationProvider.getApplicationContext<android.app.Application>()
        assertEquals(ScanActivity::class.java.name, shadowOf(app).nextStartedActivity.component?.className)
    }

    /** Until the node has read its pairings nobody knows whether there is a PC, so none is denied or offered. */
    @Test
    fun while_it_starts_nothing_is_said_about_pairing() {
        // One left over from before: it is not moving, so it must not be said to.
        Transfers.items.add(TransferItem(1, 1, "", "Studio PC", "a.mp4", 100, 41, true, TransferState.Running))
        open(running = true, ready = false)
        compose.onNodeWithText("Starting…").assertExists()
        compose.onAllNodesWithText("Pair a PC").assertCountEquals(0)
        compose.onAllNodesWithText("No PC yet").assertCountEquals(0)
    }

    @Test
    fun switched_off_it_offers_to_turn_on_first() {
        open(running = false, ready = false)
        compose.onNode(hasText("Turn on Relay") and hasClickAction()).assertExists()
        for (label in listOf("Pair a PC", "Send files")) compose.onAllNodesWithText(label).assertCountEquals(0)
    }

    /** P10: the button that was tapped stays where it was while Relay starts. */
    @Test
    fun while_it_starts_the_turn_on_button_stays_and_is_disabled() {
        open(running = true, ready = false)
        compose.onNode(hasText("Turn on Relay") and hasClickAction()).assertIsNotEnabled()
    }

    /** P13: a screen reader hears what Stop stops, and the drawing of the link adds nothing to the words. */
    @Test
    fun stop_names_what_it_stops_and_the_drawing_is_silent() {
        Bridge.controlledBy.value = "Desk PC"
        try {
            open(running = true, ready = true)
            compose.onNode(hasContentDescription("Stop. ", substring = true) and hasClickAction()).assertExists()
            compose.onAllNodes(hasContentDescription("Not connected")).assertCountEquals(0)
        } finally {
            Bridge.controlledBy.value = null
        }
    }

    /** Groups of messages stand 8 dp further apart than the messages of one. */
    @Test
    fun groups_of_messages_are_set_apart() {
        val app = ApplicationProvider.getApplicationContext<android.app.Application>()
        dev.phonebridge.app.Timeline.init(app)
        dev.phonebridge.app.Timeline.clear()
        // A fixed noon: minutes before "now" fall on two days just after midnight, and a day's divider widens the gap.
        val now = java.time.LocalDate.now().minusDays(1).atTime(12, 0).atZone(java.time.ZoneId.systemDefault()).toInstant().toEpochMilli()
        fun add(name: String, dir: dev.phonebridge.app.TlDir, ago: Long) =
            dev.phonebridge.app.Timeline.add(dev.phonebridge.app.TlEntry(dev.phonebridge.app.TlKind.File, dir, "Desk PC", now - ago, name, 10))
        add("one.txt", dev.phonebridge.app.TlDir.ToPc, 20 * 60_000L)
        add("two.txt", dev.phonebridge.app.TlDir.ToPc, 19 * 60_000L)
        add("three.txt", dev.phonebridge.app.TlDir.ToPhone, 60_000L)
        try {
            open(running = true, ready = true)
            fun bubble(name: String) = compose.onNode(hasText(name) and hasClickAction()).fetchSemanticsNode().boundsInRoot
            val inside = bubble("two.txt").top - bubble("one.txt").bottom
            val between = bubble("three.txt").top - bubble("two.txt").bottom
            assertEquals(8f * app.resources.displayMetrics.density, between - inside, 1f)
        } finally {
            dev.phonebridge.app.Timeline.clear()
        }
    }
}
