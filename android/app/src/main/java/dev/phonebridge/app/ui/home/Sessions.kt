package dev.phonebridge.app.ui.home

import dev.phonebridge.app.ui.components.RelayTextButton
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ScreenShare
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.Videocam
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import dev.phonebridge.app.AudioShare
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.CameraShare
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ScreenShare
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.audio.AudioDirection
import dev.phonebridge.app.audio.AudioSource
import dev.phonebridge.app.audio.quietText
import dev.phonebridge.app.ui.components.Mark
import dev.phonebridge.app.ui.components.pane

/** What a PC can be doing with this phone; [what] names it in the text shown while the link is lost. */
enum class SessionKind(val icon: ImageVector, val what: String) {
    Control(Icons.Filled.Mouse, "control"),
    Screen(Icons.AutoMirrored.Filled.ScreenShare, "screen"),
    Camera(Icons.Filled.Videocam, "camera"),
    PhoneAudio(Icons.AutoMirrored.Filled.VolumeUp, "audio"),
    Microphone(Icons.Filled.Mic, "microphone"),
    PcAudio(Icons.AutoMirrored.Filled.VolumeUp, "audio"),
}

/**
 * A session with [peer], shown with its Stop. [waiting]: the link is lost and nothing passes now; [quiet]: a call has the
 * sound. [onPlayPause]: PC audio only.
 */
class LiveSession(
    val kind: SessionKind,
    peer: String,
    waiting: Boolean,
    quiet: Boolean = false,
    /** The PC's id; empty when not known. */
    val peerId: String = "",
    val onPlayPause: (() -> Unit)? = null,
    val onStop: () -> Unit,
) {
    val title: String = if (waiting) "Reconnecting to $peer…" else when (kind) {
        SessionKind.Control -> "$peer is controlling this phone"
        SessionKind.Screen -> "Sharing your screen with $peer"
        SessionKind.Camera -> "$peer is using the camera"
        SessionKind.PhoneAudio -> "Sharing this phone's audio with $peer"
        SessionKind.Microphone -> "Sharing your microphone with $peer"
        SessionKind.PcAudio -> if (quiet) "Audio from $peer is paused" else "Playing audio from $peer"
    }
    val body: String = if (waiting) "The connection was lost. The ${kind.what} goes on by itself when it is back." else if (quiet) {
        quietText(if (kind == SessionKind.PcAudio) AudioDirection.PC_TO_PHONE else AudioDirection.PHONE_TO_PC, peer)
    } else when (kind) {
        SessionKind.Control -> "Its mouse and keyboard work here"
        SessionKind.Screen -> "Everything on this screen shows on your PC"
        SessionKind.Camera -> "This phone is your PC's webcam"
        SessionKind.PhoneAudio -> "What this phone plays goes to your PC"
        SessionKind.Microphone -> "Your PC hears this phone's microphone"
        SessionKind.PcAudio -> "Your PC's sound plays on this phone"
    }
}

/** What runs between this phone and a PC now, on Home and on each session's page in Settings. */
@Composable
internal fun liveSessions(): List<LiveSession> = buildList {
    Bridge.controlledBy.value?.let { add(LiveSession(SessionKind.Control, it, waiting = false) { Bridge.node?.stopControl() }) }
    ScreenShare.sharingWith.value?.let { add(LiveSession(SessionKind.Screen, it, ScreenShare.waiting.value, peerId = ScreenShare.ask?.peerId.orEmpty()) { ScreenShare.stop(userStopped = true) }) }
    CameraShare.usedBy.value?.let { add(LiveSession(SessionKind.Camera, it, CameraShare.waiting.value, peerId = CameraShare.usedById) { CameraShare.stop(userStopped = true) }) }
    val out = if (AudioShare.sharingSource.value == AudioSource.MICROPHONE) SessionKind.Microphone else SessionKind.PhoneAudio
    val audioOut = AudioShare.sharingWith.value
    // Held: the link died and the phone waits for the PC's retry.
    val outId = if (audioOut != null) AudioShare.peerIdOf[AudioDirection.PHONE_TO_PC.ordinal] else AudioShare.heldPcId()
    (audioOut ?: AudioShare.heldFor.value)?.let { add(LiveSession(out, it, waiting = audioOut == null, quiet = AudioShare.micSilenced.value, peerId = outId.orEmpty()) { AudioShare.stop(AudioDirection.PHONE_TO_PC) }) }
    AudioShare.playingFrom.value?.let { pc ->
        val id = AudioShare.peerIdOf[AudioDirection.PC_TO_PHONE.ordinal]
        val play: (() -> Unit)? = if (id.isNullOrEmpty()) null else ({ PhoneStarts.playPause(id, pc) })
        add(LiveSession(SessionKind.PcAudio, pc, waiting = false, quiet = AudioShare.playingPaused.value, peerId = id.orEmpty(), onPlayPause = play) { AudioShare.stop(AudioDirection.PC_TO_PHONE) })
    }
}

@Composable
internal fun SessionLine(s: LiveSession) {
    Row(
        Modifier.fillMaxWidth().pane(Radius.banner).padding(start = Spacing.md, top = Spacing.sm, bottom = Spacing.sm, end = Spacing.xs),
        Arrangement.spacedBy(Spacing.md),
        Alignment.CenterVertically,
    ) {
        Mark(s.kind.icon)
        Column(Modifier.weight(1f)) {
            Text(s.title, style = MaterialTheme.typography.titleSmall)
            Text(s.body, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            s.onPlayPause?.let { RelayTextButton(onClick = it) { Text("Play/Pause") } }
        }
        RelayTextButton(onClick = s.onStop, modifier = Modifier.semantics { contentDescription = "Stop. ${s.title}" }) { Text("Stop") }
    }
}
