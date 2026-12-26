package dev.phonebridge.app.ui

import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.ui.timeline.selectedRows
import dev.phonebridge.app.ui.timeline.shareOf
import dev.phonebridge.app.ui.timeline.toggled
import org.junit.Assert.assertEquals
import org.junit.Test

class HistorySelectTest {
    private fun file(uri: String?) = TlEntry(TlKind.File, TlDir.ToPhone, "Desk PC", 1L, name = "a.txt", uri = uri)
    private val text = TlEntry(TlKind.ClipText, TlDir.ToPc, "Desk PC", 2L, said = "hello")

    @Test fun a_long_press_or_tap_adds_and_takes_away() {
        assertEquals(setOf("a"), toggled(emptySet(), "a"))
        assertEquals(setOf("a", "b"), toggled(setOf("a"), "b"))
        assertEquals(emptySet<String>(), toggled(setOf("a"), "a"))
    }

    @Test fun a_row_that_is_gone_is_no_longer_selected() {
        val rows = listOf("a" to text, "b" to file(null))
        assertEquals(listOf("b" to rows[1].second), selectedRows(rows, setOf("b", "gone")))
    }

    @Test fun files_are_shared_before_words_and_only_what_can_leave() {
        assertEquals(listOf("content://x/1") to null, shareOf(listOf(file("content://x/1"), file("file:///y"), text)))
        assertEquals(emptyList<String>() to "hello", shareOf(listOf(text, file(null))))
        assertEquals(emptyList<String>() to null, shareOf(listOf(file(null))))
    }
}
