package dev.phonebridge.app.ui

import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.ClearOfBars
import dev.phonebridge.app.ui.components.UnderBar
import dev.phonebridge.app.ui.components.underBar
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Where a page's rows end over the floating bar, at rest and while the keyboard comes up. */
class UnderBarTest {
    private val nav = 24.dp
    private val tabs = 64.dp
    private val dock = 64.dp

    @Test
    fun the_last_row_stands_clear_of_the_whole_bar() {
        // The gesture area, the bar with its 8 dp gap below, and 8 dp of air above it.
        assertEquals(nav + 8.dp + tabs + dock + 8.dp, underBar(nav, 0.dp, tabs, dock).all)
        assertEquals(nav + 8.dp + tabs + 8.dp, underBar(nav, 0.dp, tabs, 0.dp).all)
    }

    @Test
    fun nothing_shows_beside_the_bars_round_corners() {
        assertEquals("up to where its sides are straight", nav + 8.dp + 28.dp, underBar(nav, 0.dp, tabs, dock).foot)
    }

    @Test
    fun the_message_box_waits_for_the_keyboard_and_then_rides_on_it() {
        val rest = underBar(nav, 0.dp, tabs, dock).all
        for (up in listOf(1, 20, 40, 64)) assertEquals("the keyboard is still behind the tabs", rest, underBar(nav, nav + up.dp, tabs, dock).all)
        assertEquals(300.dp + 8.dp + dock + 8.dp, underBar(nav, 300.dp, tabs, dock).all)
    }

    @Test
    fun without_a_message_box_the_keyboard_is_the_edge() = assertEquals(UnderBar(foot = 300.dp), underBar(nav, 300.dp, tabs, 0.dp))

    @Test
    fun what_is_brought_into_view_stands_clear_of_the_head_and_the_bar() {
        val clear = ClearOfBars(fade = 24f, room = 100f)
        assertEquals("it stands free already", 0f, clear.calculateScrollDistance(200f, 50f, 800f))
        assertEquals("its foot is 40 below the bar's top", 40f, clear.calculateScrollDistance(690f, 50f, 800f))
        assertEquals("its top is 14 inside the fade", -14f, clear.calculateScrollDistance(10f, 50f, 800f))
    }

    @Test
    fun the_foot_never_passes_the_bar() {
        for (k in 0..400 step 5) for (d in listOf(0.dp, dock)) {
            val u = underBar(nav, k.dp, tabs, d)
            assertTrue("$k $d $u", u.room >= 0.dp && u.foot >= maxOf(nav, k.dp).coerceAtMost(u.all))
        }
    }
}
