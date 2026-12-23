package dev.phonebridge.app.ui.home

import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.runBlocking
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
class FollowNewestTest {
    @get:Rule
    val compose = createComposeRule()

    private val rows = mutableStateOf((1..40).toList())
    private val list = LazyListState()

    private fun show() {
        compose.setContent {
            // Handed down, as on Home: the list learns of a new row when its parent is composed again.
            val now = rows.value
            FollowNewest(list, listOf(now.first()))
            LazyColumn(Modifier.height(200.dp), list, reverseLayout = true) { items(now, key = { it }) { Text("row $it", Modifier.height(40.dp)) } }
        }
        compose.waitForIdle()
    }

    private fun newest() = compose.runOnIdle { rows.value[list.firstVisibleItemIndex] }

    @Test
    fun at_the_newest_line_a_new_one_is_followed() {
        show()
        compose.runOnIdle { rows.value = listOf(-1, 0) + rows.value }
        assertEquals(-1, newest())
    }

    @Test
    fun further_up_the_reader_is_left_alone() {
        show()
        compose.runOnIdle { runBlocking { list.scrollToItem(10) } }
        val reading = newest()
        compose.runOnIdle { rows.value = listOf(0) + rows.value }
        assertEquals(reading, newest())
    }
}
