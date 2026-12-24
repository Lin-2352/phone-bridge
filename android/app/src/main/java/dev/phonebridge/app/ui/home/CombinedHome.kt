package dev.phonebridge.app.ui.home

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
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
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
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.headline
import dev.phonebridge.app.ui.LocalBarInset
import dev.phonebridge.app.ui.OnTabAgain
import dev.phonebridge.app.ui.Tokens
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLens
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.TINT_BUTTONS
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.cardColor
import dev.phonebridge.app.ui.components.glass
import dev.phonebridge.app.ui.components.glassOn
import dev.phonebridge.app.ui.components.lens
import dev.phonebridge.app.ui.components.lensSource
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
import java.time.ZoneId
import java.util.IdentityHashMap

/** A file on its way: its direction, and how far it is ([done] null while its size is not known). */
class Passing(val outgoing: Boolean, val done: Float?)

/** The one margin of the page: the head, the dock and the tab bar share both edges. */
val HOME_MARGIN = Spacing.lg

/** The corner the head, the dock and the tab bar share. */
val HOME_CORNER = Radius.hero

/** How much of its own surface a dock button lays on the glass. */
internal const val BUTTON_FILL = 0.55f

/** The most history rows the conversation holds; History has the rest. */
private const val ROWS = 30

/** Entries closer together than this read as one group. */
private const val RUN_MS = 5 * 60_000L

/** Whether [e] is the last of its group, given the entry after it: only that one says the time. */
internal fun endsRun(e: TlEntry, newer: TlEntry?): Boolean = newer == null || newer.dir != e.dir || newer.at - e.at > RUN_MS

@Composable
internal fun Modifier.pane(corner: Dp, tier: Tier = Tier.Content, shadow: Boolean = true): Modifier =
    glass(corner, tier, shadow = shadow).clip(RoundedCornerShape(corner)).background(if (glassOn()) Color.Transparent else cardColor())

/**
 * The Relay look's Home: the PC and its state in one pane, what passed as a conversation, and the one row of things to
 * do. The conversation runs to the bottom of the screen, under the dock and the tab bar, for the glass to show it.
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
    sendFiles: () -> Unit,
    sendClipboard: () -> Unit,
    canSend: Boolean,
    /** What is typed to this PC so far. */
    draft: String,
    onDraft: (String) -> Unit,
    sendDraft: () -> Unit,
    turnOn: () -> Unit,
    /** Set when no PC is paired. */
    pair: (() -> Unit)?,
    onTransfers: () -> Unit,
    needs: (@Composable () -> Unit)?,
) {
    val colors = MaterialTheme.colorScheme
    val barInset = LocalBarInset.current
    val lens = LocalLens.current
    val density = LocalDensity.current
    var dockHeight by remember { mutableStateOf(0.dp) }
    // Above the tab bar, or above the keyboard while it is up.
    val below = maxOf(barInset, with(density) { WindowInsets.ime.getBottom(this).toDp() })
    Box(Modifier.fillMaxSize().statusBarsPadding().padding(horizontal = HOME_MARGIN)) {
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
            // A file can still be listed as running when the link is gone; then nothing moves, and the state says so.
            Head(pc, status, mood, { if (mood == Mood.Sending) passing() else null }, onTransfers.takeIf { pc != null })
            needs?.invoke()
            val zone = ZoneId.systemDefault()
            val list = rememberLazyListState()
            OnTabAgain { list.animateScrollToItem(0) }
            FollowNewest(list, listOf(keyed.firstOrNull()?.first) + sessions.map { it.kind })
            // The list ends above the dock's rounded lower corners: below them a message would show in the gap beside it.
            val foot = HOME_CORNER
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).padding(bottom = below + foot).lensSource(lens).fadesAtTop(list),
                state = list,
                reverseLayout = true,
                verticalArrangement = Arrangement.spacedBy(Spacing.xs, Alignment.Bottom),
                contentPadding = PaddingValues(top = Spacing.md, bottom = (dockHeight - foot + Spacing.sm).coerceAtLeast(Spacing.sm)),
            ) {
                // Newest at the bottom: the list is laid out from the bottom up.
                items(sessions, key = { it.kind }, contentType = { "session" }) { Box(glides()) { SessionLine(it) } }
                if (keyed.isEmpty()) {
                    item(key = "empty") {
                        val room = if (sessions.isEmpty()) Modifier.fillParentMaxHeight().wrapContentHeight(Alignment.CenterVertically) else Modifier
                        val hint = when {
                            !historyOn -> "So nothing is listed here."
                            pc == null -> "What you send or receive shows up here."
                            else -> "Send a file here, or share one to $APP_NAME from any app. Screen, camera and audio start from the PC."
                        }
                        EmptyState(if (historyOn) "Nothing yet" else "History is off", hint, room, Icons.Filled.History)
                    }
                }
                val shown = keyed.take(ROWS)
                // By instance: two entries that read the same are still two rows.
                val keys = IdentityHashMap<TlEntry, String>().apply { shown.forEach { put(it.second, it.first) } }
                for ((day, entries) in groupByDay(shown.map { it.second }, today, zone)) {
                    itemsIndexed(entries, key = { _, e -> keys.getValue(e) }, contentType = { _, _ -> "message" }) { i, e ->
                        Message(keys.getValue(e), e, endsRun(e, entries.getOrNull(i - 1)), zone, handler, glides())
                    }
                    item(key = "day-$day", contentType = "day") {
                        Text(day, glides().fillMaxWidth().padding(vertical = Spacing.sm), textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                    }
                }
            }
        }
        // Without a PC, or switched off, there is one thing to do, so one button.
        val dock: (@Composable () -> Unit)? = when {
            mood == Mood.Paused -> ({ DockButton("Turn on $APP_NAME", Icons.Filled.PowerSettingsNew, solid = true, Modifier.fillMaxWidth(), turnOn) })
            pair != null -> ({ DockButton("Pair a PC", Icons.Filled.QrCodeScanner, solid = true, Modifier.fillMaxWidth(), pair) })
            pc != null -> ({ Composer(pc, draft, onDraft, canSend, sendFiles, sendClipboard, sendDraft) })
            else -> null
        }
        if (dock != null) {
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .padding(bottom = below)
                    .onSizeChanged { dockHeight = with(density) { it.height.toDp() } }
                    .fillMaxWidth()
                    // The tab bar right below casts the one shadow (THEME-FINAL rule 1): two of them ran together into a smear.
                    .pane(HOME_CORNER, Tier.Floating, shadow = false)
                    .lens(lens, HOME_CORNER, TINT_BUTTONS)
                    .padding(Spacing.sm),
            ) { dock() }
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

/** The rows fade out under the head instead of being cut. At the oldest row nothing is hidden, so nothing fades. */
private fun Modifier.fadesAtTop(list: LazyListState): Modifier = this
    .graphicsLayer { compositingStrategy = if (list.canScrollForward) CompositingStrategy.Offscreen else CompositingStrategy.Auto }
    .drawWithContent {
        drawContent()
        if (list.canScrollForward) {
            val reach = Spacing.xl.toPx()
            drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.Black), 0f, reach), size = Size(size.width, reach), blendMode = BlendMode.DstIn)
        }
    }

/** Which PC, in what state, and the way to its files. */
@Composable
private fun Head(pc: String?, status: String, mood: Mood, passing: () -> Passing?, onTransfers: (() -> Unit)?) {
    val colors = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(top = Spacing.sm).pane(HOME_CORNER).padding(start = Spacing.lg, top = Spacing.md, end = Spacing.sm, bottom = Spacing.md),
        Arrangement.spacedBy(Spacing.md),
        Alignment.CenterVertically,
    ) {
        Link(mood, passing)
        Column(Modifier.weight(1f)) {
            Text(pc ?: if (mood == Mood.Connecting || mood == Mood.Paused) APP_NAME else "No PC yet", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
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
        }
        if (onTransfers != null) TextButton(onClick = onTransfers) { Text("Transfers") }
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
    val label = if (connected) "Connected" else "Not connected"
    Canvas(Modifier.size(64.dp, 40.dp).semantics { contentDescription = label }) {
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

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Message(key: String, e: TlEntry, saysTime: Boolean, zone: ZoneId, handler: EntryHandler, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    // On the phone, what went to the PC is yours.
    val mine = e.dir == TlDir.ToPc
    val ink = if (mine) colors.onPrimary else colors.onSurface
    val quiet = if (mine) ink else colors.onSurfaceVariant
    val press = remember { MutableInteractionSource() }
    val (what, more) = headline(e)
    Column(modifier.fillMaxWidth(), horizontalAlignment = if (mine) Alignment.End else Alignment.Start) {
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
            Column {
                Text(what, color = ink, style = MaterialTheme.typography.titleSmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                if (more != null) Text(more, color = quiet, style = MaterialTheme.typography.bodySmall)
            }
            RelayMenu(expanded = menu, onDismiss = { menu = false }) {
                entryActions(e).forEach { a ->
                    DropdownMenuItem(
                        text = { Text(actionLabel(a), color = if (a == EntryAction.Delete) colors.error else Color.Unspecified) },
                        onClick = { menu = false; handler.act(key, e, a) },
                    )
                }
            }
        }
        if (saysTime) {
            val time = clockText(e.at, zone, android.text.format.DateFormat.is24HourFormat(ctx), LocalConfiguration.current.locales[0])
            Text("${if (mine) "Sent" else "Received"}, $time", Modifier.padding(horizontal = Spacing.sm).padding(top = Spacing.xs, bottom = Spacing.sm), color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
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
    sendFiles: () -> Unit,
    sendClipboard: () -> Unit,
    send: () -> Unit,
) {
    // The field stands 56 dp at one line: the buttons sit at its middle, and at its foot as it grows.
    val button = Modifier.padding(bottom = Spacing.xs).size(48.dp)
    Row(horizontalArrangement = Arrangement.spacedBy(Spacing.xs), verticalAlignment = Alignment.Bottom) {
        IconButton(onClick = sendFiles, enabled = canSend, modifier = button) { Icon(Icons.Filled.Add, "Send files") }
        TextField(
            value = draft,
            onValueChange = onDraft,
            placeholder = { Text("Message $pc", maxLines = 1, overflow = TextOverflow.Ellipsis) },
            maxLines = 5,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
            shape = RoundedCornerShape(HOME_CORNER - Spacing.sm),
            colors = TextFieldDefaults.colors(
                focusedContainerColor = cardColor(),
                unfocusedContainerColor = cardColor(),
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
            ),
            modifier = Modifier.weight(1f).heightIn(min = 48.dp),
        )
        IconButton(onClick = sendClipboard, enabled = canSend, modifier = button) { Icon(Icons.Filled.ContentPaste, "Send clipboard") }
        FilledIconButton(onClick = send, enabled = canSend && draft.isNotBlank(), modifier = button) {
            Icon(Icons.AutoMirrored.Filled.Send, "Send message")
        }
    }
}

/** A dock button, one line; with no [onClick] it is drawn disabled. */
@Composable
private fun DockButton(label: String, icon: ImageVector, solid: Boolean, modifier: Modifier, onClick: (() -> Unit)?) {
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(HOME_CORNER - Spacing.sm)
    val press = remember { MutableInteractionSource() }
    val ink = when {
        onClick == null -> colors.onSurfaceVariant
        solid -> colors.onPrimary
        else -> colors.onSurface
    }
    Row(
        modifier
            .settles(press)
            .heightIn(min = 48.dp)
            .clip(shape)
            // A disabled button is never solid: its grey words would vanish into the fill.
            .background(if (solid && onClick != null) colors.primary else colors.surface.copy(alpha = BUTTON_FILL))
            .then(if (solid && onClick != null) Modifier else Modifier.border(1.dp, colors.outlineVariant, shape))
            .clickable(press, ripple(), enabled = onClick != null, role = Role.Button) { onClick?.invoke() }
            .padding(horizontal = Spacing.sm),
        Arrangement.spacedBy(Spacing.sm, Alignment.CenterHorizontally),
        Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(20.dp), tint = ink)
        Text(label, color = ink, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
    }
}
