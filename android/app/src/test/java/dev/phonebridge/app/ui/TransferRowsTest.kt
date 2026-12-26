package dev.phonebridge.app.ui

import android.os.SystemClock
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import org.junit.After
import org.junit.Assert.assertNotEquals
import org.junit.Rule
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowSystemClock
import org.junit.Assert.assertEquals
import org.junit.Test

class TransferRowsTest {
    private fun item(id: Long, state: TransferState, done: Long = 0, size: Long = 10) = TransferItem(
        id = id,
        transfer = id,
        peerId = "p",
        peerName = "Pixel",
        name = "file$id.bin",
        size = size,
        done = done,
        outgoing = true,
        state = state,
    )

    @Test
    fun running_before_waiting_before_finished() {
        val rows = transferRows(
            listOf(
                item(1, TransferState.Done),
                item(2, TransferState.Waiting),
                item(3, TransferState.Running, done = 5),
                item(4, TransferState.Failed),
            ),
        )
        // Running, then waiting; then everything finished, newest first.
        assertEquals(listOf(3L, 2L, 4L, 1L), rows.map { it.id })
    }

    @Test
    fun a_row_says_what_happened_in_plain_words() {
        fun said(state: TransferState, outgoing: Boolean) = transferRow(item(1, state, size = 148_000_000).copy(outgoing = outgoing), 0).status
        assertEquals("Sent to Pixel · 148 MB", said(TransferState.Done, true))
        assertEquals("Received from Pixel · 148 MB", said(TransferState.Done, false))
        assertEquals("Cancelled", said(TransferState.Cancelled, true))
        assertEquals("Did not arrive on Pixel", said(TransferState.Failed, true))
        assertEquals("Did not arrive on this phone", said(TransferState.Failed, false))
        assertEquals("33%", transferRow(item(1, TransferState.Running, done = 1, size = 3), 0).status)
        assertEquals("an empty file", "0%", transferRow(item(1, TransferState.Running, size = 0), 0).status)
    }

    @Test
    fun late_progress_does_not_wake_a_paused_row_and_it_sorts_before_the_finished() {
        val paused = listOf(item(1, TransferState.Paused, done = 4), item(2, TransferState.Done))
        val after = applyTransferSignal(paused, TransferSignal.Progress(1, "p", "Pixel", "file1.bin", 8, 10, incoming = false, at = 5))
        assertEquals(paused, after)
        assertEquals(listOf(1L, 2L), transferRows(after).map { it.id })
        assertEquals("Paused · 40%", transferRow(paused[0], 0).status)
    }

    /** P7: the list is this run's only, so an empty one must not say nothing was ever sent. */
    @Test
    fun empty_list_text() {
        assertEquals("Nothing on its way. Finished files are in History", emptyTransfersText())
    }
}

/** P6: a file that stalls still has its speed and time left counted on. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class TransferClockTest {
    @get:Rule
    val compose = createComposeRule()

    @After
    fun forget() = Transfers.items.clear()

    @Test
    fun the_time_left_moves_on_without_progress() {
        ShadowSystemClock.advanceBy(java.time.Duration.ofSeconds(100))
        Transfers.items.add(
            TransferItem(1, 1, "p", "Pixel 8", "a.mp4", 10_000_000, 2_000_000, true, TransferState.Running, startedAt = SystemClock.elapsedRealtime() - 2_000),
        )
        compose.mainClock.autoAdvance = false
        compose.setContent { RelayTheme { TransfersScreen {} } }
        compose.mainClock.advanceTimeBy(100)
        fun status() = compose.onNode(hasText("left", substring = true), useUnmergedTree = true).fetchSemanticsNode().config[SemanticsProperties.Text].joinToString()
        val before = status()
        ShadowSystemClock.advanceBy(java.time.Duration.ofSeconds(10))
        compose.mainClock.advanceTimeBy(1_500)
        assertNotEquals(before, status())
    }
}
