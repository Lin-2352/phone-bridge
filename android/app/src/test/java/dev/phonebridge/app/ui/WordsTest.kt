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

    /** Every string literal a person can read: main sources, outside comments and log lines. */
    private fun onScreenLiterals(): List<Pair<String, String>> {
        val files = root.walkTopDown().filter { it.isFile && it.extension == "kt" && !it.path.contains("uniffi") }.toList()
        assertTrue("no sources under $root", files.size > 50)
        return files.flatMap { f ->
            f.readText().replace("\r\n", "\n").lines().flatMapIndexed { i, line ->
                val t = line.trim()
                // Comments are for people reading the code, not the app; logs are for the person fixing it.
                if (t.startsWith("*") || t.startsWith("/*") || t.startsWith("//")) return@flatMapIndexed emptyList()
                if (Regex("""\b(Log\.[a-z]|AppLog\.event\()""").containsMatchIn(line)) return@flatMapIndexed emptyList()
                val code = line.substringBefore(" // ")
                literal.findAll(code)
                    // A literal matched against what the transport said (`"could not be reached" in r`) is not shown.
                    .filterNot { code.substring(it.range.last + 1).trimStart().startsWith("in ") }
                    .map { "${f.name}:${i + 1}" to it.value }.toList()
            }
        }
    }

    @Test fun no_timeline_on_screen() {
        val hits = onScreenLiterals().filter { Regex("""\bTimeline\b""").containsMatchIn(it.second) }
        assertEquals("\"Timeline\" shown to a person (say History)", emptyList<Pair<String, String>>(), hits)
    }

    /**
     * C9.2, C9.4, C9.7 (BOTH-2, phone side): one word for one thing. Each banned form below was found in the app (or,
     * for the guards, on the PC) before it was replaced; the glossary word is in the message.
     */
    @Test fun only_glossary_words_on_screen() {
        val banned = listOf(
            // C9.7: "Couldn't", in any position of a message.
            Regex("""\b[Cc]ould not\b""") to "Couldn't",
            // C9.4: nothing paired. Found: "Not paired yet" (status, Home), "No PC paired yet" (Settings),
            // "Not paired" (PC list, link badge), "Pair Relay with your PC first" (share sheet, send, clip),
            // "Pair your PC first" (Remote), "Pair with your PC first" (touchpad). "No device paired": the PC's.
            Regex("""Not paired yet|No PC paired yet|"Not paired"|No device paired""") to "No PC paired",
            Regex("""Pair \${'$'}APP_NAME with your PC first|Pair your PC first|Pair with your PC first""") to "No PC paired / Pair a PC",
            // C9.2: consent answers are Deny / Allow once / Always allow. None of these is in the phone today; the
            // PC had "Don't allow" (ui.rs:1581). Guards, so none comes back.
            Regex("""Don['’]t allow|Allow always|Allow this time|Only this time|Just once""") to "Deny / Allow once / Always allow",
            // C9 pairing: the PC's control is "Pair a phone" (it said "Pair device"); hints that name it say that.
            Regex("""Pair new device|Pair device|Pair a new device""") to "Pair a phone (the PC's control)",
        )
        val hits = onScreenLiterals().flatMap { (at, s) ->
            banned.filter { (re, _) -> re.containsMatchIn(s) }.map { (_, say) -> "$at: $s (say $say)" }
        }
        assertEquals("words outside the glossary (COMPONENTS C9)", emptyList<String>(), hits)
    }

    /** C8.1 (AND-9): sizes are worded by `sizeText` only; no other literal formats a byte count. */
    @Test fun one_size_format() {
        val unit = Regex("""(%[-\d.]*[dfs]|\}|\$[A-Za-z_]\w*)\s?(B|KB|MB|GB)\b|^" (KB|MB|GB)\b""")
        val hits = onScreenLiterals().filter { (at, s) -> !at.startsWith("SizeText.kt:") && unit.containsMatchIn(s) }
        assertEquals("a size formatted outside sizeText", emptyList<Pair<String, String>>(), hits)
    }
}
