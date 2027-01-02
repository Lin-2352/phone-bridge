package dev.phonebridge.app.ui

import dev.phonebridge.app.ui.components.bigText
import dev.phonebridge.app.ui.components.RelayTextButton
import android.os.SystemClock
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.SwapVert
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.EventNotes
import dev.phonebridge.app.OutgoingShare
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ReceivedFiles
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.fileEntry
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.underBarPadding
import dev.phonebridge.app.ui.components.Part
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.components.pageRows
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.timeline.EntryMark
import dev.phonebridge.app.ui.timeline.isOpenable
import dev.phonebridge.app.ui.timeline.openSavedFile
import dev.phonebridge.app.ui.timeline.shareSavedFile
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbEvent

/** The Transfers screen: files moving now, waiting, and finished, fed from [Transfers.items]. */
@Composable
fun TransfersScreen(onBack: () -> Unit) {
    // Only the order here: a step of one file's progress redraws that row, not the screen.
    val rows by remember { derivedStateOf { transferRows(Transfers.items).map { it.id } } }
    Scaffold(
        containerColor = pageColor(),
        topBar = {
            val app = LocalContext.current.applicationContext
            val going by remember { derivedStateOf { Transfers.items.any { it.outgoing && (it.state == TransferState.Running || it.state == TransferState.Waiting) } } }
            val paused by remember { derivedStateOf { Transfers.items.any { it.state == TransferState.Paused } } }
            val forAll: @Composable () -> Unit = {
                if (going) RelayTextButton(onClick = { OutgoingShare.pauseAll(app) }) { Text("Pause all") }
                if (paused) RelayTextButton(onClick = { OutgoingShare.resumeAll(app) }) { Text("Resume all") }
            }
            // Beside the title they squeeze it to a letter a line once text is much larger: a line of their own then.
            val under = LocalDensity.current.fontScale > 1.15f
            Column {
                RelayTopBar("Transfers", navigationIcon = {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back") }
                }, actions = { if (!under) forAll() })
                if (under && (going || paused)) Row(Modifier.fillMaxWidth().padding(horizontal = Spacing.lg), Arrangement.End) { forAll() }
            }
        },
    ) { pad ->
        if (rows.isEmpty()) {
            val (title, body) = emptyTransfersText().split(". ")
            EmptyState(title, body, Modifier.padding(pad).padding(underBarPadding { it.all }).fillMaxSize().wrapContentHeight(Alignment.CenterVertically), Icons.Filled.SwapVert)
            return@Scaffold
        }
        val lit = LocalLit.current
        val list = rememberLazyListState()
        val gap = if (lit) Spacing.md else 0.dp
        LazyColumn(
            Modifier.padding(pad).fillMaxSize().pageRows { list.canScrollBackward },
            list,
            underBarPadding(top = gap) { if (lit) it.room else Spacing.lg },
        ) {
            itemsIndexed(rows, key = { _, id -> id }) { i, id ->
                val item = remember(id) { derivedStateOf { Transfers.items.firstOrNull { it.id == id } } }.value ?: return@itemsIndexed
                if (lit) {
                    Column(glides().padding(horizontal = Spacing.lg).pane(Radius.hero, part = Part.of(i, rows.size))) {
                        if (i > 0) RowDivider(inset = true)
                        TransferRow(item)
                    }
                } else {
                    RelayCard(glides()) { TransferRow(item) }
                }
            }
        }
    }
}

/** One file: what it is, where it stands, and the one thing that can be done about it. */
@Composable
private fun TransferRow(t: TransferItem) {
    val app = LocalContext.current.applicationContext
    val colors = MaterialTheme.colorScheme
    val running = t.state == TransferState.Running
    // A stalled file reports nothing, so a running row counts the seconds itself.
    var second by remember { mutableIntStateOf(0) }
    LaunchedEffect(running) { while (running) { delay(1_000); second++ } }
    val r = remember(t, second) { transferRow(t, SystemClock.elapsedRealtime()) }
    val scope = rememberCoroutineScope()
    // A received file that is saved: a tap opens it.
    val saved = t.uri?.takeIf { t.state == TransferState.Done && isOpenable(true, it) }
    fun toast(why: String?) { why?.let { OutgoingShare.toast(app, it) } }
    val context = LocalContext.current
    // The whole row lights under the finger, out to the card's edges, not a square inside its margins.
    val open = if (saved == null) Modifier else Modifier.clickable(onClickLabel = "Open") { scope.launch { toast(openSavedFile(context, saved)) } }
    Column(Modifier.fillMaxWidth().then(open).padding(start = Spacing.lg, end = Spacing.xs, top = Spacing.md, bottom = Spacing.md)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), Arrangement.spacedBy(Spacing.lg), Alignment.CenterVertically) {
            EntryMark(remember(t.name, saved) { fileEntry(t.peerName, TlDir.ToPc, t.name, t.size, saved) }, colors.primary, colors.primary.copy(alpha = 0.10f))
            Column(Modifier.weight(1f).semantics(mergeDescendants = true) {}) {
                Text(r.title, style = MaterialTheme.typography.titleSmall, color = colors.onSurface, maxLines = if (bigText()) 3 else 1, overflow = TextOverflow.MiddleEllipsis)
                Text(r.status, style = MaterialTheme.typography.bodySmall, color = if (t.state == TransferState.Failed) colors.error else colors.onSurfaceVariant)
            }
            when {
                running || t.state == TransferState.Waiting -> {
                    if (t.outgoing) RelayTextButton(onClick = { OutgoingShare.pause(app, t.transfer) }) { Text("Pause") }
                    IconButton(onClick = {
                        if (t.outgoing) OutgoingShare.cancel(t.transfer) else Bridge.node?.cancelTransfer(t.transfer.toULong(), incoming = true)
                    }) { Icon(Icons.Filled.Close, contentDescription = "Cancel ${t.name}", tint = colors.onSurfaceVariant) }
                }
                t.state == TransferState.Paused -> {
                    RelayTextButton(onClick = { OutgoingShare.resume(app, longArrayOf(t.transfer)) }) { Text("Resume") }
                    IconButton(onClick = { OutgoingShare.remove(app, t.transfer) }) { Icon(Icons.Filled.Close, contentDescription = "Remove ${t.name}", tint = colors.onSurfaceVariant) }
                }
                saved != null -> RelayTextButton(onClick = { scope.launch { toast(shareSavedFile(context, saved)) } }) { Text("Share") }
                t.unsaved -> RelayTextButton(onClick = {
                    val path = android.net.Uri.parse(t.uri).path ?: return@RelayTextButton
                    val e = PbEvent.FileReceived(t.peerName, t.peerId, path, t.name, t.size.toULong())
                    Bridge.scope.launch { ReceivedFiles(app, EventNotes(app)).saveAgain(e) }
                }) { Text("Save again") }
                t.retry -> RelayTextButton(onClick = { OutgoingShare.retry(app, longArrayOf(t.transfer)) }) { Text("Retry") }
            }
        }
        // The bar closes away when the file is done; the row does not snap shorter.
        Reveal(running && t.size > 0) {
            // It glides from one report to the next: they come about once a second.
            val done by animateFloatAsState(if (t.size > 0) t.done.toFloat() / t.size else 0f, motion(Tokens.Springs.Emphasised), label = "done")
            // One plain track: Material's gap and end dot read as something stray on it.
            LinearProgressIndicator(progress = { done }, modifier = Modifier.fillMaxWidth().padding(top = Spacing.sm, end = Spacing.md), gapSize = 0.dp, drawStopIndicator = {})
        }
    }
}
