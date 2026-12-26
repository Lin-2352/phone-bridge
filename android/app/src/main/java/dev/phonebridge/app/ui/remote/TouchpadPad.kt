package dev.phonebridge.app.ui.remote

import dev.phonebridge.app.ui.components.bigText
import dev.phonebridge.app.ui.components.RelayTonalButton
import dev.phonebridge.app.ui.components.RelayButton
import android.os.SystemClock
import android.util.Log
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardHide
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.phonebridge.app.ui.components.paneCorner
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.pageColor
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.timeline.titleAndHint
import kotlin.math.hypot
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbInput

private const val TAG = "PhoneBridge"

/** PC pixels per accessibility move action. */
private const val PAD_STEP = 60

/** The pointer speeds to choose from, slowest first ([dev.phonebridge.app.Prefs.pointerSpeed] is the place in this list). */
private val SPEEDS = listOf("Slower" to 0.65f, "Normal" to 1f, "Faster" to 1.5f)

/** PC set-1 scan codes for the keys the phone keyboard cannot type. */
private object Scan {
    const val ESC = 0x01
    const val BACKSPACE = 0x0E
    const val TAB = 0x0F
    const val ENTER = 0x1C
    const val UP = 0xE048
    const val LEFT = 0xE04B
    const val RIGHT = 0xE04D
    const val DOWN = 0xE050
    const val WIN = 0xE05B
    const val VOL_DOWN = 0xE02E
    const val VOL_UP = 0xE030
    const val PLAY = 0xE022
}

/**
 * One input session to the paired PC, held while the owning lifecycle is started.
 * [generation] is bumped on every start and stop, so a connect from an earlier start is dropped.
 */
private class TouchpadSession(private val appContext: android.content.Context) {
    @Volatile var input: PbInput? = null
    private val generation = java.util.concurrent.atomic.AtomicInteger(0)
    var status by mutableStateOf("Connecting…")
    var phase by mutableStateOf(LinkPhase.Connecting)
    private var peerName = "your PC"
    var peerId by mutableStateOf<String?>(null)
    private var wasUp = false

    /** The PC can leave while nobody touches the pad, so no send would ever be refused. */
    fun linkChanged(link: dev.phonebridge.app.LinkState?) {
        // Only Connected: that is an open connection, and it stays so while this session is open.
        if (link == dev.phonebridge.app.LinkState.Connected) wasUp = true
        if (linkAfterLinks(phase, wasUp, link) == LinkPhase.Lost && phase != LinkPhase.Lost) lost()
    }

    private fun lost() {
        stop()
        phase = LinkPhase.Lost
        status = linkText(LinkPhase.Lost, peerName)
        Log.i(TAG, "INPUT lost")
    }

    private fun fail(text: String) {
        status = text
        phase = LinkPhase.Failed
    }

    /** Sends one input event. A refused send means the session is gone: say so and offer Retry, never keep claiming control. */
    fun send(event: (PbInput) -> Boolean) {
        val i = input ?: return
        if (event(i)) return
        if (linkAfterSend(phase, false) == LinkPhase.Lost) lost()
    }

    fun start() {
        val gen = generation.incrementAndGet()
        status = linkText(LinkPhase.Connecting, "")
        wasUp = false
        phase = LinkPhase.Connecting
        if (!Bridge.shownOn()) {
            // A shortcut can open this while Android has the service stopped: start it, as every other tap does.
            val why = dev.phonebridge.app.wakeForTap(appContext)
            if (why != null) {
                status = why
                phase = LinkPhase.Off
                return
            }
        }
        Bridge.scope.launch {
            val node = Bridge.awaitNode()
            val peer = if (node == null) null else Bridge.defaultPeer(appContext)
            if (node == null || peer == null) {
                if (generation.get() == gen) fail(if (node == null) "$APP_NAME did not start. Try again" else "No PC paired")
                return@launch
            }
            val name = Bridge.pcs.value.name(peer.id) ?: peer.name // the name given to it on this phone
            try {
                val session = node.startInput(peer.id)
                synchronized(generation) {
                    if (generation.get() != gen) {
                        // The user left (or came back) while we were connecting.
                        session.stop()
                        return@launch
                    }
                    input = session
                }
                peerName = name
                peerId = peer.id
                phase = LinkPhase.Connected
                status = linkText(LinkPhase.Connected, name)
                Log.i(TAG, "INPUT started to ${peer.name}")
            } catch (t: Throwable) {
                // A start the person already left must not write over what runs now.
                if (generation.get() == gen) fail(startFailureText(name, (t as? uniffi.pb_ffi.PbException.Failed)?.reason ?: t.message, dev.phonebridge.app.LanRoute.fact))
                Log.i(TAG, "INPUT refused: $t")
            }
        }
    }

    fun stop() {
        var had = false
        synchronized(generation) {
            generation.incrementAndGet()
            had = input != null
            input?.stop()
            input = null
        }
        if (had) Log.i(TAG, "INPUT stopped")
    }

    fun key(code: Int) = send { i -> pressAndRelease { down -> i.key(code.toUShort(), down) } }

    /** A click without a finger gesture (TalkBack's actions): press and release [button]. */
    fun click(button: Int) = send { i -> pressAndRelease { down -> i.button(button.toUByte(), down) } }
}

/**
 * The phone as the PC's touchpad and keyboard: a page of its own, headed [title]. One finger moves, tap clicks,
 * two-finger tap right-clicks, two fingers scroll, tap-then-drag drags.
 * The session runs while the lifecycle owner (the activity, or the tab's back stack entry) is started.
 */
@Composable
fun TouchpadPad(title: String, onBack: (() -> Unit)? = null) {
    val appCtx = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val session = remember { TouchpadSession(appCtx) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val view = LocalView.current
    DisposableEffect(lifecycle, view) {
        val obs = LifecycleEventObserver { _, e ->
            when (e) {
                Lifecycle.Event.ON_START -> session.start()
                Lifecycle.Event.ON_STOP -> {
                    view.keepScreenOn = false
                    session.stop()
                }
                else -> {}
            }
        }
        lifecycle.addObserver(obs)
        onDispose {
            lifecycle.removeObserver(obs)
            view.keepScreenOn = false
            session.stop()
        }
    }
    // The screen is held on only while this really controls a PC: a pad with no answer must not keep the phone awake.
    LaunchedEffect(session.phase) { view.keepScreenOn = session.phase == LinkPhase.Connected }
    val link = session.peerId?.let { Bridge.links.value[it]?.state }
    LaunchedEffect(session.phase, session.peerId, link) { session.linkChanged(link) }
    var keyboard by rememberSaveable { mutableStateOf(false) }
    val prefs = remember { dev.phonebridge.app.Prefs(appCtx) }
    var speed by remember { mutableIntStateOf(prefs.pointerSpeed.coerceIn(SPEEDS.indices)) }
    var menu by remember { mutableStateOf(false) }
    // Nothing is controlled then: the page says why, and offers the way back instead of a dead pad.
    val stopped = showRetry(session.phase)
    Scaffold(
        containerColor = pageColor(),
        topBar = {
            RelayTopBar(
                title,
                if (stopped) "Not connected" else session.status,
                navigationIcon = onBack?.let { back -> { IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } } },
            ) {
                if (stopped) return@RelayTopBar
                IconButton(onClick = { keyboard = !keyboard }) {
                    Icon(if (keyboard) Icons.Filled.KeyboardHide else Icons.Filled.Keyboard, if (keyboard) "Hide keyboard" else "Keyboard")
                }
                Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Filled.Speed, "Pointer speed, ${SPEEDS[speed].first.lowercase()}") }
                    RelayMenu(menu, { menu = false }) {
                        SPEEDS.forEachIndexed { i, (name, _) ->
                            DropdownMenuItem(
                                text = { Text(name) },
                                onClick = { speed = i; prefs.pointerSpeed = i; menu = false },
                                trailingIcon = if (i == speed) ({ Icon(Icons.Filled.Check, "Chosen") }) else null,
                            )
                        }
                    }
                }
            }
        },
    ) { pad ->
        if (stopped) {
            val (what, hint) = titleAndHint(session.status)
            Box(Modifier.padding(pad).fillMaxSize().verticalScroll(rememberScrollState()), Alignment.Center) {
                EmptyState(what, hint, icon = Icons.Filled.TouchApp) { RelayButton(onClick = { session.start() }) { Text("Retry") } }
            }
            return@Scaffold
        }
        Column(Modifier.fillMaxSize().padding(pad).consumeWindowInsets(pad).imePadding()) {
            // The gesture area is full width (inside the horizontal safe insets) so a swipe that starts at the screen
            // edge, in the gutter beside the card, still lands on the pad; the card is drawn inset inside it.
            Pad(session, SPEEDS[speed].second, Modifier.weight(1f).fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)))
            Column(Modifier.padding(horizontal = Spacing.lg)) {
                Row(Modifier.fillMaxWidth().height(if (bigText()) 64.dp else 48.dp), horizontalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                    MouseButton(session, "Left", 0, Modifier.weight(1f))
                    MouseButton(session, "Right", 1, Modifier.weight(1f))
                }
                if (keyboard) KeyboardRow(session)
                Box(Modifier.height(8.dp))
            }
        }
    }
}

/** A distance as the PC takes it: a wild one is cut, never turned round. */
private fun Int.toWire(): Short = coerceIn(-Short.MAX_VALUE, Short.MAX_VALUE.toInt()).toShort()

/** A Material tonal button (the app's button shape, ripple and pressed state) that holds the mouse button while it is pressed. */
@Composable
private fun MouseButton(session: TouchpadSession, label: String, button: Int, modifier: Modifier) {
    val source = remember { MutableInteractionSource() }
    LaunchedEffect(source) {
        var down = false
        try {
            source.interactions.collect { i ->
                when (i) {
                    is PressInteraction.Press -> if (!down) { down = true; session.send { it.button(button.toUByte(), true) } }
                    is PressInteraction.Release, is PressInteraction.Cancel -> if (down) { down = false; session.send { it.button(button.toUByte(), false) } }
                    else -> {}
                }
            }
        } finally {
            // Never leave the PC's button held if the screen goes away mid-press.
            if (down) session.send { it.button(button.toUByte(), false) }
        }
    }
    // A finger works through the press interactions above (hold and release). TalkBack's activate gesture never
    // presses, so it gets its own click; touch still sends exactly one.
    val a11y = "$label mouse button"
    val lit = LocalLit.current
    val corner = paneCorner()
    RelayTonalButton(
        onClick = {},
        interactionSource = source,
        shape = RoundedCornerShape(corner),
        colors = if (lit) ButtonDefaults.filledTonalButtonColors(Color.Transparent, MaterialTheme.colorScheme.onSurface) else ButtonDefaults.filledTonalButtonColors(),
        modifier = modifier.fillMaxSize().then(if (lit) Modifier.pane(corner) else Modifier).clearAndSetSemantics {
            role = Role.Button
            contentDescription = a11y
            onClick(label = "Click") { session.click(button); true }
        },
    ) { Text(label) }
}

@Composable
private fun Pad(session: TouchpadSession, speed: Float, modifier: Modifier) {
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current.density
    Box(
        modifier
            // Swipes that start at the screen edge move the PC cursor instead of triggering Android's Back gesture.
            // Android honours at most 200 dp of exclusion height per edge and drops the rest unpredictably, so ask
            // for a deterministic band instead of the whole bounds: 200 dp centred vertically, along both edges.
            // This box is full width, so the band reaches the screen edge even though the card is inset.
            .systemGestureExclusion { c ->
                val h = minOf(c.size.height.toFloat(), 200 * density)
                val top = (c.size.height - h) / 2f
                Rect(0f, top, c.size.width.toFloat(), top + h)
            }
            .pointerInput(speed) {
                var lastTapUp = 0L
                var lastTapPos = Offset.Zero
                val slop = 8 * density
                val pad = PadGesture(speed)
                val send: (PadOut?) -> Unit = { o ->
                    when {
                        o == null || (o.x == 0 && o.y == 0) -> {}
                        o.kind == PadOut.Kind.Move -> session.send { it.moveBy(o.x.toWire(), o.y.toWire()) }
                        else -> session.send { it.scroll(o.x.toWire(), o.y.toWire()) }
                    }
                }
                coroutineScope {
                    var coasting: Job? = null
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        // A touch on a page that still runs only stops it, as on the phone.
                        val stopped = coasting?.isActive == true
                        coasting?.cancel()
                        pad.down()
                        val t0 = SystemClock.uptimeMillis()
                        // Tap, then touch again quickly: drag with the button held.
                        val dragging = t0 - lastTapUp < 280 && (down.position - lastTapPos).getDistance() < 60 * density
                        if (dragging) {
                            haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
                            session.send { it.button(0u, true) }
                        }
                        var moved = 0f
                        var maxFingers = 1
                        var lastMove = t0
                        do {
                            val ev = awaitPointerEvent()
                            val pressed = ev.changes.filter { it.pressed }
                            maxFingers = maxOf(maxFingers, pressed.size)
                            if (pressed.isNotEmpty()) {
                                val dx = pressed.map { it.position.x - it.previousPosition.x }.average().toFloat()
                                val dy = pressed.map { it.position.y - it.previousPosition.y }.average().toFloat()
                                if (dx != 0f || dy != 0f) lastMove = SystemClock.uptimeMillis()
                                moved += hypot(dx, dy)
                                send(pad.move(pressed.size, dx / density, dy / density, pressed[0].uptimeMillis - pressed[0].previousUptimeMillis))
                            }
                            ev.changes.forEach { it.consume() }
                        } while (ev.changes.any { it.pressed })
                        val now = SystemClock.uptimeMillis()
                        if (dragging) {
                            session.send { it.button(0u, false) }
                        } else if (moved < slop && now - t0 < 250 && !stopped) {
                            val b: UByte = if (maxFingers >= 2) 1u else 0u
                            haptics.performHapticFeedback(HapticFeedbackType.VirtualKey)
                            session.send { it.button(b, true) }
                            session.send { it.button(b, false) }
                            if (maxFingers == 1) {
                                lastTapUp = now
                                lastTapPos = down.position
                            }
                        } else if (pad.coasts(now - lastMove)) {
                            coasting = launch {
                                var last = withFrameMillis { it }
                                while (true) {
                                    val frame = withFrameMillis { it }
                                    send(pad.coast(frame - last) ?: break)
                                    last = frame
                                }
                            }
                        }
                    }
                }
            }
            .padding(horizontal = Spacing.lg, vertical = Spacing.sm)
            // TalkBack cannot swipe a pointer: the same moves and clicks as actions.
            .semantics {
                contentDescription = "Touchpad. Use the actions menu to move the pointer, click, right-click and scroll."
                customActions = listOf(
                    CustomAccessibilityAction("Click") { session.click(0); true },
                    CustomAccessibilityAction("Right-click") { session.click(1); true },
                    CustomAccessibilityAction("Move pointer left") { session.send { it.moveBy((-PAD_STEP).toShort(), 0) }; true },
                    CustomAccessibilityAction("Move pointer right") { session.send { it.moveBy(PAD_STEP.toShort(), 0) }; true },
                    CustomAccessibilityAction("Move pointer up") { session.send { it.moveBy(0, (-PAD_STEP).toShort()) }; true },
                    CustomAccessibilityAction("Move pointer down") { session.send { it.moveBy(0, PAD_STEP.toShort()) }; true },
                    CustomAccessibilityAction("Scroll up") { session.send { it.scroll(0, 240) }; true },
                    CustomAccessibilityAction("Scroll down") { session.send { it.scroll(0, -240) }; true },
                )
            },
    ) {
        // The card: same gutter, radius and tonal surface as the cards on the other tabs.
        Box(
            Modifier.fillMaxSize().pane(paneCorner()),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "One finger moves, a tap clicks\nTwo fingers scroll, a two-finger tap right-clicks",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(Spacing.xl),
            )
        }
    }
}

/** Hidden text field drives the soft keyboard; changes become key events. */
@Composable
private fun KeyboardRow(session: TouchpadSession) {
    val sentinel = " "
    var value by remember { mutableStateOf(TextFieldValue(sentinel, TextRange(1))) }
    // The text as last heard, not as last drawn: two letters inside one frame arrive as "a", then "ab".
    val heard = remember { arrayOf(sentinel) }
    val fresh = { heard[0] = sentinel; value = TextFieldValue(sentinel, TextRange(1)) }
    val focus = remember { FocusRequester() }
    val kb = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) {
        focus.requestFocus()
        kb?.show()
    }
    BasicTextField(
        value = value,
        onValueChange = { v ->
            val typed = typedChange(heard[0], v.text)
            repeat(typed.back) { session.key(Scan.BACKSPACE) }
            if (typed.text.isNotEmpty()) session.send { it.typeText(typed.text) }
            // One space always stays, so that a Backspace in an empty field is heard.
            if (v.text.startsWith(sentinel)) { heard[0] = v.text; value = v } else fresh()
        },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text, imeAction = ImeAction.Send, autoCorrectEnabled = false),
        keyboardActions = KeyboardActions(onSend = { session.key(Scan.ENTER); fresh() }),
        modifier = Modifier.size(1.dp).focusRequester(focus),
    )
    // Arrows and media keys are symbols, so each one is also given a spoken name.
    val keys = listOf(
        Triple("Esc", "Escape", Scan.ESC), Triple("Tab", "Tab", Scan.TAB), Triple("←", "Left arrow", Scan.LEFT), Triple("↑", "Up arrow", Scan.UP),
        Triple("↓", "Down arrow", Scan.DOWN), Triple("→", "Right arrow", Scan.RIGHT), Triple("Enter", "Enter", Scan.ENTER), Triple("⌫", "Backspace", Scan.BACKSPACE),
        Triple("Win", "Windows key", Scan.WIN), Triple("Vol −", "Volume down", Scan.VOL_DOWN), Triple("Vol +", "Volume up", Scan.VOL_UP), Triple("⏯", "Play or pause", Scan.PLAY),
    )
    LazyRow(Modifier.fillMaxWidth().padding(top = Spacing.sm), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        items(keys) { (label, spoken, code) ->
            RelayTonalButton(onClick = { session.key(code); fresh() }, modifier = Modifier.semantics { contentDescription = spoken }) { Text(label) }
        }
    }
}
