package dev.phonebridge.app.ui.home

import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** Each problem on Home is one row: what is wrong, and a "Fix" button beside it. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h2400dp-xhdpi")
class NeedRowsTest {
    @get:Rule
    val compose = createComposeRule()

    private fun each_problem_is_one_row(look: Int) {
        ThemeChoice.look.intValue = look
        compose.setContent { RelayTheme { NeedsCard(Need.entries, Modifier) {} } }
        val buttons = compose.onAllNodes(hasText("Fix") and hasClickAction()).fetchSemanticsNodes()
        assertEquals(Need.entries.size, buttons.size)
        for (b in buttons) {
            // The button says which problem it fixes: "Fix. <title>".
            val title = b.config.getOrNull(SemanticsProperties.ContentDescription)!!.single().removePrefix("Fix. ")
            val said = compose.onNode(hasText(title), useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
            val at = b.boundsInRoot
            assertTrue("$title: the button $at stands beside the words $said", at.left >= said.right && at.top < said.bottom + 200 && at.bottom > said.top)
        }
    }

    @Test fun relay_look() = each_problem_is_one_row(1)

    @Test fun native_look() = each_problem_is_one_row(0)
}
