package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Home must not have a tile that only answers with a toast; what can be started on the PC is the row (StartRowTest). */
class HomeStartFromPcTest {
    private val pcStarted = setOf("Screen", "Camera", "PhoneAudio", "PcAudio")

    @Test
    fun no_home_tile_only_shows_a_toast() {
        for (paired in listOf(true, false)) {
            val tiles = quickTiles(running = true, paired = paired)
            assertTrue(tiles.joinToString { it.quick.name }, tiles.none { it.quick.name in pcStarted })
        }
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val home = File(root, "dev/phonebridge/app/ui/home/HomeTab.kt").readText()
        assertFalse("HomeTab still toasts where the PC starts", home.contains("startsOnPc"))
    }
}
