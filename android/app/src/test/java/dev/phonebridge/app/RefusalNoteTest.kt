package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

class RefusalNoteTest {
    @Test
    fun an_automatic_refusal_is_said_once_until_a_copy_is_taken() {
        val note = RefusalNote()
        val said = listOf(true, true, true, false, true, true).map { note.say(refused = it) }
        assertEquals(listOf(true, false, false, false, true, false), said)
    }
}
