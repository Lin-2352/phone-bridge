package dev.phonebridge.app.ui.home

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
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.ui.components.Mark

/** What a PC can be doing with this phone; [what] ends "Your PC's window …" sentences while the link is lost. */
enum class SessionKind(val icon: ImageVector, val what: String) {
    Control(Icons.Filled.Mouse, "control"),
    Screen(Icons.AutoMirrored.Filled.ScreenShare, "screen"),
    Camera(Icons.Filled.Videocam, "camera"),
    PhoneAudio(Icons.AutoMirrored.Filled.VolumeUp, "audio"),
    Microphone(Icons.Filled.Mic, "microphone"),
    PcAudio(Icons.AutoMirrored.Filled.VolumeUp, "audio"),
}

/** A session with [peer], shown with its Stop. [waiting]: the link is lost and nothing passes now. */
class LiveSession(val kind: SessionKind, peer: String, waiting: Boolean, val onStop: () -> Unit) {
    val title: String = if (waiting) "Reconnecting to $peer…" else when (kind) {
        SessionKind.Control -> "$peer is controlling this phone"
        SessionKind.Screen -> "Sharing your screen with $peer"
        SessionKind.Camera -> "$peer is using the camera"
        SessionKind.PhoneAudio -> "Sharing this phone's audio with $peer"
        SessionKind.Microphone -> "Sharing your microphone with $peer"
        SessionKind.PcAudio -> "Playing audio from $peer"
    }
    val body: String = if (waiting) "The connection was lost. The ${kind.what} goes on by itself when it is back." else when (kind) {
        SessionKind.Control -> "Its mouse and keyboard work here"
        SessionKind.Screen -> "Everything on this screen shows on your PC"
        SessionKind.Camera -> "This phone is your PC's webcam"
        SessionKind.PhoneAudio -> "What this phone plays goes to your PC"
        SessionKind.Microphone -> "Your PC hears this phone's microphone"
        SessionKind.PcAudio -> "Your PC's sound plays on this phone"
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
        }
        TextButton(onClick = s.onStop) { Text("Stop") }
    }
}
