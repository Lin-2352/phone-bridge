package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Relay's information notes remove themselves only when the owner asks for it, after the time he picks. */
class InfoNoteTest {
    @Test
    fun off_never_times_out() {
        assertNull(infoTimeoutMs(false, 30, NoteUnit.Seconds))
    }

    @Test
    fun seconds_and_minutes_become_milliseconds() {
        assertEquals(30_000L, infoTimeoutMs(true, 30, NoteUnit.Seconds))
        assertEquals(300_000L, infoTimeoutMs(true, 5, NoteUnit.Minutes))
    }

    @Test
    fun the_time_stays_between_10_seconds_and_60_minutes() {
        assertEquals(10_000L, infoTimeoutMs(true, 0, NoteUnit.Seconds))
        assertEquals(10_000L, infoTimeoutMs(true, -4, NoteUnit.Minutes))
        assertEquals(3_600_000L, infoTimeoutMs(true, 999_999, NoteUnit.Minutes))
        assertEquals(3_600_000L, infoTimeoutMs(true, Int.MAX_VALUE, NoteUnit.Seconds))
    }

    @Test
    fun typed_amounts_keep_digits_only() {
        assertEquals(45, noteAmount("45", 30))
        assertEquals(45, noteAmount(" 45 s", 30))
        assertEquals(30, noteAmount("", 30))
        assertEquals(30, noteAmount("abc", 30))
        assertEquals(30, noteAmount("99999999999999999999", 30))
    }

    @Test
    fun the_time_in_effect_is_said_in_words() {
        assertEquals("10 seconds", noteTimeText(10_000L))
        assertEquals("1 minute", noteTimeText(60_000L))
        assertEquals("90 seconds", noteTimeText(90_000L))
        assertEquals("60 minutes", noteTimeText(3_600_000L))
    }

    @Test
    fun the_switch_is_found_by_search() {
        assertTrue(searchSettings("automatically").any { it.group == Group.Notifications })
    }

    private fun source(name: String) =
        File("src/main/java/dev/phonebridge/app/$name").readText()

    /** Every information note goes through [infoNote], so each one expands and obeys the switch. */
    @Test
    fun information_notes_go_through_one_helper() {
        for ((file, functions) in mapOf(
            "PbService.kt" to listOf("fun notifyFile(", "fun notifyLink(", "fun notifyClip(", "fun notifySimple("),
            "EntryPoints.kt" to listOf("fun notifyInfo("),
            "AudioShare.kt" to listOf("fun notice("),
            "ActionSend.kt" to listOf("fun postTap("),
        )) {
            val text = source(file)
            for (f in functions) {
                val start = text.indexOf(f)
                assertTrue("$f is gone from $file", start >= 0)
                val body = text.substring(start, text.indexOf(".build()", start))
                assertTrue("$f in $file does not use infoNote", body.contains("infoNote("))
            }
        }
    }
}
