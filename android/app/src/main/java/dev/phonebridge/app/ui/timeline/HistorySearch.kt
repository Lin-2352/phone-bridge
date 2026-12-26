package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.summary

/** History's filters, as on the PC. Audio sessions show only under All. */
enum class HistoryFilter(val label: String, private val kinds: Set<TlKind>) {
    All("All", TlKind.entries.toSet()),
    Files("Files", setOf(TlKind.File, TlKind.ClipImage)),
    Texts("Texts", setOf(TlKind.ClipText)),
    Links("Links", setOf(TlKind.Link)),
    Notifications("Notifications", setOf(TlKind.Notification));

    fun takes(k: TlKind) = k in kinds
}

/** Whether [e] is listed under [filter] with [query] in the search box: its line or the PC's name holds it. */
fun historyMatches(e: TlEntry, filter: HistoryFilter, query: String): Boolean {
    val q = query.trim()
    // What was said is searched whole, not only the part its line shows.
    return filter.takes(e.kind) && (q.isEmpty() || listOfNotNull(summary(e), e.peer, e.said).any { it.contains(q, ignoreCase = true) })
}

fun toggled(selected: Set<String>, key: String): Set<String> = if (key in selected) selected - key else selected + key

/** The selected rows that are still listed. */
fun selectedRows(rows: List<Pair<String, TlEntry>>, selected: Set<String>): List<Pair<String, TlEntry>> = rows.filter { it.first in selected }

/** What a share of [entries] hands over: the files' uris, else the words, else nothing. */
fun shareOf(entries: List<TlEntry>): Pair<List<String>, String?> {
    val files = entries.filter(::isOpenable).mapNotNull { it.uri }
    return files to if (files.isEmpty()) entries.mapNotNull { it.said }.joinToString("\n").ifEmpty { null } else null
}
