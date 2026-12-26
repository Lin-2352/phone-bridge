package dev.phonebridge.app.ui.timeline

import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.FilterChip
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import dev.phonebridge.app.ui.components.RelayButton
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.phonebridge.app.Radius
import dev.phonebridge.app.RelayDialog
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.ui.OnTabAgain
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.underBarPadding
import dev.phonebridge.app.ui.components.Part
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.RelayRow
import dev.phonebridge.app.ui.components.RelaySnackbarHost
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.RelayTextField
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.animationsEnabled
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.components.pageRows
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.glides
import dev.phonebridge.app.ui.rememberNow
import dev.phonebridge.app.ui.rememberToday
import java.time.ZoneId

/** A day with its entries, each with its [keyedEntries] key (unique, survives new entries at the top). */
private class Day(val label: String, val isToday: Boolean, val key: String, val dayKey: String, val rows: List<Pair<String, TlEntry>>)

private fun days(keyed: List<Pair<String, TlEntry>>, now: Long, zone: ZoneId): List<Day> {
    val seenDays = HashMap<String, Int>()
    val rows = keyed.iterator()
    return groupByDay(keyed.map { it.second }, now, zone).map { (label, group) ->
        Day(
            label,
            label == "Today",
            // Unique even if a day repeats (clock went backwards).
            "h:$label#${seenDays.merge(label, 1, Int::plus)}",
            // What the user opened or closed is remembered per calendar day, so a new "Today" starts fresh.
            dayKey(group.first().at, zone),
            // The days keep the list's order.
            group.map { rows.next() },
        )
    }
}

@Composable
@OptIn(ExperimentalFoundationApi::class, androidx.compose.material3.ExperimentalMaterial3Api::class)
fun TimelineTab() {
    val ctx = LocalContext.current
    val snack = remember { SnackbarHostState() }
    val handler = rememberEntryHandler(snack)
    val entries by Timeline.entries.collectAsState()
    val historyOn by Timeline.historyOn.collectAsState()
    var confirmOff by rememberSaveable { mutableStateOf(false) }
    var confirmClear by rememberSaveable { mutableStateOf(false) }
    var menu by rememberSaveable { mutableStateOf(false) }
    // Bumped when the date, time or time zone changes, and on resume, so "Today" and the clock times are redrawn.
    var dayTick by remember { mutableIntStateOf(0) }
    DisposableEffect(ctx) {
        val r = object : BroadcastReceiver() {
            override fun onReceive(c: Context?, i: Intent?) { dayTick++ }
        }
        val f = IntentFilter().apply {
            addAction(Intent.ACTION_DATE_CHANGED)
            addAction(Intent.ACTION_TIMEZONE_CHANGED)
            addAction(Intent.ACTION_TIME_CHANGED)
        }
        ctx.registerReceiver(r, f)
        onDispose { ctx.unregisterReceiver(r) }
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val o = LifecycleEventObserver { _, ev -> if (ev == Lifecycle.Event.ON_RESUME) dayTick++ }
        lifecycle.addObserver(o)
        onDispose { lifecycle.removeObserver(o) }
    }
    val zone = ZoneId.systemDefault()
    // What the user opened or closed, by day label; survives rotation. Days not in it follow the default rule.
    var overrides by rememberSaveable(
        stateSaver = listSaver<Map<String, Boolean>, String>(
            save = { m -> m.flatMap { listOf(it.key, it.value.toString()) } },
            restore = { l -> l.chunked(2).associate { it[0] to (it[1] == "true") } },
        ),
    ) { mutableStateOf(emptyMap<String, Boolean>()) }
    val animate = remember { animationsEnabled(ctx) }
    val lit = LocalLit.current
    val list = rememberLazyListState()
    OnTabAgain { list.animateScrollToItem(0) }
    // "Today" follows the clock Home uses: at midnight the rows move to "Yesterday" without a restart. Only a new
    // local day regroups the list, not every tick.
    val today by rememberToday(rememberNow(), zone)
    var query by rememberSaveable { mutableStateOf("") }
    var filter by rememberSaveable { mutableStateOf(HistoryFilter.All) }
    var picked by rememberSaveable(
        stateSaver = listSaver<Set<String>, String>(save = { it.toList() }, restore = { it.toSet() }),
    ) { mutableStateOf(emptySet<String>()) }
    // Keyed over the whole list, so a row keeps its key whatever is searched for.
    val keyed = remember(entries) { keyedEntries(entries) }
    val found = remember(keyed, filter, query) { keyed.filter { historyMatches(it.second, filter, query) } }
    val grouped = remember(found, dayTick, today, zone) { days(found, today, zone) }
    val rows = remember(grouped) { grouped.flatMap { it.rows } }
    // What a search or a filter hides is not acted on.
    val chosen = selectedRows(rows, picked)
    androidx.activity.compose.BackHandler(chosen.isNotEmpty()) { picked = emptySet() }

    fun expandedOf(d: Day, count: Int) = isDayExpanded(d.dayKey, d.isToday, count, overrides)

    Scaffold(
        containerColor = dev.phonebridge.app.ui.components.pageColor(),
        topBar = {
            if (chosen.isNotEmpty()) RelayTopBar(
                title = "${chosen.size} selected",
                actions = {
                    IconButton(onClick = { picked = emptySet() }) { Icon(Icons.Filled.Close, "Stop selecting") }
                    IconButton(onClick = { handler.shareAll(chosen.map { it.second }); picked = emptySet() }) { Icon(Icons.Filled.Share, "Share selected") }
                    IconButton(onClick = { handler.deleteAll(chosen.map { it.second }); picked = emptySet() }) { Icon(Icons.Filled.Delete, "Delete selected") }
                },
            ) else RelayTopBar(
                title = "History",
                actions = {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "More") }
                    RelayMenu(expanded = menu, onDismiss = { menu = false }) {
                        if (lit) {
                            DropdownMenuItem(
                                text = { Text("Keep history") },
                                // On and off are told by the tick, and said as such. Off asks first: it deletes.
                                modifier = Modifier.semantics { stateDescription = if (historyOn) "On" else "Off" },
                                trailingIcon = if (historyOn) ({ Icon(Icons.Filled.Check, null) }) else null,
                                onClick = { menu = false; if (historyOn) confirmOff = true else Timeline.setEnabled(true) },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text("Clear history") },
                            enabled = entries.isNotEmpty(),
                            onClick = { menu = false; confirmClear = true },
                        )
                        val allOpen = allDaysExpanded(grouped.map { it.dayKey to it.isToday }, overrides)
                        DropdownMenuItem(
                            text = { Text(if (allOpen) "Collapse all" else "Expand all") },
                            enabled = grouped.isNotEmpty(),
                            onClick = { menu = false; overrides = setAllDays(grouped.map { it.dayKey }, !allOpen) },
                        )
                    }
                },
            )
        },
        snackbarHost = { RelaySnackbarHost(snack) },
    ) { pad ->
        LazyColumn(
            Modifier.padding(pad).fillMaxSize().pageRows { list.canScrollBackward },
            list,
            if (lit) underBarPadding(start = Spacing.lg, end = Spacing.lg) { it.room } else PaddingValues(0.dp),
        ) {
            // The Relay look keeps this switch in the menu: it is set once, and the page is for the list.
            if (!lit) item(key = "keep") {
                RelayCard {
                    RelayRow(
                        title = "Keep history",
                        supporting = "Remember what you send and receive here",
                        checked = historyOn,
                        onChecked = { on ->
                            if (on) {
                                Timeline.setEnabled(true)
                            } else {
                                confirmOff = true // stays on until confirmed
                            }
                        },
                    )
                }
            }
            if (entries.isNotEmpty()) item(key = "search") {
                SearchAndFilters(query, { query = it }, filter, { filter = it }, Modifier.padding(horizontal = if (lit) 0.dp else Spacing.lg))
            }
            if (entries.isNotEmpty() && grouped.isEmpty()) {
                item(key = "none") { EmptyState("Nothing matches") }
            }
            if (entries.isEmpty()) {
                item(key = "empty") {
                    if (lit) {
                        val (title, hint) = titleAndHint(emptyText(historyOn))
                        EmptyState(
                            title, hint, Modifier.fillParentMaxHeight().wrapContentHeight(Alignment.CenterVertically), Icons.Filled.History, margin = 0.dp,
                            action = if (historyOn) null else ({ RelayButton(onClick = { Timeline.setEnabled(true) }) { Text("Turn on") } }),
                        )
                    } else {
                        EmptyState(emptyText(historyOn))
                    }
                }
            }
            for (day in grouped) {
                val isOpen = expandedOf(day, grouped.size)
                val header: @Composable () -> Unit = {
                    DayHeader(day.label, day.rows.size, isOpen, animate) { overrides = toggleDay(overrides, day.dayKey, isOpen) }
                }
                // In the Relay look a day is one card, from its heading to its last row. A heading that sticks needs a band of
                // its own colour to hide the rows below it; on the wallpaper it scrolls along.
                if (lit) item(key = day.key, contentType = "header") {
                    Box(glides().padding(top = Spacing.md).pane(Radius.hero, part = if (isOpen) Part.Top else Part.Whole)) { header() }
                }
                else stickyHeader(key = day.key, contentType = "header") { header() }
                if (isOpen) {
                    itemsIndexed(day.rows, key = { _, it -> it.first }, contentType = { _, _ -> "row" }) { i, (key, e) ->
                        val row: @Composable (Modifier) -> Unit = { at ->
                            Swiped(key, { handler.act(key, e, EntryAction.Delete) }, at) {
                                EntryRow(
                                    e, zone, onTap = { handler.tap(key, e) }, onAction = { handler.act(key, e, it) },
                                    onSelect = { picked = toggled(picked, key) }, selecting = chosen.isNotEmpty(), selected = key in picked,
                                )
                            }
                        }
                        if (lit) {
                            Column(glides().pane(Radius.hero, part = if (i == day.rows.lastIndex) Part.Bottom else Part.Middle)) {
                                RowDivider(inset = i > 0)
                                row(Modifier)
                            }
                        } else {
                            Box(if (animate) Modifier.animateItem() else Modifier) { row(Modifier.padding(horizontal = Spacing.lg, vertical = Spacing.xs)) }
                        }
                    }
                }
            }
        }
    }

    EntryDetails(handler, rows, zone)
    if (confirmOff) {
        RelayDialog(
            title = "Turn off history?",
            onDismissRequest = { confirmOff = false },
            confirmText = "Turn off",
            onConfirm = {
                Timeline.setEnabled(false)
                confirmOff = false
            },
            dismissText = "Cancel",
            destructive = true,
        ) { Text("This deletes the history on this phone.") }
    }
    if (confirmClear) {
        RelayDialog(
            title = "Clear history?",
            onDismissRequest = { confirmClear = false },
            confirmText = "Clear",
            onConfirm = {
                Timeline.clear()
                confirmClear = false
            },
            dismissText = "Cancel",
            destructive = true,
        ) { Text("This deletes the history on this phone.") }
    }
}

/** The search box and the five filters above the list. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun SearchAndFilters(query: String, onQuery: (String) -> Unit, filter: HistoryFilter, onFilter: (HistoryFilter) -> Unit, modifier: Modifier) {
    Column(modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            RelayTextField(query, onQuery, Modifier.weight(1f), placeholder = { Text("Search history") }, singleLine = true)
            if (query.isNotEmpty()) IconButton(onClick = { onQuery("") }) { Icon(Icons.Filled.Close, "Clear search") }
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), Arrangement.spacedBy(Spacing.sm)) {
            HistoryFilter.entries.forEach { f -> FilterChip(selected = f == filter, onClick = { onFilter(f) }, label = { Text(f.label) }) }
        }
    }
}

/** A swipe either way takes the row out of the history; the snackbar's Undo brings it back. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
internal fun Swiped(key: String, onGone: () -> Unit, modifier: Modifier, row: @Composable () -> Unit) {
    androidx.compose.runtime.key(key) {
        val state = rememberSwipeToDismissBoxState()
        LaunchedEffect(state) {
            androidx.compose.runtime.snapshotFlow { state.currentValue }.collect {
                if (it == SwipeToDismissBoxValue.Settled) return@collect
                // Settled before it goes: the list keeps this state by key, and Undo would bring the row back swiped.
                state.snapTo(SwipeToDismissBoxValue.Settled)
                onGone()
            }
        }
        SwipeToDismissBox(state, backgroundContent = {}, modifier = modifier) { row() }
    }
}

@Composable
private fun DayHeader(label: String, count: Int, expanded: Boolean, animate: Boolean, onToggle: () -> Unit) {
    val turn by animateFloatAsState(if (expanded) 0f else -90f, tween(if (animate) 150 else 0), label = "day chevron")
    // Opaque where it sticks, so rows scroll under it. The whole row is the 48 dp target.
    Surface(Modifier.fillMaxWidth(), color = pageColor(MaterialTheme.colorScheme.surface)) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClick = onToggle)
                .semantics(mergeDescendants = true) { stateDescription = if (expanded) "Expanded" else "Collapsed" }
                .padding(start = Spacing.xl, end = Spacing.xl),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(Spacing.sm),
        ) {
            Icon(Icons.Filled.KeyboardArrowDown, null, Modifier.size(20.dp).rotate(turn), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(label, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f))
            Text(itemCountText(count), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
