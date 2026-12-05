package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeCardsTest {
    @Test
    fun grid_is_two_wide_in_order() {
        val tiles = quickTiles(running = true, paired = true)
        assertEquals(listOf(Quick.SendFile, Quick.SendClipboard, Quick.Touchpad, Quick.Pair), tiles.map { it.quick })
        assertEquals(2, tiles.chunked(2).size)
    }

    @Test
    fun everything_works_while_paired_and_running() {
        assertTrue(quickTiles(running = true, paired = true).all { it.enabled })
    }

    @Test
    fun no_pair_tile_while_not_paired_because_the_hero_card_already_has_the_button() {
        val tiles = quickTiles(running = true, paired = false)
        assertTrue(tiles.none { it.quick == Quick.Pair })
        assertTrue(tiles.none { it.enabled })
        assertEquals(3, tiles.size)
    }

    @Test
    fun a_dimmed_tile_says_why() {
        assertEquals("Turn on $APP_NAME first", tileDisabledReason(running = false, paired = true))
        assertEquals("Turn on $APP_NAME first", tileDisabledReason(running = false, paired = false))
        assertEquals("Pair a PC first", tileDisabledReason(running = true, paired = false))
    }
}

class HeroPcTest {
    @Test fun live_name_wins() = assertEquals(HeroPc("Laptop", false), heroPc("Laptop", "Old", running = true, ready = true))
    @Test fun off_shows_stored_name_dimmed() = assertEquals(HeroPc("Laptop", true), heroPc(null, "Laptop", running = false, ready = false))
    @Test fun starting_shows_stored_name_dimmed() = assertEquals(HeroPc("Laptop", true), heroPc(null, "Laptop", running = true, ready = false))
    @Test fun really_unpaired_shows_nothing() = assertEquals(HeroPc(null, false), heroPc(null, "Laptop", running = true, ready = true))
    @Test fun never_paired_shows_nothing() = assertEquals(HeroPc(null, false), heroPc(null, null, running = false, ready = false))
}
