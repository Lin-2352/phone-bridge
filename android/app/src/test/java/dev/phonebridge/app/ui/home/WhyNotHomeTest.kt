package dev.phonebridge.app.ui.home

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.PcLink
import dev.phonebridge.app.Pcs
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.ui.RelayNavHost
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.Tab
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode
import uniffi.pb_ffi.PbPeer

/** With history on Home the question is on the screen, not below it, and a tap answers it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class WhyNotHomeTest {
    @get:Rule
    val compose = createComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    @Before fun a_pc_that_is_away_with_history() {
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.linked.value = "Studio PC"
        Bridge.pcs.value = Pcs(listOf(PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        Bridge.links.value = mapOf("pc" to PcLink(LinkState.Away))
        Prefs(app).notifyToPc = false
        Timeline.init(app)
        Timeline.clear()
        repeat(12) { Timeline.add(TlEntry(TlKind.File, TlDir.ToPc, "Studio PC", System.currentTimeMillis() - 60_000L * it, "IMG_$it.jpg", 2_100_000)) }
    }

    @After fun gone() {
        Bridge.links.value = emptyMap()
        Bridge.pcs.value = Pcs()
        Bridge.linked.value = null
        Timeline.clear()
    }

    @Test fun the_question_is_in_sight_and_a_tap_answers_it() {
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(Tab.Home) } }
        fun there() = compose.onAllNodes(androidx.compose.ui.test.hasText("Why am I not connected?")).fetchSemanticsNodes().isNotEmpty()
        // What Home asks is read off the drawing thread.
        repeat(20) { if (!there()) Thread.sleep(100); compose.mainClock.advanceTimeBy(1_000) }
        repeat(3) { compose.mainClock.advanceTimeBy(1_000) }
        compose.onNodeWithText("Why am I not connected?").assertIsDisplayed().performClick()
        compose.mainClock.autoAdvance = true
        compose.waitForIdle()
        repeat(3) { compose.mainClock.advanceTimeBy(1_000) }
        compose.onNodeWithText("Studio PC is off, asleep, on another network or not running Relay.").assertExists()
        // The head has one of its own; the second is the answer's button.
        compose.onAllNodes(androidx.compose.ui.test.hasText("Try again")).assertCountEquals(2)
    }
}
