package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The share sheet's "Change PC" pick survives a rotation (the activity is created again with its saved state). */
class ShareSheetStateTest {
    @Test fun a_pick_made_before_the_rotation_wins_over_the_default() {
        assertEquals("b", sheetChoice(saved = "b", default = "a"))
        assertEquals("a", sheetChoice(saved = null, default = "a"))
        assertEquals(null, sheetChoice(saved = null, default = null))
    }

    /** The activity itself writes the pick into its saved state and reads it back in onCreate. */
    @Test fun the_activity_saves_and_restores_the_pick() {
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val src = File(root, "dev/phonebridge/app/EntryPoints.kt").readText()
        val share = src.substringAfter("class ShareActivity").substringBefore("\n}\n")
        val save = share.substringAfter("override fun onSaveInstanceState", "")
        assertTrue("ShareActivity saves its state", save.isNotEmpty())
        assertTrue("the pick is saved", Regex("""putString\(\s*KEY_CHOSEN_PC\s*,\s*chosenId\s*\)""").containsMatchIn(save))
        assertTrue("the open PC list is saved", Regex("""putBoolean\(\s*KEY_PICKING\s*,\s*picking\s*\)""").containsMatchIn(save))
        assertTrue("onCreate reads the pick back", Regex("""sheetChoice\(\s*savedInstanceState\?\.getString\(KEY_CHOSEN_PC\)""").containsMatchIn(share))
    }
}
