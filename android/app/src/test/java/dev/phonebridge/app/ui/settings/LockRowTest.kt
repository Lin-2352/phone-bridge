package dev.phonebridge.app.ui.settings

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ui.RelayTheme
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbNode

/** "Lock PC" is offered only for a PC that lists it, and says "locked" only when the PC did. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class LockRowTest {
    @get:Rule
    val compose = createComposeRule()

    private var lists = true
    private var answer: String? = null
    private var asked = 0

    private fun show() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peerSupports(peerId: String, capability: String) = lists && capability == "lock-pc"
            override suspend fun lockPc(peerId: String) {
                asked++
                answer?.let { throw PbException.Failed(it) }
            }
        }
        compose.setContent { RelayTheme { LockRow("a".repeat(64), "Studio") } }
    }

    @After fun off() {
        Bridge.node = null
    }

    private fun count(text: String) = compose.onAllNodesWithText(text, substring = true, useUnmergedTree = true)
    private fun says(text: String) = compose.waitUntil(5_000) { count(text).fetchSemanticsNodes().isNotEmpty() }

    @Test fun a_pc_that_does_not_list_it_has_no_row() {
        lists = false
        show()
        count("Lock PC").assertCountEquals(0)
    }

    @Test fun locked_is_said_only_after_the_pc_did_it() {
        show()
        count("Studio locked").assertCountEquals(0)
        compose.onNodeWithText("Lock PC").performClick()
        says("Studio locked")
    }

    @Test fun a_refusal_has_its_own_sentence() {
        answer = "the other device declined"
        show()
        compose.onNodeWithText("Lock PC").performClick()
        says("Studio does not allow this. Turn it on in Relay on that PC")
        count("Studio locked").assertCountEquals(0)
    }

    @Test fun a_pc_out_of_reach_is_said_so() {
        answer = "could not be reached"
        show()
        compose.onNodeWithText("Lock PC").performClick()
        says("Couldn't reach Studio")
    }
}
