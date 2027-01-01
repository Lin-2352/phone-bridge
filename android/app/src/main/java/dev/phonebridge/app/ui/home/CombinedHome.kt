package dev.phonebridge.app.ui.home

import androidx.compose.ui.layout.layout
import dev.phonebridge.app.ui.components.bigText
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.activity.result.PickVisualMediaRequest
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import dev.phonebridge.app.ui.components.RelayTextButton
import dev.phonebridge.app.ui.components.RelayButton
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.runtime.saveable.rememberSaveable
import dev.phonebridge.app.ui.components.CopyButton
import dev.phonebridge.app.ui.components.copyText
import dev.phonebridge.app.ui.timeline.EyeButton
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.PowerSettingsNew
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Drafts
import dev.phonebridge.app.Outbox
import dev.phonebridge.app.Outgoing
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.deliverTo
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.SendClipboardActivity
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.headline
import dev.phonebridge.app.summary
import dev.phonebridge.app.heroPc
import dev.phonebridge.app.setBridgeEnabled
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.OnTabAgain
import dev.phonebridge.app.ui.Tokens
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.LocalModes
import dev.phonebridge.app.ui.components.underBarPadding
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.fieldColor
import dev.phonebridge.app.ui.components.pageRows
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.glides
import dev.phonebridge.app.ui.motion
import dev.phonebridge.app.ui.moves
import dev.phonebridge.app.ui.settles
import dev.phonebridge.app.ui.timeline.EntryAction
import dev.phonebridge.app.ui.timeline.EntryHandler
import dev.phonebridge.app.ui.timeline.EntryMark
import dev.phonebridge.app.ui.timeline.TapAction
import dev.phonebridge.app.ui.timeline.actionLabel
import dev.phonebridge.app.ui.timeline.clockText
import dev.phonebridge.app.ui.timeline.entryActions
import dev.phonebridge.app.ui.timeline.groupByDay
import dev.phonebridge.app.ui.timeline.tapAction
import dev.phonebridge.app.widget.sendPickedFiles
import dev.phonebridge.app.widget.sendPickedFolder
import java.time.ZoneId
import java.util.IdentityHashMap

/** A file on its way: its direction, and how far it is ([done] null while its size is not known). */
class Passing(val outgoing: Boolean, val done: Float?)

/** The one margin of the page: the head and the bar at the bottom share both edges. */
val HOME_MARGIN = Spacing.lg

/** The corner the head and the bar at the bottom share. */
val HOME_CORNER = Radius.hero

/** The most history rows the conversation holds; History has the rest. */
private const val ROWS = 30

/** Entries closer together than this read as one group. */
private const val RUN_MS = 5 * 60_000L

/** Whether [e] is the last of its group, given the entry after it: only that one says the time. */
internal fun endsRun(e: TlEntry, newer: TlEntry?): Boolean = newer == null || newer.dir != e.dir || newer.at - e.at > RUN_MS

/** Whether Home is the conversation and its message box: high contrast and lost keys keep the plain page. */
@Composable
internal fun conversing(): Boolean {
    val ctx = LocalContext.current
    // Read again whenever Relay starts or stops, and on resume: only then can the keys have been lost or made anew.
    val lost = remember(Bridge.shownOn(), Bridge.nodeReady.value, LocalResumeCount.current) { Prefs(ctx).identityLost }
    return LocalLit.current && !LocalModes.current.highContrast && !lost
}

/**
 * The Relay look's Home: the PC and its state in one pane, and what passed as a conversation, which runs on under the
 * bar at the bottom. That bar holds [HomeDock].
 */
@Composable
fun CombinedHome(
    pc: String?,
    status: String,
    mood: Mood,
    /** The file on its way, read only where it is drawn. */
    passing: () -> Passing?,
    keyed: List<Pair<String, TlEntry>>,
    historyOn: Boolean,
    /** The start of the day it is now. */
    today: Long,
    handler: EntryHandler,
    sessions: List<LiveSession>,
    onTransfers: () -> Unit,
    /** The problems, if any; [Modifier] keeps them on the screen, where they scroll. */
    needs: @Composable (Modifier) -> Unit,
    onPc: () -> Unit = {},
    /** "Why am I not connected?", while there is an answer. It scrolls with the list: a short screen keeps its room. */
    why: (@Composable () -> Unit)? = null,
) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().statusBarsPadding(), verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
        // A file can still be listed as running when the link is gone; then nothing moves, and the state says so.
        Head(pc, status, mood, { if (mood == Mood.Sending) passing() else null }, onTransfers.takeIf { pc != null }, onPc.takeIf { pc != null })
        if (pc != null) StartRow(sessions, Modifier.padding(horizontal = HOME_MARGIN))
        // Several problems with large text, or on a phone on its side, are more than the screen: above the dock, they scroll.
        // Read while measuring, so the keyboard moving the dock composes nothing again.
        val dock = underBarPadding { it.room }
        needs(
            Modifier.layout { card, room ->
                val above = (room.maxHeight - dock.calculateBottomPadding().roundToPx()).coerceAtLeast(96.dp.roundToPx())
                val drawn = card.measure(room.copy(minHeight = 0, maxHeight = above))
                layout(drawn.width, drawn.height) { drawn.place(0, 0) }
            }.verticalScroll(rememberScrollState()),
        )
        val zone = ZoneId.systemDefault()
        val list = rememberLazyListState()
        OnTabAgain { list.animateScrollToItem(0) }
        val scope = rememberCoroutineScope()
        FollowNewest(list, listOf(keyed.firstOrNull()?.first, Outbox.items.lastOrNull()?.id, why != null) + sessions.map { it.kind })
        Box(Modifier.fillMaxWidth().weight(1f)) {
        LazyColumn(
            Modifier.fillMaxSize().pageRows { list.canScrollForward },
            state = list,
            reverseLayout = true,
            verticalArrangement = Arrangement.spacedBy(Spacing.xs, Alignment.Bottom),
            // The margin is the list's own: a card's shadow reaches into it.
            contentPadding = underBarPadding(HOME_MARGIN, Spacing.md, HOME_MARGIN) { it.room },
        ) {
            // Newest at the bottom: the list is laid out from the bottom up.
            val nothing = keyed.isEmpty() && Outbox.items.isEmpty()
            if (why != null && !nothing) item(key = "why-not") { why() }
            items(sessions, key = { it.kind }, contentType = { "session" }) { Box(glides()) { SessionLine(it) } }
            items(Outbox.items.asReversed(), key = { "out-${it.id}" }, contentType = { "outgoing" }) { Box(glides()) { OutgoingMessage(it) } }
            if (nothing) {
                item(key = "empty") {
                    // Centred while there is room; scrolled, from its title, when there is not (a phone on its side).
                    // Beside a live session the card is an ordinary row: a row may not scroll by itself.
                    val room = if (sessions.isEmpty()) Modifier.fillParentMaxHeight().verticalScroll(rememberScrollState()) else Modifier
                    val hint = when {
                        !historyOn -> "So nothing is listed here."
                        pc == null -> "What you send or receive shows up here."
                        else -> "Send a file here, or share one to $APP_NAME from any app."
                    }
                    Column(room, verticalArrangement = Arrangement.Center) {
                        EmptyState(if (historyOn) "Nothing yet" else "History is off", hint, Modifier, Icons.Filled.History, margin = 0.dp)
                        why?.invoke()
                    }
                }
            }
            val shown = keyed.take(ROWS)
            // By instance: two entries that read the same are still two rows.
            val keys = IdentityHashMap<TlEntry, String>().apply { shown.forEach { put(it.second, it.first) } }
            for ((day, entries) in groupByDay(shown.map { it.second }, today, zone)) {
                itemsIndexed(entries, key = { _, e -> keys.getValue(e) }, contentType = { _, _ -> "message" }) { i, e ->
                    val ends = endsRun(e, entries.getOrNull(i - 1))
                    // The list runs upwards: under the last of a group, a newer one starts further off.
                    Message(keys.getValue(e), e, ends, zone, handler, { by -> scope.launch { list.scrollBy(by) } }, glides().then(if (ends && i > 0) Modifier.padding(bottom = Spacing.sm) else Modifier))
                }
                item(key = "day-$day", contentType = "day") {
                    Box(glides().fillMaxWidth().padding(vertical = Spacing.sm), Alignment.Center) {
                        Text(day, Modifier.pane(Radius.banner).padding(horizontal = Spacing.md, vertical = Spacing.xs), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                    }
                }
            }
        }
        val away by remember(list) { derivedStateOf { list.canScrollBackward } }
        if (away) {
            FilledIconButton(
                onClick = { scope.launch { list.animateScrollToItem(0) } },
                modifier = Modifier.align(Alignment.BottomEnd).padding(underBarPadding(HOME_MARGIN, Spacing.md, HOME_MARGIN) { it.room }).size(48.dp),
            ) { Icon(Icons.Filled.KeyboardArrowDown, "Go to the newest") }
        }
        }
    }
}

/** Home's part of the bar at the bottom: the message box; without a PC, or switched off, the one thing there is to do. */
@Composable
fun HomeDock() {
    val ctx = LocalContext.current
    val running = Bridge.shownOn()
    val ready = Bridge.nodeReady.value
    val linked = Bridge.linked.value
    val pc = heroPc(linked, Prefs(ctx).lastPcName, running, ready).name
    val to = Bridge.pcs.value.defaultId
    androidx.compose.runtime.LaunchedEffect(Unit) { Drafts.load(ctx.applicationContext); Outbox.load(ctx.applicationContext) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { if (it.isNotEmpty()) sendPickedFiles(ctx, it) }
    val folder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { if (it != null) sendPickedFolder(ctx, it) }
    // Until the node has read its pairings nobody knows whether there is a PC.
    // The button that was tapped stays, disabled, until it is known whether there is a PC.
    val starting = running && !ready && pc == null
    val photos = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia()) { if (it.isNotEmpty()) sendPickedFiles(ctx, it) }
    Box(Modifier.padding(horizontal = Spacing.sm).padding(top = Spacing.sm, bottom = Spacing.xs)) {
        when {
            starting || !running -> DockButton("Turn on $APP_NAME", Icons.Filled.PowerSettingsNew, enabled = !starting) { setBridgeEnabled(ctx, true) }
            pc == null -> DockButton("Pair a PC", Icons.Filled.QrCodeScanner) { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) }
            else -> Composer(
                pc,
                Drafts.of[to.orEmpty()].orEmpty(),
                { text -> to?.let { Drafts.set(ctx, it, text) } },
                // Nothing to send to until Relay runs with a PC.
                canSend = linked != null,
                sendPhotos = { photos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) },
                sendFiles = { pick.launch(arrayOf("*/*")) },
                sendFolder = { folder.launch(null) },
                sendClipboard = { ctx.startActivity(Intent(ctx, SendClipboardActivity::class.java)) },
                send = { to?.let { Drafts.send(ctx, it) } },
            )
        }
    }
}

/** Someone at the newest line stays there when one is added; someone reading further up is left where they are. */
@Composable
internal fun FollowNewest(list: LazyListState, newest: List<Any?>) {
    val seen = remember { arrayOf(newest) }
    // Read while the list still stands on its old rows: once it has the new one, it has already moved away from it.
    val atNewest = Snapshot.withoutReadObservation { !list.canScrollBackward }
    SideEffect {
        if (seen[0] != newest) {
            seen[0] = newest
            if (atNewest) list.requestScrollToItem(0)
        }
    }
}

/** Only while Relay runs and the PC is out of reach: off, the dock offers to turn on; connecting, it is already trying. */
internal fun offersRetry(mood: Mood): Boolean = mood == Mood.Off

/** Looks for the PC again, as after a change of network. */
internal fun tryAgain() {
    Bridge.scope.launch(Dispatchers.IO) { runCatching { Bridge.node?.networkChanged() } }
}

@Composable
private fun HeadButtons(mood: Mood, onTransfers: (() -> Unit)?, onPc: (() -> Unit)?) {
    if (onPc != null && offersRetry(mood)) RelayTextButton(onClick = ::tryAgain) { Text("Try again") }
    if (onTransfers != null) RelayTextButton(onClick = onTransfers) { Text("Transfers") }
}

/** Which PC, in what state, and the way to its files. */
@Composable
private fun Head(pc: String?, status: String, mood: Mood, passing: () -> Passing?, onTransfers: (() -> Unit)?, onPc: (() -> Unit)?) {
    val colors = MaterialTheme.colorScheme
    // With large text, or with two buttons, the words beside them had no column left: the buttons go under.
    val under = bigText() || (onPc != null && offersRetry(mood))
    Row(
        // With the column's 8 dp: 12 under this head, as under every other.
        Modifier.padding(horizontal = HOME_MARGIN).padding(top = Spacing.sm, bottom = Spacing.xs).fillMaxWidth().pane(HOME_CORNER).padding(start = Spacing.lg, top = Spacing.md, end = Spacing.sm, bottom = Spacing.md),
        Arrangement.spacedBy(Spacing.md),
        Alignment.CenterVertically,
    ) {
        Link(mood, passing)
        Column(Modifier.weight(1f)) {
            Text(pc ?: if (mood == Mood.Connecting || mood == Mood.Paused) APP_NAME else "No PC yet", style = MaterialTheme.typography.titleLarge, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = (if (onPc != null) Modifier.clickable(onClickLabel = "Open this PC's page", onClick = onPc).heightIn(min = 48.dp).wrapContentHeight() else Modifier).semantics { heading() })
            val now = passing()
            val line = when {
                now == null -> status
                now.done == null -> if (now.outgoing) "Sending…" else "Receiving…"
                else -> "${if (now.outgoing) "Sending" else "Receiving"}, ${(now.done * 100).toInt()}%"
            }
            val travels = moves()
            // The percent counts in place; only another kind of sentence slides in.
            AnimatedContent(
                line,
                transitionSpec = { (if (travels) slideInVertically(tween(400)) { it / 2 } + fadeIn(tween(400)) else fadeIn(tween(Tokens.Motion.FAST_MS))) togetherWith fadeOut(tween(Tokens.Motion.FAST_MS)) },
                contentKey = { it.substringBefore(',') },
                label = "state",
            ) { Text(it, style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant, maxLines = 3) }
            if (under) Row { HeadButtons(mood, onTransfers, onPc) }
        }
        if (!under) HeadButtons(mood, onTransfers, onPc)
    }
}

/**
 * The PC, this phone and the cable between them, in the text colour. The cable is whole while they are connected, opens
 * when they part, and carries a dot for the file on its way.
 */
@Composable
private fun Link(mood: Mood, passing: () -> Passing?) {
    val colors = MaterialTheme.colorScheme
    val connected = mood == Mood.On || mood == Mood.Sending
    // How much of the cable is missing in its middle.
    val gap = animateFloatAsState(
        when { connected -> 0f; mood == Mood.Connecting -> 0.3f; else -> 0.7f },
        if (moves()) tween(900) else snap(),
        label = "cable",
    )
    val now = passing()
    // From the phone (1) to the PC (0), or back.
    val at = animateFloatAsState(now?.let { p -> (p.done ?: 0.5f).let { if (p.outgoing) 1f - it else it } } ?: 1f, motion(Tokens.Springs.Standard), label = "file")
    val body = colors.onSurface
    val ink = if (connected) colors.primary else colors.outline
    // A drawing of the words beside it: a screen reader hears those, never a second, older version of them.
    Canvas(Modifier.size(64.dp, 40.dp)) {
        val wide = 2.dp.toPx()
        fun box(x: Float, y: Float, w: Float, h: Float, r: Float) = drawRoundRect(body, Offset(x + wide / 2, y + wide / 2), Size(w - wide, h - wide), CornerRadius(r), style = Stroke(wide))
        val u = 1.dp.toPx()
        box(0f, 6 * u, 32 * u, 22 * u, 4 * u)
        drawLine(body, Offset(16 * u, 28 * u), Offset(16 * u, 33 * u), wide)
        drawLine(body, Offset(10 * u, 33 * u), Offset(22 * u, 33 * u), wide, StrokeCap.Round)
        box(50 * u, 9 * u, 14 * u, 25 * u, 4 * u)
        val from = 35 * u
        val to = 47 * u
        val y = 18 * u
        val half = (to - from) / 2 * (1f - gap.value)
        drawLine(ink, Offset(from, y), Offset(from + half, y), wide, StrokeCap.Round)
        drawLine(ink, Offset(to - half, y), Offset(to, y), wide, StrokeCap.Round)
        if (now != null) drawCircle(ink, 3 * u, Offset(from + (to - from) * at.value, y))
    }
}

/** A shown message folds after this many lines, as on the PC. */
private const val FOLD_LINES = 4

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
private fun Message(key: String, e: TlEntry, saysTime: Boolean, zone: ZoneId, handler: EntryHandler, scrollBy: (Float) -> Unit, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    // On the phone, what went to the PC is yours.
    val mine = e.dir == TlDir.ToPc
    val ink = if (mine) colors.onPrimary else colors.onSurface
    val quiet = if (mine) ink else colors.onSurfaceVariant
    val press = remember { MutableInteractionSource() }
    // A hidden message reads "Text, N characters" on one line, as on the PC.
    val (what, more) = if (e.hidden) summary(e) to null else headline(e)
    val time = if (saysTime) clockText(e.at, zone, android.text.format.DateFormat.is24HourFormat(ctx), LocalConfiguration.current.locales[0]) else null
    // Words lie on a pane, never on the wallpaper: the time stands in the bubble.
    val line = listOfNotNull(more.takeIf { e.said == null }, time?.let { if (mine) "sent $it" else "received $it" }).joinToString(", ").replaceFirstChar(Char::uppercase)
    val said = e.said
    var unfolded by rememberSaveable { mutableStateOf(false) }
    var folds by remember(said) { mutableStateOf(false) }
    // The height before "Show more": the list grows upwards, so it follows to keep the first lines where they were.
    val height = remember { intArrayOf(0, 0) }
    Column(
        modifier.fillMaxWidth().onSizeChanged {
            if (height[1] > 0 && it.height > height[1]) {
                scrollBy((it.height - height[1]).toFloat())
                height[1] = 0
            }
            height[0] = it.height
        },
        horizontalAlignment = if (mine) Alignment.End else Alignment.Start,
    ) {
        Row(
            Modifier
                .settles(press)
                .widthIn(max = 300.dp)
                .then(if (mine) Modifier.clip(RoundedCornerShape(Radius.banner)).background(colors.primary) else Modifier.pane(Radius.banner))
                .combinedClickable(
                    press,
                    ripple(),
                    onClickLabel = if (e.uri != null && tapAction(e) == TapAction.Open) "Open" else "Show details",
                    onClick = { handler.tap(key, e) },
                    onLongClickLabel = "Show actions",
                    onLongClick = { menu = true },
                )
                .padding(start = Spacing.sm, top = Spacing.sm, bottom = Spacing.sm, end = Spacing.lg),
            Arrangement.spacedBy(Spacing.md),
            Alignment.CenterVertically,
        ) {
            EntryMark(e, if (mine) ink else colors.primary, if (mine) ink.copy(alpha = 0.16f) else colors.primary.copy(alpha = 0.10f))
            Column(Modifier.weight(1f, fill = false)) {
                if (said == null) Text(what, color = ink, style = MaterialTheme.typography.titleSmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                else Text(
                    said, color = ink, style = MaterialTheme.typography.titleSmall,
                    maxLines = if (unfolded) Int.MAX_VALUE else FOLD_LINES, overflow = TextOverflow.Ellipsis,
                    onTextLayout = { if (!unfolded) folds = it.hasVisualOverflow },
                )
                if (line.isNotEmpty()) Text(line, color = quiet, style = MaterialTheme.typography.bodySmall)
            }
            if (e.hidden) EyeButton(ink) { handler.act(key, e, EntryAction.ShowText) }
            RelayMenu(expanded = menu, onDismiss = { menu = false }) {
                entryActions(e).forEach { a ->
                    DropdownMenuItem(
                        text = { Text(actionLabel(a), color = if (a == EntryAction.Delete) colors.error else Color.Unspecified) },
                        onClick = { menu = false; handler.act(key, e, a) },
                    )
                }
            }
        }
        // Under the bubble, on a pane: the buttons keep their own colours whoever the message is from.
        if (said != null) {
            FlowRow(Modifier.widthIn(max = 300.dp).padding(top = Spacing.xs).pane(Radius.banner).padding(horizontal = Spacing.xs)) {
                if (folds) RelayTextButton(onClick = { height[1] = if (unfolded) 0 else height[0]; unfolded = !unfolded }) { Text(if (unfolded) "Show less" else "Show more") }
                CopyButton({ copyText(ctx, "text", said) })
                listOf(EntryAction.SendAgain, EntryAction.OpenLink).filter { it in entryActions(e) }.forEach { a ->
                    RelayTextButton(onClick = { handler.act(key, e, a) }) { Text(actionLabel(a)) }
                }
            }
        }
    }
}

/** A message History does not list: on its way, sent with history off, or not sent, with why. */
@Composable
private fun OutgoingMessage(m: Outgoing) {
    val colors = MaterialTheme.colorScheme
    val ctx = LocalContext.current
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.End) {
        Column(Modifier.widthIn(max = 300.dp).clip(RoundedCornerShape(Radius.banner)).background(colors.primary).padding(horizontal = Spacing.lg, vertical = Spacing.sm)) {
            Text(m.text, color = colors.onPrimary, style = MaterialTheme.typography.titleSmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (m.problem == null) Text(m.line, color = colors.onPrimary, style = MaterialTheme.typography.bodySmall)
        }
        // On a pane of its own, never on the wallpaper.
        if (m.problem != null) {
            Column(Modifier.widthIn(max = 300.dp).padding(top = Spacing.xs).pane(Radius.banner).padding(start = Spacing.lg, top = Spacing.sm, end = Spacing.sm)) {
                Text(m.problem, color = colors.onSurface, style = MaterialTheme.typography.bodySmall)
                Row(Modifier.align(Alignment.End)) {
                    RelayTextButton(onClick = { Outbox.remove(ctx, m); Drafts.failed(ctx, m.peerId, m.text) }) { Text("Edit") }
                    RelayTextButton(onClick = { Outbox.retry(ctx.applicationContext, m, Timeline.historyOn.value, deliver = deliverTo(ctx.applicationContext, m.peerId, m.text)) }) { Text("Try again") }
                }
            }
        }
    }
}

/** Files, the message being typed, the clipboard and Send, in the order the thumb meets them. */
@Composable
private fun Composer(
    pc: String,
    draft: String,
    onDraft: (String) -> Unit,
    canSend: Boolean,
    sendPhotos: () -> Unit,
    sendFiles: () -> Unit,
    sendFolder: () -> Unit,
    sendClipboard: () -> Unit,
    send: () -> Unit,
) {
    // The field stands 56 dp at one line: the buttons sit at its middle, and at its foot as it grows.
    val button = Modifier.padding(bottom = Spacing.xs).size(48.dp)
    // One button each side; the clipboard sits in the message's end.
    Row(horizontalArrangement = Arrangement.spacedBy(Spacing.xs), verticalAlignment = Alignment.Bottom) {
        Box {
            var adding by remember { mutableStateOf(false) }
            IconButton(onClick = { adding = true }, enabled = canSend, modifier = button) { Icon(Icons.Filled.Add, "Add") }
            RelayMenu(expanded = adding, onDismiss = { adding = false }) {
                listOf("Photos" to sendPhotos, "Files" to sendFiles, "Folder" to sendFolder, "Clipboard" to sendClipboard).forEach { (label, run) ->
                    DropdownMenuItem(text = { Text(label) }, onClick = { adding = false; run() })
                }
            }
        }
        TextField(
            value = draft,
            onValueChange = onDraft,
            // The PC's name stands in the head too: rather than cut the hint, it drops the name.
            placeholder = {
                var bare by remember(pc) { mutableStateOf(false) }
                Text(if (bare) "Message" else "Message $pc", maxLines = 1, overflow = TextOverflow.Ellipsis, onTextLayout = { if (it.hasVisualOverflow) bare = true })
            },
            maxLines = 5,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
            // A capsule at one line, like every button; the corners stay as the message grows.
            shape = RoundedCornerShape(HOME_CORNER),
            colors = TextFieldDefaults.colors(
                focusedContainerColor = fieldColor(),
                unfocusedContainerColor = fieldColor(),
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
            ),
            trailingIcon = { IconButton(onClick = sendClipboard, enabled = canSend) { Icon(Icons.Filled.ContentPaste, "Send clipboard") } },
            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
        )
        FilledIconButton(onClick = send, enabled = canSend && draft.isNotBlank(), modifier = button) {
            Icon(Icons.AutoMirrored.Filled.Send, "Send message")
        }
    }
}

@Composable
private fun DockButton(label: String, icon: ImageVector, enabled: Boolean = true, onClick: () -> Unit) {
    val press = remember { MutableInteractionSource() }
    RelayButton(onClick, Modifier.fillMaxWidth().settles(press).heightIn(min = 48.dp), enabled = enabled, interactionSource = press) {
        Icon(icon, null, Modifier.size(20.dp))
        Text(label, Modifier.padding(start = Spacing.sm), style = MaterialTheme.typography.titleSmall)
    }
}
