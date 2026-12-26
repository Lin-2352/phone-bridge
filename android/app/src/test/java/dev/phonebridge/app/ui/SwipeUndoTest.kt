package dev.phonebridge.app.ui

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.timeline.Swiped
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class SwipeUndoTest {
    @get:Rule val compose = createComposeRule()

    /** Undo brings back a row under the same key: it must not come back swiped and go again. */
    @Test fun a_swiped_row_that_is_undone_stays() {
        val rows = mutableStateListOf("first", "second")
        var gone = 0
        compose.setContent {
            LazyColumn {
                items(rows, key = { it }) { r ->
                    Swiped(r, { gone++; rows.remove(r) }, Modifier) { Text(r, Modifier.fillMaxWidth().height(60.dp)) }
                }
            }
        }
        compose.onNodeWithText("first").performTouchInput { swipeLeft() }
        compose.waitForIdle()
        assertEquals(1, gone)
        compose.runOnIdle { rows.add(0, "first") }
        compose.waitForIdle()
        assertEquals(1, gone)
        compose.onNodeWithText("first").assertExists()
    }
}
