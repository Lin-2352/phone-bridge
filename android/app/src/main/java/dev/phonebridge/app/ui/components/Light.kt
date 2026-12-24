package dev.phonebridge.app.ui.components

import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.ui.Modes

/** What the wallpaper says. */
enum class Mood { On, Sending, Connecting, Paused, Off }

/** Relay switched off wins; a file moving over a live link is "sending"; otherwise the link decides. */
fun moodFor(running: Boolean, link: LinkState?, passing: Boolean): Mood = when {
    !running -> Mood.Paused
    link == LinkState.Connected -> if (passing) Mood.Sending else Mood.On
    // Nothing is open: Home says "Not connected", so the wallpaper rests too. A file on its way opens the link itself.
    link == LinkState.Ready && passing -> Mood.Sending
    link == LinkState.Connecting -> Mood.Connecting
    else -> Mood.Off
}

/** The modes in effect for this part of the screen (set by `RelayTheme`). */
val LocalModes = staticCompositionLocalOf { Modes() }

/** True on the screens of the Relay look. */
val LocalLit = staticCompositionLocalOf { false }

/** A page's own fill: clear where the wallpaper lies behind it. */
@Composable
fun pageColor(unlit: Color = MaterialTheme.colorScheme.background): Color = if (LocalWall.current != null) Color.Transparent else unlit
