package dev.phonebridge.app.ui.home

import android.content.ClipboardManager
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Texts
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.clipTextEntry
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

/** A message on Home: hidden behind the eye, then shown with Show more and a Copy that says it worked. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class MessageTextTest {
    @get:Rule
    val compose = createComposeRule()

    private val asking = Texts.ask
    private val text = (1..8).joinToString("\n") { "line $it" }

    @After
    fun reset() {
        Texts.ask = asking
        Texts.forget()
        Timeline.clear()
        ThemeChoice.look.intValue = 0
    }

    private fun step(ms: Long = 1_000) {
        shadowOf(android.os.Looper.getMainLooper()).idle()
        // State written outside drawing reaches the screen through a notifier shared by every test in the run.
        androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
        compose.mainClock.advanceTimeBy(ms)
    }

    /** What a tap changes is drawn some frames later, not in one fixed step. Gives up after 1 s of screen time. */
    private fun stepUntil(there: Boolean, label: String) {
        var tries = 0
        while (tries++ < 10 && compose.onAllNodesWithText(label, substring = true).fetchSemanticsNodes().isNotEmpty() != there) step(100)
    }

    @Test
    fun the_eye_opens_a_message_that_folds_and_copies() {
        // The history is the process's: rows other tests left would make the list scroll.
        Timeline.clear()
        var asked = 0
        Texts.ask = { _, go -> asked++; go() }
        ThemeChoice.look.intValue = 1
        Timeline.add(clipTextEntry("Desk PC", text).copy(said = text))
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { RelayNavHost(Tab.Home) } }
        step()
        compose.onNodeWithText("Text, ${text.length} characters").assertExists()
        compose.onAllNodesWithText("Copy").assertCountEquals(0)
        compose.onAllNodesWithText(text).assertCountEquals(0)

        compose.onNodeWithContentDescription("Show text").performClick()
        step()
        assertEquals(1, asked)
        stepUntil(true, text)
        compose.onNodeWithText(text, substring = true).assertExists()
        compose.onNodeWithText("Show more").performClick()
        step()
        stepUntil(true, "Show less")
        compose.onNodeWithText("Show less").assertExists()

        compose.onNodeWithText("Copy").performClick()
        stepUntil(true, "Copied")
        compose.onNodeWithText("Copied").assertExists()
        val clipboard = ApplicationProvider.getApplicationContext<android.app.Application>().getSystemService(ClipboardManager::class.java)
        assertEquals(text, clipboard.primaryClip!!.getItemAt(0).text.toString())
        step(1_600)
        stepUntil(false, "Copied")
        compose.onAllNodesWithText("Copied").assertCountEquals(0)

        Texts.hide()
        step()
        stepUntil(false, "Copy")
        compose.onAllNodesWithText("Copy").assertCountEquals(0)
        compose.onAllNodesWithContentDescription("Show text").assertCountEquals(1)
    }
}
