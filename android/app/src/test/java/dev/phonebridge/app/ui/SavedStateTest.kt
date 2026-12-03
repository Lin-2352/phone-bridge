package dev.phonebridge.app.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * AND-11: a dialog that is open, or text being typed, survives rotation. State that names what a dialog is about
 * (a PC, an entry) or holds typed text lives in rememberSaveable, as ids and strings; plain remember loses it
 * when the activity is recreated.
 */
class SavedStateTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }

    /** Plain remember (not rememberSaveable) holding a dialog subject, typed text or a confirm flag. */
    private val lost = listOf(
        Regex("""\bremember(\([^)]*\))?\s*\{\s*mutableStateOf<[^>]*\?>\(null\)"""),
        Regex("""\bremember(\([^)]*\))?\s*\{\s*mutableStateOf\(""\)"""),
        Regex("""\bvar\s+(confirm\w*|text|query|code)\s+by\s+remember\b(?!Saveable)"""),
    )

    @Test fun dialog_state_survives_recreation() {
        val files = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        assertTrue("no sources under $root", files.size > 50)
        val hits = files.flatMap { f ->
            f.readText().replace("\r\n", "\n").lines().mapIndexedNotNull { i, line ->
                val code = line.substringBefore("//")
                if (lost.any { it.containsMatchIn(code) }) "${f.name}:${i + 1}: ${code.trim()}" else null
            }
        }
        assertEquals("dialog or text state lost on rotation", emptyList<String>(), hits)
        // The scan sees the saved form, so it is not passing by matching nothing.
        val saved = files.sumOf { f -> Regex("""rememberSaveable""").findAll(f.readText()).count() }
        assertTrue("no rememberSaveable seen", saved > 5)
    }
}
