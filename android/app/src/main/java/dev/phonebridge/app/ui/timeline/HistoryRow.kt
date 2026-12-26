package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.ui.components.bigText
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.text.format.DateFormat
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.background
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.paneCorner
import dev.phonebridge.app.Radius
import dev.phonebridge.app.RelayDialog
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.fileState
import dev.phonebridge.app.summary
import dev.phonebridge.app.ui.components.IconBadge
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.RelayTint
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.components.tintColor
import java.time.Instant
import java.time.ZoneId
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The part of a row's key that names its entry; [keyedEntries] adds "#n" so repeats stay unique. */
internal fun entryBase(e: TlEntry) = "${e.at}|${e.kind}|${e.dir}|${e.peer}|${e.name ?: e.app}"

/**
 * Each entry with a key that is unique in the list and survives new entries at the top: the key of a list row,
 * and what an open Details remembers across rotation. History's days use the same keys.
 */
fun keyedEntries(entries: List<TlEntry>): List<Pair<String, TlEntry>> {
    val seen = HashMap<String, Int>()
    return entries.map { e ->
        val base = entryBase(e)
        "e:$base#${seen.merge(base, 1, Int::plus)}" to e
    }
}

/**
 * What a tap or a menu item does to a row, shared by History and Home's "Recent" so both decide the same way
 * (COMPONENTS C5.2). The open Details is saved by row key, so it survives rotation and closes when its row goes.
 */
@Stable
class EntryHandler internal constructor(
    private val ctx: Context,
    private val scope: CoroutineScope,
    private val snack: SnackbarHostState,
    detailsKey: MutableState<String?>,
    detailsWhy: MutableState<String?>,
) {
    internal var detailsKey by detailsKey
    internal var detailsWhy by detailsWhy
    private var opening = false // one tap, one viewer or one Details

    /** Opens a file Relay kept that is still there; anything else, or a file nothing can open, shows Details. */
    fun tap(key: String, e: TlEntry) {
        val uri = e.uri
        if (uri == null || tapAction(e) == TapAction.Details) return showDetails(key, e)
        if (opening) return
        opening = true
        scope.launch {
            val why = try {
                // The check touches storage, so it runs off the main thread, and only on a tap.
                val action = withContext(Dispatchers.IO) { tapAction(e) { fileState(ctx, it) } }
                if (action == TapAction.Open) openSavedFile(ctx, uri) else cannotOpenText(e) { false }
            } finally {
                opening = false
            }
            why?.let { showDetails(key, e, it) }
        }
    }

    fun act(key: String, e: TlEntry, a: EntryAction) {
        when (a) {
            EntryAction.Open -> tap(key, e)
            EntryAction.ShareAgain -> share(key, e)
            EntryAction.CopyText -> {
                val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("text", e.said.orEmpty()))
                say("Copied")
            }
            EntryAction.CopyName -> {
                val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                cm.setPrimaryClip(ClipData.newPlainText("file name", e.name.orEmpty()))
                say("File name copied")
            }
            EntryAction.Details -> checkedDetails(key, e)
            EntryAction.Delete -> if (Timeline.remove(e)) say("Removed from history", "Undo") { Timeline.restore(e) }
        }
    }

    fun shareAll(entries: List<TlEntry>) {
        scope.launch { shareEntries(ctx, entries)?.let { say(it) } }
    }

    fun deleteAll(entries: List<TlEntry>) {
        val gone = entries.filter { Timeline.remove(it) }
        if (gone.isNotEmpty()) say("Removed ${itemCountText(gone.size)} from history", "Undo") { gone.forEach { Timeline.restore(it) } }
    }

    internal fun closeDetails() {
        detailsKey = null
        detailsWhy = null
    }

    /** Details from the menu: a kept file is looked for first, so one that is gone leads with why, as a tap does. */
    private fun checkedDetails(key: String, e: TlEntry) {
        if (!isOpenable(e)) return showDetails(key, e)
        scope.launch { showDetails(key, e, detailsWhy(e) { fileState(ctx, it) }) }
    }

    private fun showDetails(key: String, e: TlEntry, why: String? = cannotOpenText(e)) {
        detailsWhy = why
        detailsKey = key
    }

    private fun share(key: String, e: TlEntry) {
        val uri = e.uri ?: return showDetails(key, e)
        if (opening) return
        opening = true
        scope.launch {
            val why = try { shareSavedFile(ctx, uri) } finally { opening = false }
            why?.let { showDetails(key, e, it) }
        }
    }

    /** A confirmation only (C3.1): 4 s, or 10 s with an action. */
    private fun say(text: String, action: String? = null, onAction: () -> Unit = {}) {
        scope.launch {
            snack.currentSnackbarData?.dismiss()
            val shown = snack.showSnackbar(text, action, duration = if (action == null) SnackbarDuration.Short else SnackbarDuration.Long)
            if (shown == SnackbarResult.ActionPerformed) onAction()
        }
    }
}

@Composable
fun rememberEntryHandler(snack: SnackbarHostState): EntryHandler {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val key = rememberSaveable { mutableStateOf<String?>(null) }
    val why = rememberSaveable { mutableStateOf<String?>(null) }
    return remember(ctx, scope, snack) { EntryHandler(ctx, scope, snack, key, why) }
}

/**
 * The Details dialog of the row [handler] has open, found by key in [rows]. When that row is gone (deleted,
 * cleared, aged out) the dialog closes instead of showing or acting on it (COMPONENTS C1.5).
 */
@Composable
fun EntryDetails(handler: EntryHandler, rows: List<Pair<String, TlEntry>>, zone: ZoneId) {
    val key = handler.detailsKey ?: return
    val e = rows.firstOrNull { it.first == key }?.second
    if (e == null) {
        LaunchedEffect(key) { handler.closeDetails() }
        return
    }
    val why = handler.detailsWhy
    // The time follows the phone's 12/24-hour setting, as on the row (C8.2).
    val lines = detailsLines(e, zone, is24 = DateFormat.is24HourFormat(LocalContext.current), locale = Locale.getDefault(), why = why)
    RelayDialog(
        title = "Details",
        onDismissRequest = handler::closeDetails,
        confirmText = "Close",
        onConfirm = handler::closeDetails,
    ) {
        if (why != null) Text(why, style = MaterialTheme.typography.bodyMedium)
        lines.drop(if (why != null) 1 else 0).forEach { line ->
            Column {
                Text(line.substringBefore(DETAIL_SEPARATOR), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(line.substringAfter(DETAIL_SEPARATOR), style = MaterialTheme.typography.bodyMedium)
            }
        }
    }
}

/** A photo or video file has the picture's icon, not the sheet of paper. */
internal fun entryIcon(e: TlEntry) = kindIcon(if (isPicture(e)) TlKind.ClipImage else e.kind)

internal fun kindIcon(k: TlKind) = when (k) {
    TlKind.File -> Icons.AutoMirrored.Filled.InsertDriveFile
    TlKind.ClipText -> Icons.Filled.ContentPaste
    TlKind.ClipImage -> Icons.Filled.Image
    TlKind.Link -> Icons.Filled.Link
    TlKind.Notification -> Icons.Filled.Notifications
    TlKind.Audio -> Icons.AutoMirrored.Filled.VolumeUp
}

internal fun kindTint(k: TlKind) = when (k) {
    // The warning colours are kept for warnings, and nothing that passed is one.
    TlKind.File, TlKind.Link, TlKind.ClipText, TlKind.Notification, TlKind.Audio -> RelayTint.Primary
    TlKind.ClipImage -> RelayTint.Success
}

internal fun actionLabel(a: EntryAction) = when (a) {
    EntryAction.Open -> "Open"
    EntryAction.ShareAgain -> "Share again"
    EntryAction.CopyText -> "Copy"
    EntryAction.CopyName -> "Copy file name"
    EntryAction.Details -> "Details"
    EntryAction.Delete -> "Delete"
}

/**
 * One History row, in History and on Home's "Recent" (COMPONENTS C5.1). A tap does what [tapAction] says; long-press
 * and the "more" button open the same menu (the button is the one TalkBack and switch users can find). The menu's
 * state lives in the row, so it closes when the row leaves the list. [now] is for a list with no day headings
 * (Home's "Recent"), from the shared clock: the time then says the day too ([rowTime]); under History's day headings it
 * is the time only. Both follow the phone's 12/24-hour setting (C8.2). The time sits at the end of the detail line, one
 * line, never wrapped, so the title keeps the row's width.
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun EntryRow(
    e: TlEntry,
    zone: ZoneId,
    onTap: () -> Unit,
    onAction: (EntryAction) -> Unit,
    modifier: Modifier = Modifier,
    now: Long? = null,
    /** History's: a long press selects, and while anything is [selecting] a tap does too. */
    onSelect: (() -> Unit)? = null,
    selecting: Boolean = false,
    selected: Boolean = false,
) {
    var menu by remember { mutableStateOf(false) }
    val ctx = LocalContext.current
    val is24 = DateFormat.is24HourFormat(ctx)
    val time = if (now != null) {
        rowTime(Instant.ofEpochMilli(e.at), Instant.ofEpochMilli(now), zone, is24, Locale.getDefault())
    } else {
        clockText(e.at, zone, is24, Locale.getDefault())
    }
    Row(
        modifier.fillMaxWidth()
            // In the Relay look the row is a piece of its day's card.
            .then(if (LocalLit.current) Modifier else Modifier.pane(paneCorner()))
            .then(if (selected) Modifier.background(MaterialTheme.colorScheme.secondaryContainer) else Modifier)
            .semantics { if (selecting) this.selected = selected }
            .combinedClickable(
                onClickLabel = when {
                    selecting -> if (selected) "Unselect" else "Select"
                    tapAction(e) == TapAction.Open -> "Open"
                    else -> "Show details"
                },
                onClick = if (selecting && onSelect != null) onSelect else onTap,
                onLongClickLabel = if (onSelect == null) "Show actions" else "Select",
                onLongClick = onSelect ?: { menu = true },
            )
            // The margins of a Transfers row, so the two lists stand on the same lines.
            .padding(start = Spacing.lg, top = Spacing.md, bottom = Spacing.md, end = Spacing.xs),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.lg),
    ) {
        // The Relay look: one square and one ink for every kind, and a picture shows itself, as on Home.
        if (LocalLit.current) MaterialTheme.colorScheme.primary.let { EntryMark(e, it, it.copy(alpha = 0.10f)) }
        else IconBadge(entryIcon(e), tintColor(kindTint(e.kind)))
        Column(Modifier.weight(1f)) {
            Text(summary(e), style = MaterialTheme.typography.bodyLarge, maxLines = if (bigText()) 3 else 1, overflow = TextOverflow.Ellipsis)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    if (e.dir == TlDir.ToPc) Icons.Filled.ArrowUpward else Icons.Filled.ArrowDownward,
                    if (e.dir == TlDir.ToPc) "Sent to" else "From",
                    Modifier.size(14.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    e.peer,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = if (bigText()) 2 else 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).padding(start = Spacing.xs),
                )
                if (!bigText()) Text(time, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, softWrap = false, modifier = Modifier.padding(start = Spacing.sm))
            }
            // With large text the time takes a line of its own: beside the PC's name neither fitted.
            if (bigText()) Text(time, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Box {
            IconButton(onClick = { menu = true }, modifier = Modifier.size(48.dp)) {
                Icon(Icons.Filled.MoreVert, "Actions for ${summary(e)}")
            }
            RelayMenu(expanded = menu, onDismiss = { menu = false }) {
                entryActions(e).forEach { a ->
                    DropdownMenuItem(
                        text = { Text(actionLabel(a), color = if (a == EntryAction.Delete) MaterialTheme.colorScheme.error else Color.Unspecified) },
                        onClick = { menu = false; onAction(a) },
                    )
                }
            }
        }
    }
}
