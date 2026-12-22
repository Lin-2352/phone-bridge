package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ProcessTextTest {
    @Test
    fun selected_text_is_sent_as_it_is() {
        assertEquals("hello world", selectedTextToSend("hello world"))
    }

    @Test
    fun nothing_or_blank_selected_sends_nothing() {
        assertNull(selectedTextToSend(null))
        assertNull(selectedTextToSend(""))
        assertNull(selectedTextToSend("   \n"))
    }

    @Test
    fun very_long_text_is_never_cut() {
        val long = "a".repeat(CLIP_TEXT_MAX + 500)
        assertEquals(long, selectedTextToSend(long))
    }
}
