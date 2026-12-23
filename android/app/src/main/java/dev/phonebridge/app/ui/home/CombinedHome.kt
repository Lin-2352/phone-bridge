package dev.phonebridge.app.ui.home

import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.UploadFile
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.ui.LocalBarInset
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLens
import dev.phonebridge.app.ui.components.Mark
import dev.phonebridge.app.ui.components.TINT_BUTTONS
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.lens
import dev.phonebridge.app.ui.components.lensSource
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.timeline.EntryAction
import dev.phonebridge.app.ui.timeline.TapAction
import dev.phonebridge.app.ui.timeline.actionLabel
import dev.phonebridge.app.ui.timeline.entryActions
import dev.phonebridge.app.ui.timeline.tapAction
import java.util.IdentityHashMap
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.summary
import dev.phonebridge.app.ui.components.cardColor
import dev.phonebridge.app.ui.components.glass
import dev.phonebridge.app.ui.components.glassOn
import dev.phonebridge.app.ui.timeline.EntryHandler
import dev.phonebridge.app.ui.timeline.clockText
import dev.phonebridge.app.ui.timeline.groupByDay
import java.time.ZoneId

/** A running session shown in the conversation, with its Stop. */
class LiveSession(val title: String, val body: String, val onStop: () -> Unit)

/** What the send dock does; [stopAudio] is null while no audio is shared. */
class DockActions(val sendFiles: () -> Unit, val sendClipboard: () -> Unit, val touchpad: () -> Unit, val stopAudio: (() -> Unit)?)

/** The one margin of the page: the head, the dock and the tab bar share both edges. */
val HOME_MARGIN = Spacing.lg

/** The corner the head, the dock and the tab bar share. */
val HOME_CORNER = Radius.hero

/** How much of its own surface a dock button lays on the glass. */
internal const val BUTTON_FILL = 0.55f

/** The most history rows the conversation holds; History has the rest. */
private const val ROWS = 30

@Composable
private fun Modifier.pane(corner: androidx.compose.ui.unit.Dp, tier: Tier = Tier.Content): Modifier =
    glass(corner, tier).clip(RoundedCornerShape(corner)).background(if (glassOn()) Color.Transparent else cardColor())

/**
 * The combined Home of the Relay look (spike, round five): the head bar, the PC drawn on its stand with the
 * contact to this phone, what passed as a conversation, and the send dock. The conversation runs to the bottom
 * of the screen, under the dock and the tab bar, for the glass to show it.
 */
@Composable
fun CombinedHome(
    pc: String?,
    status: String,
    mood: Mood,
    outOfReach: Boolean,
    /** How far the file on its way is, read only where it is drawn. */
    passing: () -> Float?,
    keyed: List<Pair<String, TlEntry>>,
    historyOn: Boolean,
    /** The start of the day it is now. */
    today: Long,
    handler: EntryHandler,
    sessions: List<LiveSession>,
    actions: DockActions,
    canSend: Boolean,
    turnOn: () -> Unit,
    /** Set when no PC is paired. */
    pair: (() -> Unit)?,
    onTransfers: () -> Unit,
    needs: (@Composable () -> Unit)?,
) {
    val colors = MaterialTheme.colorScheme
    val connected = mood == Mood.On || mood == Mood.Sending
    val barInset = LocalBarInset.current
    val lens = LocalLens.current
    val density = LocalDensity.current
    var dockHeight by remember { mutableStateOf(0.dp) }
    BoxWithConstraints(Modifier.fillMaxSize().statusBarsPadding().padding(horizontal = HOME_MARGIN)) {
        // The drawn PC gives way first: to the card that needs attention, and on a short screen.
        val drawn = maxHeight >= if (needs != null) 760.dp else 560.dp
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
            Row(Modifier.fillMaxWidth().padding(top = Spacing.sm).pane(HOME_CORNER).padding(start = Spacing.lg, top = Spacing.md, end = Spacing.sm, bottom = Spacing.md), verticalAlignment = Alignment.CenterVertically) {
                Mark(Icons.Filled.Computer)
                Column(Modifier.padding(start = Spacing.md).weight(1f)) {
                    Text(pc ?: if (pair != null) "No PC yet" else APP_NAME, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        // On the first line, also when a reason follows under it.
                        val line = with(density) { MaterialTheme.typography.bodyMedium.lineHeight.toDp() }
                        val dot = Modifier.padding(top = (line - 8.dp) / 2).size(8.dp)
                        Box(if (connected) dot.background(colors.primary, CircleShape) else dot.border(1.5.dp, colors.onSurfaceVariant, CircleShape))
                        Text(status, style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant, maxLines = 3)
                    }
                }
                if (mood == Mood.Paused) {
                    Button(onClick = turnOn, modifier = Modifier.semantics { contentDescription = "Turn on $APP_NAME" }) { Text("Turn on") }
                } else if (pair != null) {
                    Button(onClick = pair, modifier = Modifier.padding(end = Spacing.sm)) { Text("Pair a PC") }
                } else {
                    TextButton(onClick = onTransfers) { Text("Transfers") }
                }
            }
            if (drawn) DrawnPc(pc, pair != null, mood, outOfReach, passing, sessions.firstOrNull()?.title)
            needs?.invoke()
            val zone = ZoneId.systemDefault()
            val list = rememberLazyListState()
            // A new line at the bottom is followed: the list would otherwise hold on to what was newest before.
            LaunchedEffect(keyed.firstOrNull()?.first, sessions.map { it.title }, connected) { list.scrollToItem(0) }
            // The list ends above the dock's rounded lower corners: below them a message would show in the gap beside it.
            val foot = HOME_CORNER
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).padding(bottom = barInset + foot).lensSource(lens),
                state = list,
                reverseLayout = true,
                verticalArrangement = Arrangement.spacedBy(Spacing.sm, Alignment.Bottom),
                contentPadding = PaddingValues(bottom = (dockHeight - foot + Spacing.sm).coerceAtLeast(Spacing.sm)),
            ) {
                // Newest at the bottom: the list is laid out from the bottom up.
                items(sessions, key = { it.title }) { SessionLine(it) }
                if (keyed.isEmpty()) {
                    item(key = "empty") {
                        val room = if (sessions.isEmpty()) Modifier.fillParentMaxHeight().wrapContentHeight(Alignment.CenterVertically) else Modifier
                        EmptyState(if (historyOn) "Nothing yet" else "History is off", if (historyOn && pair != null) "What you send or receive shows up here." else if (historyOn) "Share a photo or file to $APP_NAME from any app." else "So nothing is listed here.", room, Icons.Filled.History)
                    }
                }
                val shown = keyed.take(ROWS)
                // By instance: two entries that read the same are still two rows.
                val keys = IdentityHashMap<TlEntry, String>().apply { shown.forEach { put(it.second, it.first) } }
                for ((day, entries) in groupByDay(shown.map { it.second }, today, zone)) {
                    items(entries, key = { keys.getValue(it) }) { e -> Message(keys.getValue(e), e, zone, handler) }
                    item(key = "day-$day") {
                        Text(day, Modifier.fillMaxWidth(), textAlign = TextAlign.Center, style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                    }
                }
            }
        }
        Column(
            Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = barInset)
                .onSizeChanged { dockHeight = with(density) { it.height.toDp() } }
                .fillMaxWidth()
                // The dock floats as the tab bar does: it casts the one shadow (THEME-FINAL rule 1).
                .pane(HOME_CORNER, Tier.Floating)
                .lens(lens, HOME_CORNER, TINT_BUTTONS)
                .padding(Spacing.sm),
            verticalArrangement = Arrangement.spacedBy(Spacing.sm),
        ) {
            val on = canSend
            val why = when {
                mood == Mood.Paused -> "Turn $APP_NAME on to send."
                outOfReach -> "$pc is out of reach, so sending may fail."
                else -> null
            }
            if (why != null) Text(why, Modifier.fillMaxWidth().background(colors.surface.copy(alpha = BUTTON_FILL), RoundedCornerShape(Radius.chip)).padding(Spacing.xs), textAlign = TextAlign.Center, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            Row(horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                DockButton("Send files", Icons.Filled.UploadFile, null, solid = true, Modifier.weight(1f), actions.sendFiles.takeIf { on })
                DockButton("Send clipboard", Icons.Filled.ContentPaste, null, solid = false, Modifier.weight(1f), actions.sendClipboard.takeIf { on })
            }
            Row(horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                DockButton("Touchpad", Icons.Filled.TouchApp, null, solid = false, Modifier.weight(1f), actions.touchpad.takeIf { on })
                val stop = actions.stopAudio
                DockButton(if (stop != null) "Stop audio" else "Phone audio", Icons.AutoMirrored.Filled.VolumeUp, "Start it from the PC".takeIf { stop == null }, solid = false, Modifier.weight(1f), stop)
            }
        }
    }
}

/**
 * The PC drawn on its stand over this phone, one centred column. It is an outline in the text colour over the page, not
 * a slab, so it never outweighs the conversation, and the wire between the two crosses nothing.
 */
@Composable
private fun DrawnPc(pc: String?, unpaired: Boolean, mood: Mood, outOfReach: Boolean, moving: () -> Float?, session: String?) {
    val passing = moving()
    val colors = MaterialTheme.colorScheme
    val connected = mood == Mood.On || mood == Mood.Sending
    val edge = colors.onSurface.copy(alpha = 0.35f)
    val title = when {
        mood == Mood.Paused -> "$APP_NAME is off"
        mood == Mood.Connecting -> "Connecting…"
        outOfReach -> "Out of reach"
        unpaired -> "No PC yet"
        !connected -> "Not connected"
        passing != null -> "Moving ${(passing * 100).toInt()}%"
        session != null -> session
        else -> "Ready"
    }
    val sub = when {
        mood == Mood.Paused -> "Your PC cannot reach this phone."
        unpaired -> "On your PC, open $APP_NAME\nand choose Pair a phone"
        connected && passing == null && session == null -> "Screen, camera and audio\nstart from the PC"
        else -> null
    }
    Column(Modifier.fillMaxWidth().padding(top = Spacing.sm), horizontalAlignment = Alignment.CenterHorizontally) {
        Column(
            Modifier
                .widthIn(max = 260.dp)
                .fillMaxWidth()
                .heightIn(min = 88.dp)
                .border(1.5.dp, edge, RoundedCornerShape(Radius.card))
                .padding(Spacing.md),
            Arrangement.Center,
            Alignment.CenterHorizontally,
        ) {
            Text(title, color = colors.onSurface, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
            if (sub != null) {
                Text(sub, color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
            }
        }
        Box(Modifier.size(12.dp, 8.dp).background(edge))
        Box(Modifier.size(72.dp, 4.dp).background(edge, RoundedCornerShape(2.dp)))
        val ink = if (connected) colors.primary else colors.outline
        val label = if (connected) "Connected to $pc" else "Not connected to ${pc ?: "a PC"}"
        Canvas(Modifier.padding(vertical = 6.dp).size(16.dp, 16.dp).semantics { contentDescription = label }) {
            val x = size.width / 2
            val wide = 3.dp.toPx()
            if (connected) {
                drawLine(ink, Offset(x, wide / 2), Offset(x, size.height - wide / 2), wide, StrokeCap.Round)
                if (passing != null) drawCircle(ink, 5.dp.toPx(), Offset(x, size.height * (1f - passing.coerceIn(0f, 1f))))
            } else {
                for (y in listOf(wide / 2, size.height - 4.dp.toPx())) drawLine(ink, Offset(x, y), Offset(x, y + 2.dp.toPx()), wide, StrokeCap.Round)
            }
        }
        Box(Modifier.size(40.dp).pane(Radius.chip), contentAlignment = Alignment.Center) { Icon(Icons.Filled.PhoneAndroid, "This phone", tint = colors.onSurface) }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Message(key: String, e: TlEntry, zone: ZoneId, handler: EntryHandler) {
    val colors = MaterialTheme.colorScheme
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    // On the phone, what went to the PC is yours.
    val mine = e.dir == TlDir.ToPc
    val ink = if (mine) colors.onPrimary else colors.onSurface
    val opens = e.uri != null && tapAction(e) == TapAction.Open
    Box(Modifier.fillMaxWidth(), contentAlignment = if (mine) Alignment.CenterEnd else Alignment.CenterStart) {
        Column(
            Modifier
                .widthIn(max = 300.dp)
                .then(if (mine) Modifier.clip(RoundedCornerShape(Radius.banner)).background(colors.primary) else Modifier.pane(Radius.banner))
                .combinedClickable(
                    onClickLabel = if (opens) "Open" else "Show details",
                    onClick = { handler.tap(key, e) },
                    onLongClickLabel = "Show actions",
                    onLongClick = { menu = true },
                )
                .padding(horizontal = 14.dp, vertical = 10.dp),
        ) {
            Text(summary(e), color = ink, style = MaterialTheme.typography.titleSmall, maxLines = 3, overflow = TextOverflow.Ellipsis)
            val locale = androidx.compose.ui.platform.LocalConfiguration.current.locales[0]
            val time = clockText(e.at, zone, android.text.format.DateFormat.is24HourFormat(ctx), locale)
            Text("${if (mine) "Sent" else "Received"}, $time", color = if (mine) ink else colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall)
            if (opens) TextButton(onClick = { handler.act(key, e, EntryAction.Open) }) { Text("Open", color = if (mine) ink else colors.primary) }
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
}

@Composable
private fun SessionLine(s: LiveSession) {
    Row(Modifier.fillMaxWidth().pane(Radius.banner).padding(start = 14.dp, top = Spacing.xs, bottom = Spacing.xs, end = Spacing.xs), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(s.title, style = MaterialTheme.typography.titleSmall)
            Text(s.body, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        TextButton(onClick = s.onStop) { Text("Stop") }
    }
}

/** A dock button, one line; with no [onClick] it is drawn disabled, and a screen reader hears [why]. */
@Composable
private fun DockButton(label: String, icon: ImageVector, why: String?, solid: Boolean, modifier: Modifier, onClick: (() -> Unit)?) {
    val colors = MaterialTheme.colorScheme
    val shape = RoundedCornerShape(HOME_CORNER - Spacing.sm)
    val ink = when {
        onClick == null -> colors.onSurfaceVariant
        solid -> colors.onPrimary
        else -> colors.onSurface
    }
    Row(
        modifier
            .heightIn(min = 48.dp)
            .clip(shape)
            // A disabled button is never solid: its grey words would vanish into the fill.
            .background(if (solid && onClick != null) colors.primary else colors.surface.copy(alpha = BUTTON_FILL))
            .then(if (solid && onClick != null) Modifier else Modifier.border(1.dp, colors.outlineVariant, shape))
            .clickable(enabled = onClick != null, role = Role.Button) { onClick?.invoke() }
            .semantics { if (why != null) stateDescription = why }
            .padding(horizontal = Spacing.sm),
        Arrangement.spacedBy(Spacing.sm, Alignment.CenterHorizontally),
        Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(20.dp), tint = ink)
        Text(label, color = ink, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
    }
}
