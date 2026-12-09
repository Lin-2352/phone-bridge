package dev.phonebridge.app.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import dev.phonebridge.app.LinkState

/*
 * The Relay look's light and frost (docs/v2/design/REDESIGN-COMBINED.md), the PC's `frost.rs` on the phone: the
 * screens sit on a soft light whose colour is the connection's state, and cards are a translucent tint over it.
 */

/** What the light says. */
enum class Mood { On, Sending, Connecting, Paused, Off }

data class LightColors(val base: Color, val c1: Color, val c2: Color, val c3: Color)

private fun of(base: Long, c1: Long, c2: Long, c3: Long) =
    LightColors(Color(0xFF000000 or base), Color(0xFF000000 or c1), Color(0xFF000000 or c2), Color(0xFF000000 or c3))

fun lightColors(mood: Mood, dark: Boolean): LightColors = when (mood) {
    Mood.On -> if (dark) of(0x090D22, 0x2A46C6, 0x0D6A74, 0x4A2F9C) else of(0xBFCDFB, 0x6F8DFF, 0x43CFD0, 0xA78BFA)
    Mood.Sending -> if (dark) of(0x160F0B, 0x8A5210, 0x2440B0, 0x7C2F3D) else of(0xF1D6C6, 0xFFAE4D, 0x7F9CFF, 0xFF8F8F)
    Mood.Connecting -> if (dark) of(0x090C1E, 0x263C9C, 0x1F3A56, 0x392C78) else of(0xC8D2F4, 0x7F9CFF, 0x9AB4D8, 0xB0A4EC)
    Mood.Paused -> if (dark) of(0x0B0D18, 0x333D68, 0x1D4048, 0x3A3358) else of(0xC6CBDC, 0x8F9AC4, 0x8BBCC4, 0xA79FC4)
    Mood.Off -> if (dark) of(0x0B0C12, 0x2C3142, 0x1D212C, 0x262A38) else of(0xCDD1DC, 0xAAB2C6, 0xC3C8D4, 0xB6BCCB)
}

/** Over the light, so text that sits straight on it stays readable. */
fun lightWash(dark: Boolean): Color = if (dark) Color.Black.copy(alpha = 0.14f) else Color.White.copy(alpha = 0.26f)

/** How much of a card's own colour covers the light behind it. */
fun paneAlpha(dark: Boolean): Float = if (dark) 0.72f else 0.62f

/** The lit rim of a frosted card. */
fun paneRim(dark: Boolean): Color = if (dark) Color(0xFFC4D8FF).copy(alpha = 0.24f) else Color.White.copy(alpha = 0.9f)

/** Relay switched off wins; a file moving over a live link is "sending"; otherwise the link decides. */
fun moodFor(running: Boolean, link: LinkState?, passing: Boolean): Mood = when {
    !running -> Mood.Paused
    link == LinkState.Connected || link == LinkState.Ready -> if (passing) Mood.Sending else Mood.On
    link == LinkState.Connecting -> Mood.Connecting
    else -> Mood.Off
}

/** True on the screens that paint the light: their pages are clear and their cards frosted. */
val LocalLit = staticCompositionLocalOf { false }

/** A page's own fill: clear where the light is painted behind it. */
@Composable
fun pageColor(unlit: Color = MaterialTheme.colorScheme.background): Color = if (LocalLit.current) Color.Transparent else unlit

/** The light behind everything. A change of state glides, or jumps when animations are off. */
@Composable
fun Modifier.relayLight(mood: Mood, dark: Boolean): Modifier {
    val to = lightColors(mood, dark)
    val spec = if (LocalModes.current.reducedMotion) snap<Color>() else tween(900)
    val base by animateColorAsState(to.base, spec, label = "light")
    val c1 by animateColorAsState(to.c1, spec, label = "light1")
    val c2 by animateColorAsState(to.c2, spec, label = "light2")
    val c3 by animateColorAsState(to.c3, spec, label = "light3")
    return drawBehind {
        drawRect(base)
        val reach = maxOf(size.width, size.height)
        fun drop(c: Color, x: Float, y: Float, r: Float) {
            val centre = Offset(size.width * x, size.height * y)
            drawRect(
                Brush.radialGradient(
                    0f to c,
                    0.55f to c.copy(alpha = 0.72f),
                    1f to c.copy(alpha = 0f),
                    center = centre,
                    radius = reach * r,
                ),
            )
        }
        drop(c1, 0.10f, 0.04f, 0.52f)
        drop(c2, 0.94f, 0.94f, 0.50f)
        drop(c3, 0.70f, 0.12f, 0.34f)
        drop(c1, 0.34f, 0.84f, 0.28f)
        drawRect(lightWash(dark))
    }
}
