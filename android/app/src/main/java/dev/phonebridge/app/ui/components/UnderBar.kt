package dev.phonebridge.app.ui.components

import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.State
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing

/**
 * What the floating bar takes of a page whose rows run on under it: [foot] is cut off the page, so that no row shows
 * beside the bar's round corners, and [room] stays free after the last row.
 */
data class UnderBar(val foot: Dp = 0.dp, val room: Dp = 0.dp) {
    val all get() = foot + room
}

/** For a bar of [tabs] and, above them, [dock]. The keyboard folds the tabs first, then lifts what is left of the bar. */
fun underBar(nav: Dp, keyboard: Dp, tabs: Dp, dock: Dp): UnderBar {
    val high = dock + (tabs - (keyboard - nav).coerceAtLeast(0.dp)).coerceAtLeast(0.dp)
    if (high <= 0.dp) return UnderBar(keyboard)
    val corner = minOf(Radius.hero, high / 2)
    return UnderBar(maxOf(nav, keyboard) + Spacing.sm + corner, high - corner + Spacing.sm)
}

/** What is brought into view, by a search or a keyboard, comes to stand clear of the head's fade and of the bar's [room]. */
@OptIn(ExperimentalFoundationApi::class)
class ClearOfBars(private val fade: Float, private val room: () -> Float) : BringIntoViewSpec {
    constructor(fade: Float, room: Float) : this(fade, { room })

    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float): Float =
        super.calculateScrollDistance(offset - fade, size, containerSize - fade - room())
}

/** The page's own; nothing where no bar floats over it. A [State], so that it is read while the page is laid out. */
val LocalUnderBar = compositionLocalOf<State<UnderBar>> { mutableStateOf(UnderBar()) }

/**
 * A padding whose [bottom] comes from the bar, asked only while the page is measured: the keyboard moves the bar on
 * every frame, and nothing is composed again for it.
 */
@Composable
fun underBarPadding(start: Dp = 0.dp, top: Dp = 0.dp, end: Dp = 0.dp, bottom: (UnderBar) -> Dp): PaddingValues {
    val under = LocalUnderBar.current
    return object : PaddingValues {
        override fun calculateLeftPadding(layoutDirection: LayoutDirection) = if (layoutDirection == LayoutDirection.Ltr) start else end
        override fun calculateRightPadding(layoutDirection: LayoutDirection) = if (layoutDirection == LayoutDirection.Ltr) end else start
        override fun calculateTopPadding() = top
        override fun calculateBottomPadding() = bottom(under.value)
    }
}

/** The rows of a page: they fade out under its head while there are any above ([hidden]), and run on under the bar. */
@Composable
fun Modifier.pageRows(hidden: () -> Boolean): Modifier =
    padding(underBarPadding { it.foot }).lensSource(LocalLens.current).fadesUnderHead(hidden)

/** How far down from its head a page's rows fade. */
internal val Fades = Spacing.xl

/** In the Relay look rows fade out under the head instead of being cut. */
@Composable
private fun Modifier.fadesUnderHead(hidden: () -> Boolean): Modifier {
    if (!LocalLit.current) return this
    return graphicsLayer { compositingStrategy = if (hidden()) CompositingStrategy.Offscreen else CompositingStrategy.Auto }.drawWithContent {
        drawContent()
        if (hidden()) {
            val reach = Fades.toPx()
            drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.Black), 0f, reach), size = Size(size.width, reach), blendMode = BlendMode.DstIn)
        }
    }
}
