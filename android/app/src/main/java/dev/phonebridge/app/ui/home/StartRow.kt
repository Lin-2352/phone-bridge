package dev.phonebridge.app.ui.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.LanRoute
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.ui.components.RelayTonalButton
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.remote.startFailureText
import dev.phonebridge.app.ui.settings.lockAnswer
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbStart

/** The buttons of the row; the four starts are named as on the PC (crates/pb-tray/src/starts.rs). */
internal enum class StartButton(val label: String, val start: PbStart?, val kind: SessionKind?) {
    PhoneAudio("Phone audio", PbStart.PHONE_AUDIO, SessionKind.PhoneAudio),
    PcAudio("PC audio", PbStart.PC_AUDIO, SessionKind.PcAudio),
    Screen("Screen", PbStart.SCREEN, SessionKind.Screen),
    Camera("Camera", PbStart.CAMERA, SessionKind.Camera),
    LockPc("Lock PC", null, null),
}

/** What the row holds; [startThere]: a connected PC too old to be asked. */
internal data class PcStarts(val buttons: List<StartButton>, val startThere: Boolean)

/** With the link lost only what still runs stays, so it can be stopped. */
internal fun pcStarts(connected: Boolean, canStart: Boolean, canLock: Boolean, running: Set<SessionKind>) = PcStarts(
    StartButton.entries.filter {
        if (it == StartButton.LockPc) connected && canLock else canStart && (connected || it.kind in running)
    },
    startThere = connected && !canStart,
)

/** The PC's own question for PC audio runs this long (crates/pb-tray/src/audio.rs, CONFIRM_TIMEOUT). */
private const val PC_ASK_MS = 60_000L

/** How long what a tap came to stays on the screen: longer and it may no longer be true. */
private const val SAID_MS = 8_000L

/** A PC whose yes to PC audio is awaited. */
internal class PcWait(val id: String, val name: String)

/** What the row's taps ask of a PC and what came of them; it outlives the screen that was tapped. */
internal object PhoneStarts {
    var said by mutableStateOf<String?>(null)
        private set
    var waiting by mutableStateOf<PcWait?>(null)
        private set

    private fun say(text: String) {
        said = text
        Bridge.scope.launch {
            delay(SAID_MS)
            if (said === text) said = null
        }
    }

    fun clear() {
        said = null
        waiting = null
    }

    /** PC audio arrived from PC [id] (or this phone refused it): nothing is awaited from it any more. */
    fun pcAudioAnswered(id: String) {
        if (waiting?.id == id) waiting = null
    }

    /** That PC's person said no, closed the question or did not answer. The node passes this on only for a PC just asked. */
    fun refused(id: String, name: String) {
        pcAudioAnswered(id)
        say("$name did not say yes")
    }

    fun start(id: String, name: String, what: PbStart) {
        val node = Bridge.node ?: return
        said = null
        // Marked before asking: with the PC's switch on, the sound can be here before its answer.
        val wait = if (what == PbStart.PC_AUDIO) PcWait(id, name).also { waiting = it } else null
        Bridge.scope.launch {
            try {
                node.startHere(id, what)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                if (waiting === wait) waiting = null
                say(if ("declined" in e.message.orEmpty()) "$name can't start that now" else "Couldn't reach $name")
                return@launch
            }
            if (wait != null) {
                delay(PC_ASK_MS)
                if (waiting === wait) waiting = null
            }
        }
    }

    fun lock(id: String, name: String) {
        val node = Bridge.node ?: return
        said = null
        Bridge.scope.launch { say(lockAnswer(node, id, name)) }
    }

    /** One press of the PC's play key, in an input session that ends once it is sent. */
    fun playPause(id: String, name: String) {
        val node = Bridge.node ?: return
        said = null
        Bridge.scope.launch {
            try {
                val input = node.startInput(id)
                // 0xE022: play or pause, PC set-1 scan code.
                input.key(0xE022u, true)
                input.key(0xE022u, false)
                // Dropping the session sends what is queued; stop() would throw it away.
                input.destroy()
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                say(startFailureText(name, (e as? uniffi.pb_ffi.PbException.Failed)?.reason ?: e.message, LanRoute.fact))
            }
        }
    }
}

/** Under the PC's name on Home: what can be started there from here. A lit button runs now, and a tap stops it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StartRow(sessions: List<LiveSession>, modifier: Modifier = Modifier) {
    val id = Bridge.pcs.value.defaultId ?: return
    val name = Bridge.pcs.value.name(id) ?: return
    val node = Bridge.node
    val connected = Bridge.shownOn() && Bridge.links.value[id]?.state == LinkState.Connected
    // Known once a link has been up: read again when the links change.
    val (canStart, canLock) = remember(id, node, Bridge.links.value) {
        runCatching { node?.peerSupports(id, "start-here") == true }.getOrDefault(false) to
            runCatching { node?.peerSupports(id, "lock-pc") == true }.getOrDefault(false)
    }
    // A share with another PC neither lights a button here nor is stopped by one: its own line does that.
    val here = sessions.filter { it.peerId == id }
    val row = pcStarts(connected, canStart, canLock, here.map { it.kind }.toSet())
    val waiting = PhoneStarts.waiting?.takeIf { Bridge.links.value[it.id]?.state == LinkState.Connected }
    val lines = listOfNotNull(
        "Start screen, camera and audio on $name. Update $APP_NAME there to start them from here".takeIf { row.startThere },
        waiting?.let { "Waiting for a yes on ${it.name}. Its switch “Play PC audio without asking” skips the question" },
        PhoneStarts.said,
    )
    if (row.buttons.isEmpty() && lines.isEmpty()) return
    Column(modifier.fillMaxWidth().pane(Radius.hero).padding(Spacing.xs), Arrangement.spacedBy(Spacing.xs)) {
        // Equal shares of one line; a share too narrow for its label (large text) moves to the next line.
        val narrowest = 56.dp * LocalDensity.current.fontScale
        if (row.buttons.isNotEmpty()) FlowRow(Modifier.fillMaxWidth(), Arrangement.spacedBy(Spacing.xs), Arrangement.spacedBy(Spacing.xs)) {
            row.buttons.forEach { b ->
                val live = here.firstOrNull { it.kind == b.kind }
                val tap = {
                    when {
                        live != null -> live.onStop()
                        b.start != null -> PhoneStarts.start(id, name, b.start)
                        else -> PhoneStarts.lock(id, name)
                    }
                }
                RelayTonalButton(
                    onClick = tap,
                    modifier = Modifier.weight(1f).widthIn(min = narrowest).semantics { if (b.kind != null) stateDescription = if (live != null) "On, tap to stop" else "Off" },
                    enabled = live != null || b != StartButton.PcAudio || waiting == null,
                    shape = RoundedCornerShape(Radius.banner),
                    colors = if (live != null) ButtonDefaults.buttonColors() else ButtonDefaults.filledTonalButtonColors(),
                    contentPadding = PaddingValues(vertical = Spacing.xs),
                ) { Text(b.label, style = MaterialTheme.typography.labelMedium.copy(letterSpacing = 0.sp), textAlign = TextAlign.Center) }
            }
        }
        lines.forEach { Text(it, Modifier.padding(horizontal = Spacing.sm, vertical = Spacing.xs), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    }
}
