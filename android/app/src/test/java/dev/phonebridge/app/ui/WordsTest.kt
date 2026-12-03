package dev.phonebridge.app.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * COMPONENTS C9.1, ruling R11.4: the record of what passed between the devices is called History wherever a person
 * reads it. Code names, routes and file names ("timeline", Destination.Timeline, Timeline.kt) stay; no string a
 * person can read says "Timeline".
 */
class WordsTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
    private val literal = Regex(""""(?:[^"\\\n]|\\.)*"""")

    @Test fun no_timeline_on_screen() {
        val files = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        assertTrue("no sources under $root", files.size > 50)
        val hits = files.flatMap { f ->
            f.readText().replace("\r\n", "\n").lines().mapIndexedNotNull { i, line ->
                val t = line.trim()
                // Comments are for people reading the code, not the app.
                if (t.startsWith("*") || t.startsWith("/*") || t.startsWith("//")) return@mapIndexedNotNull null
                val code = line.substringBefore(" // ")
                val words = literal.findAll(code).map { it.value }.filter { Regex("""\bTimeline\b""").containsMatchIn(it) }.toList()
                if (words.isEmpty()) null else "${f.name}:${i + 1}: ${words.joinToString()}"
            }
        }
        assertEquals("\"Timeline\" shown to a person (say History)", emptyList<String>(), hits)
    }
}
