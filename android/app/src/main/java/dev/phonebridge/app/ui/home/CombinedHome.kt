package dev.phonebridge.app.ui.home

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
import dev.phonebridge.app.ui.components.LocalLens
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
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
    pc: String,
    status: String,
    mood: Mood,
    passing: Float?,
    keyed: List<Pair<String, TlEntry>>,
    historyOn: Boolean,
    now: Long,
    handler: EntryHandler,
    sessions: List<LiveSession>,
    actions: DockActions,
    canSend: Boolean,
    turnOn: () -> Unit,
    onTransfers: () -> Unit,
    needs: (@Composable () -> Unit)?,
) {
    val colors = MaterialTheme.colorScheme
    val connected = mood == Mood.On || mood == Mood.Sending
    val barInset = LocalBarInset.current
    val lens = LocalLens.current
    val density = LocalDensity.current
    var dockHeight by remember { mutableStateOf(0.dp) }
    BoxWithConstraints(Modifier.fillMaxSize().statusBarsPadding().padding(horizontal = 12.dp)) {
        // The drawn PC gives way first: to the card that needs attention, and on a short screen.
        val drawn = maxHeight >= if (needs != null) 760.dp else 560.dp
        Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.fillMaxWidth().padding(top = 8.dp).pane(28.dp).padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(44.dp).background(colors.primary, CircleShape), contentAlignment = Alignment.Center) {
                    Icon(Icons.Filled.Computer, null, tint = colors.onPrimary)
                }
                Column(Modifier.padding(start = 12.dp).weight(1f)) {
                    Text(pc, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.semantics { heading() })
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        val dot = Modifier.size(9.dp)
                        Box(if (connected) dot.background(colors.primary, CircleShape) else dot.border(1.5.dp, colors.onSurfaceVariant, CircleShape))
                        Text(status, style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant, maxLines = 3)
                    }
                }
                if (mood == Mood.Paused) {
                    Button(onClick = turnOn, modifier = Modifier.semantics { contentDescription = "Turn on $APP_NAME" }) { Text("Turn on") }
                } else {
                    TextButton(onClick = onTransfers) { Text("Transfers") }
                }
            }
            if (drawn) DrawnPc(pc, mood, passing, sessions.firstOrNull()?.title)
            needs?.invoke()
            val zone = ZoneId.systemDefault()
            val list = rememberLazyListState()
            // A new line at the bottom is followed: the list would otherwise hold on to what was newest before.
            LaunchedEffect(keyed.firstOrNull()?.first, sessions.map { it.title }, connected) { list.scrollToItem(0) }
            // The list ends above the dock's rounded lower corners: below them a message would show in the gap beside it.
            val foot = 28.dp
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).padding(bottom = barInset + 4.dp + foot).lensSource(lens),
                state = list,
                reverseLayout = true,
                verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.Bottom),
                contentPadding = PaddingValues(bottom = (dockHeight - foot + 8.dp).coerceAtLeast(8.dp)),
            ) {
                // Newest at the bottom: the list is laid out from the bottom up.
                items(sessions, key = { it.title }) { SessionLine(it) }
                if (mood == Mood.Off) item(key = "away") { Event("$pc is out of reach") }
                if (keyed.isEmpty()) {
                    item(key = "empty") { Event(if (historyOn) "Nothing yet. Share a photo or file to $APP_NAME from any app." else "History is off, so nothing is listed here.") }
                }
                val shown = keyed.take(ROWS)
                // By instance: two entries that read the same are still two rows.
                val keys = IdentityHashMap<TlEntry, String>().apply { shown.forEach { put(it.second, it.first) } }
                for ((day, entries) in groupByDay(shown.map { it.second }, now, zone)) {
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
                .padding(bottom = barInset + 4.dp)
                .onSizeChanged { dockHeight = with(density) { it.height.toDp() } + 4.dp }
                .fillMaxWidth()
                // The dock floats as the tab bar does: it casts the one shadow (THEME-FINAL rule 1).
                .pane(28.dp, Tier.Floating)
                .lens(lens, 28.dp, TINT_BUTTONS)
                .padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val on = canSend
            val why = when (mood) {
                Mood.Paused -> "Turn $APP_NAME on to send."
                Mood.Off -> "$pc is out of reach, so sending may fail."
                else -> null
            }
            if (why != null) Text(why, Modifier.fillMaxWidth().background(colors.surface.copy(alpha = BUTTON_FILL), RoundedCornerShape(12.dp)).padding(4.dp), textAlign = TextAlign.Center, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                DockButton("Send files", Icons.Filled.UploadFile, null, solid = true, Modifier.weight(1f), actions.sendFiles.takeIf { on })
                DockButton("Send clipboard", Icons.Filled.ContentPaste, null, solid = false, Modifier.weight(1f), actions.sendClipboard.takeIf { on })
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                DockButton("Touchpad", Icons.Filled.TouchApp, "Mouse for the PC", solid = false, Modifier.weight(1f), actions.touchpad.takeIf { on })
                val stop = actions.stopAudio
                DockButton(if (stop != null) "Stop audio" else "Phone audio", Icons.AutoMirrored.Filled.VolumeUp, if (stop != null) "Playing now" else "Start it from the PC", solid = false, Modifier.weight(1f), stop)
            }
        }
    }
}

/**
 * The PC drawn on its stand, with the contact running down to this phone. It is an outline in the text colour over the
 * page, not a slab (THEME-FINAL rule 2): only its words sit on a surface, so it never outweighs the conversation.
 */
@Composable
private fun DrawnPc(pc: String, mood: Mood, passing: Float?, session: String?) {
    val colors = MaterialTheme.colorScheme
    val connected = mood == Mood.On || mood == Mood.Sending
    val edge = colors.onSurface.copy(alpha = 0.35f)
    val title = when {
        mood == Mood.Paused -> "$APP_NAME is off"
        mood == Mood.Connecting -> "Connecting…"
        !connected -> "Out of reach"
        passing != null -> "Moving ${(passing * 100).toInt()}%"
        session != null -> session
        else -> "Ready"
    }
    val sub = when {
        mood == Mood.Paused -> "Your PC cannot reach this phone."
        connected && passing == null && session == null -> "Screen and camera start from the PC"
        else -> null
    }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            Modifier
                .fillMaxWidth(0.86f)
                .heightIn(min = 92.dp)
                .border(1.5.dp, edge, RoundedCornerShape(20.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                Modifier.padding(8.dp).pane(14.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(title, color = colors.onSurface, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
                if (sub != null) {
                    Text(sub, color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
                }
            }
        }
        // The stand, and the wire from this phone to it.
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(40.dp).pane(12.dp), contentAlignment = Alignment.Center) { Icon(Icons.Filled.PhoneAndroid, "This phone", tint = colors.onSurface) }
            val ink = if (connected) colors.primary else colors.outline
            val label = if (connected) "Connected to $pc" else "Not connected to $pc"
            Canvas(Modifier.weight(1f).height(40.dp).semantics { contentDescription = label }) {
                val y = size.height / 2
                val end = size.width * 0.52f
                if (connected) {
                    drawLine(ink, Offset(0f, y), Offset(end, y), 3.dp.toPx(), StrokeCap.Round)
                } else {
                    val mid = end / 2
                    val gap = 12.dp.toPx()
                    drawLine(ink, Offset(0f, y), Offset(mid - gap, y), 2.dp.toPx(), StrokeCap.Round)
                    drawLine(ink, Offset(mid - gap, y), Offset(mid + gap * 0.7f, y - gap * 0.8f), 2.dp.toPx(), StrokeCap.Round)
                    drawLine(ink, Offset(mid + gap, y), Offset(end, y), 2.dp.toPx(), StrokeCap.Round)
                }
                if (connected && passing != null) drawCircle(ink, 6.dp.toPx(), Offset(end * passing.coerceIn(0f, 1f), y))
                // Neck and foot, under the middle of the screen (the disc took 40dp on the left).
                val cx = (size.width + 40.dp.toPx()) / 2 - 40.dp.toPx()
                drawRect(edge, Offset(cx - 6.dp.toPx(), 0f), Size(12.dp.toPx(), y))
                drawRoundRect(edge, Offset(cx - 48.dp.toPx(), y - 3.dp.toPx()), Size(96.dp.toPx(), 9.dp.toPx()), CornerRadius(6.dp.toPx()))
            }
        }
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
                .then(if (mine) Modifier.clip(RoundedCornerShape(20.dp)).background(colors.primary) else Modifier.pane(20.dp))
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

/** A system event, centred in the conversation. */
@Composable
private fun Event(text: String) {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Text(text, Modifier.pane(18.dp).padding(horizontal = 14.dp, vertical = 8.dp), style = MaterialTheme.typography.labelLarge, textAlign = TextAlign.Center)
    }
}

@Composable
private fun SessionLine(s: LiveSession) {
    Row(Modifier.fillMaxWidth().pane(20.dp).padding(start = 14.dp, top = 4.dp, bottom = 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(s.title, style = MaterialTheme.typography.titleSmall)
            Text(s.body, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        TextButton(onClick = s.onStop) { Text("Stop") }
    }
}

/** A dock button; with no [onClick] it is drawn disabled and says why in [sub]. */
@Composable
private fun DockButton(label: String, icon: ImageVector, sub: String?, solid: Boolean, modifier: Modifier, onClick: (() -> Unit)?) {
    val colors = MaterialTheme.colorScheme
    val ink = when {
        onClick == null -> colors.onSurfaceVariant
        solid -> colors.onPrimary
        else -> colors.onSurface
    }
    Column(
        modifier
            .heightIn(min = 52.dp)
            .clip(RoundedCornerShape(26.dp))
            // A disabled button is never solid: its grey words would vanish into the fill.
            .background(if (solid && onClick != null) colors.primary else colors.surface.copy(alpha = BUTTON_FILL))
            .border(1.dp, colors.outlineVariant, RoundedCornerShape(26.dp))
            .clickable(enabled = onClick != null, role = Role.Button) { onClick?.invoke() }
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Icon(icon, null, Modifier.size(20.dp), tint = ink)
            Text(label, color = ink, style = MaterialTheme.typography.titleSmall, textAlign = TextAlign.Center)
        }
        if (sub != null) Text(sub, color = ink, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
    }
}
