package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Home must not have a tile that only answers with a toast: what the PC starts is one list, not four dead ends. */
class HomeStartFromPcTest {
    private val pcStarted = setOf("Screen", "Camera", "PhoneAudio", "PcAudio")

    @Test
    fun no_home_tile_only_shows_a_toast() {
        for (paired in listOf(true, false)) {
            val tiles = quickTiles(running = true, paired = paired)
            assertTrue(tiles.joinToString { it.quick.name }, tiles.none { it.quick.name in pcStarted })
        }
        assertEquals(
            listOf("Phone screen", "Phone as camera", "Phone audio", "PC audio on phone"),
            startFromPcRows().map { it.title },
        )
        for (row in startFromPcRows()) {
            assertTrue(row.condition, row.condition.isNotBlank() && row.condition.length <= 70)
            assertFalse(row.condition.contains("Phone Bridge"))
        }
        assertEquals("Start these from your PC", START_FROM_PC_TITLE)
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val home = File(root, "dev/phonebridge/app/ui/home/HomeTab.kt").readText()
        assertFalse("HomeTab still toasts where the PC starts", home.contains("startsOnPc"))
    }
}
