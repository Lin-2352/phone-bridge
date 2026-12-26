package dev.phonebridge.app.ui

import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.ui.timeline.HistoryFilter
import dev.phonebridge.app.ui.timeline.historyMatches
import org.junit.Assert.assertEquals
import org.junit.Test

class HistorySearchTest {
    private fun e(kind: TlKind, name: String? = null, said: String? = null, app: String? = null) =
        TlEntry(kind, TlDir.ToPc, "Desk PC", 1L, name = name, said = said, app = app)

    private val all = listOf(
        e(TlKind.File, name = "Holiday.jpg"),
        e(TlKind.ClipImage),
        e(TlKind.ClipText, said = "milk and bread"),
        e(TlKind.Link),
        e(TlKind.Notification, app = "Mail"),
        e(TlKind.Audio, name = "PC audio on the phone"),
    )

    private fun found(f: HistoryFilter, q: String = "") = all.filter { historyMatches(it, f, q) }.map { it.kind }

    @Test fun the_five_filters_are_the_pcs() {
        assertEquals(listOf("All", "Files", "Texts", "Links", "Notifications"), HistoryFilter.entries.map { it.label })
        assertEquals(all.map { it.kind }, found(HistoryFilter.All))
        assertEquals(listOf(TlKind.File, TlKind.ClipImage), found(HistoryFilter.Files))
        assertEquals(listOf(TlKind.ClipText), found(HistoryFilter.Texts))
        assertEquals(listOf(TlKind.Link), found(HistoryFilter.Links))
        assertEquals(listOf(TlKind.Notification), found(HistoryFilter.Notifications))
    }

    @Test fun filter_and_search_narrow_together() {
        assertEquals(listOf(TlKind.File), found(HistoryFilter.All, " holiday "))
        assertEquals(listOf(TlKind.ClipText), found(HistoryFilter.Texts, "BREAD"))
        assertEquals(listOf(TlKind.Notification), found(HistoryFilter.All, "mail"))
        assertEquals(emptyList<TlKind>(), found(HistoryFilter.Links, "holiday"))
        assertEquals(all.size, found(HistoryFilter.All, "desk").size)
    }
}
