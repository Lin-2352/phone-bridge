package dev.phonebridge.app.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class RevealTest {
    @get:Rule
    val compose = createComposeRule()

    /** Owner, 2026-12-24: rows that a switch brings must open, not jump in. */
    @Test
    fun a_row_that_appears_opens_rather_than_jumps() {
        val shown = mutableStateOf(false)
        compose.mainClock.autoAdvance = false
        compose.setContent { Column(Modifier.testTag("group")) { Reveal(shown.value) { Box(Modifier.size(200.dp)) } } }
        compose.runOnUiThread {
            shown.value = true
            Snapshot.sendApplyNotifications()
        }
        compose.mainClock.advanceTimeBy(64)
        val mid = compose.onNodeWithTag("group").getUnclippedBoundsInRoot().height
        compose.mainClock.advanceTimeBy(3_000)
        val end = compose.onNodeWithTag("group").getUnclippedBoundsInRoot().height
        assertTrue("half way it is shorter: $mid of $end", mid < end)
        assertEquals(200f, end.value, 0.5f)
    }
}
