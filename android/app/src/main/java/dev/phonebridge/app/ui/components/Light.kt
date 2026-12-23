package dev.phonebridge.app.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.inset
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.layer.CompositingStrategy
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.ui.Modes
import dev.phonebridge.app.ui.Tokens
import dev.phonebridge.app.ui.isDark
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withTimeoutOrNull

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
    Mood.On -> if (dark) of(0x090D22, 0x2A46C6, 0x0D6A74, 0x4A2F9C) else of(0xDCE3F8, 0x6F8DFF, 0x43CFD0, 0xA78BFA)
    Mood.Sending -> if (dark) of(0x160F0B, 0x8A5210, 0x2440B0, 0x7C2F3D) else of(0xF1E2D8, 0xFFAE4D, 0x7F9CFF, 0xFF8F8F)
    Mood.Connecting -> if (dark) of(0x090C1E, 0x263C9C, 0x1F3A56, 0x392C78) else of(0xDCE1F4, 0x7F9CFF, 0x9AB4D8, 0xB0A4EC)
    Mood.Paused -> if (dark) of(0x0B0D18, 0x333D68, 0x1D4048, 0x3A3358) else of(0xDDE0EA, 0x8F9AC4, 0x8BBCC4, 0xA79FC4)
    Mood.Off -> if (dark) of(0x0B0C12, 0x2C3142, 0x1D212C, 0x262A38) else of(0xE1E3EA, 0xAAB2C6, 0xC3C8D4, 0xB6BCCB)
}

/** Each drop keeps its hue but only 25 % of its distance from the base, so a page never turns violet to cyan under its rows. */
fun calmed(l: LightColors): LightColors {
    fun pull(c: Color) = lerp(l.base, c, 0.25f)
    return LightColors(l.base, pull(l.c1), pull(l.c2), pull(l.c3))
}

/** The tiers of the calm glass: content (groups, rows, bubbles) casts no shadow; a floating layer casts the one token. */
enum class Tier { Content, Floating }

/** Which of a `Tokens.Surface` [light, dark] pair to take. */
private fun side(dark: Boolean) = if (dark) 1 else 0

/** The alpha of the one shadow a tier casts (`Tokens.Surface`, the PC's values); content casts none. */
fun tierShadowAlpha(t: Tier, dark: Boolean): Float? = when (t) {
    Tier.Content -> null
    Tier.Floating -> Tokens.Surface.ShadowAlpha[side(dark)]
}

/** The colour of the floating shadow. */
fun shadowColor(dark: Boolean): Color = Color(Tokens.Surface.ShadowRgb[side(dark)])

/** The token's blur radius in dp: how far the floating shadow reaches (the PC's 24). */
const val FloatingShadowBlur = Tokens.Surface.ShadowBlur

/**
 * The rings of one soft shadow, outermost first: (distance beyond the pane in dp, alpha of that ring). Stacked in
 * order they build a cosine falloff from [alpha] at the pane's edge to nothing at [blur], in steps of under two
 * 8-bit levels: no bands and no edge of its own. The same recipe as the PC's `frost::shadow_rings`.
 */
fun shadowRings(blur: Float, alpha: Float): List<Pair<Float, Float>> {
    val n = maxOf(8, kotlin.math.ceil(alpha * Math.PI.toFloat() / 2f / (1.5f / 255f)).toInt())
    val out = ArrayList<Pair<Float, Float>>(n)
    var outer = 0f
    for (k in n - 1 downTo 0) {
        val grow = blur * k / n
        val want = alpha * 0.5f * (1f + kotlin.math.cos(Math.PI.toFloat() * grow / blur))
        out.add(grow to maxOf(0f, 1f - (1f - want) / (1f - outer)))
        outer = maxOf(want, outer)
    }
    return out
}

/** A content surface's fill: near opaque and tonal. */
fun contentFill(dark: Boolean): Color = if (dark) Color(0xFF171B2E).copy(alpha = 0.92f) else Color.White.copy(alpha = 0.88f)

/** A content surface's 1 px edge, and a floating pane's. */
fun contentHairline(dark: Boolean): Color =
    Color(Tokens.Surface.HairlineRgb[side(dark)]).copy(alpha = Tokens.Surface.HairlineAlpha[side(dark)])

/** The white along the top of a floating bar's edge, at its brightest. */
fun edgeHighlight(dark: Boolean): Float = Tokens.Surface.HighlightAlpha[side(dark)]

/**
 * The edge of a floating pane, as the PC's `lens::edge` draws it: the hairline all round, then a 1 px white highlight
 * from the top that is gone by 45 % of the height. Nothing on a bar is brighter.
 */
fun DrawScope.floatingEdge(corner: Float, dark: Boolean) {
    val px = 1.dp.toPx()
    val at = Offset(px / 2, px / 2)
    val box = Size(size.width - px, size.height - px)
    val cr = CornerRadius(corner - px / 2)
    drawRoundRect(contentHairline(dark), at, box, cr, style = Stroke(px))
    val lit = Brush.verticalGradient(0f to Color.White.copy(alpha = edgeHighlight(dark)), 0.45f to Color.White.copy(alpha = 0f))
    drawRoundRect(lit, at, box, cr, style = Stroke(px))
}

/** A pane that has not moved for this long is at rest. */
private const val SETTLED_MS = 60L

/** The size of the screen's light, so a pane can find where the sharp shapes sit behind it. */
object LightRoot { var size by mutableStateOf(Size.Zero) }

/** One drop of light behind the glass: centre and radius as fractions of the screen (the radius of its width). */
private class Orb(val c: Color, val x: Float, val y: Float, val r: Float)

/** The mockup's four orbs on its 412 by 892 screen, moved by the state as the PC moves them. */
private fun orbs(mood: Mood, l: LightColors): List<Orb> {
    val rest = listOf(Triple(l.c1, 280f to 155f, 115f), Triple(l.c3, 45f to 470f, 95f), Triple(l.c2, 362f to 722f, 140f), Triple(l.c1, 35f to 726f, 95f))
    return rest.mapIndexed { k, (c, at, r) ->
        val still = Triple(0f, 0f, 1f)
        val (dx, dy, size) = when {
            mood == Mood.Off || mood == Mood.Paused -> Triple(0f, 46f, 0.86f)
            mood == Mood.Sending -> listOf(Triple(70f, 40f, 1.08f), Triple(60f, -50f, 1f), Triple(-80f, -30f, 1.1f), still)[k]
            mood == Mood.Connecting -> listOf(Triple(-40f, 30f, 1f), Triple(-30f, 30f, 0.9f), still, still)[k]
            else -> still
        }
        Orb(c, (at.first + dx) / 412f, (at.second + dy) / 892f, r * size / 412f)
    }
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
    link == LinkState.Connected -> if (passing) Mood.Sending else Mood.On
    // Nothing is open: Home says "Not connected", so the light rests too. A file on its way opens the link itself.
    link == LinkState.Ready && passing -> Mood.Sending
    link == LinkState.Connecting -> Mood.Connecting
    else -> Mood.Off
}


/** The state the light shows now, for panes that repaint it inside themselves. */
val LocalMood = staticCompositionLocalOf { Mood.On }

private fun frosted(c: Color, sat: Float, lift: Float): Color {
    val l = 0.2126f * c.red + 0.7152f * c.green + 0.0722f * c.blue
    fun m(v: Float): Float {
        val x = (l + (v - l) * sat).coerceIn(0f, 1f)
        return x + (1f - x) * lift
    }
    return Color(m(c.red), m(c.green), m(c.blue), c.alpha)
}

/** The two ends of a CSS-style gradient line at [deg] across a w by h box. */
private fun cssLine(w: Float, h: Float, deg: Float): Pair<Offset, Offset> {
    val r = Math.toRadians(deg.toDouble())
    val sn = kotlin.math.sin(r).toFloat()
    val cs = kotlin.math.cos(r).toFloat()
    val half = (w * kotlin.math.abs(sn) + h * kotlin.math.abs(cs)) / 2f
    val c = Offset(w / 2f, h / 2f)
    val d = Offset(sn, -cs)
    return (c - d * half) to (c + d * half)
}

/**
 * Frosted, glossy glass for a pane (the Relay look): depth shadow, frost body, tint, sheen, inner glow, and the
 * floating edge where no lens draws it. Of two panes one above the other only the lower casts a [shadow]. Nothing in the Native look, with transparency turned down, or in high contrast.
 */
@Composable
fun Modifier.glass(corner: Dp, tier: Tier = Tier.Content, shadow: Boolean = true): Modifier {
    if (!LocalLit.current || LocalModes.current.reducedTransparency || LocalModes.current.highContrast) return this
    val dark = isDark()
    // A content surface is a near-opaque tonal fill and a hairline: no shadow, sheen or glow. Glass is for the chrome.
    if (tier == Tier.Content) {
        val fill = contentFill(dark)
        val edge = contentHairline(dark)
        return drawBehind {
            val cr = CornerRadius(corner.toPx())
            drawRoundRect(fill, Offset.Zero, size, cr)
            val px = 1.dp.toPx()
            drawRoundRect(edge, Offset(px / 2, px / 2), Size(size.width - px, size.height - px), cr, style = Stroke(px))
        }
    }
    val light = calmed(lightColors(LocalMood.current, dark))
    val mood = LocalMood.current
    val lens = lensOn()
    // Where the pane rests. While it slides with its page it keeps the picture it has: painted again for every step, a tab
    // change dropped frames.
    var origin by remember { mutableStateOf(Offset.Zero) }
    val moved = remember { Channel<Offset>(Channel.CONFLATED) }
    LaunchedEffect(moved) {
        origin = moved.receive()
        while (true) {
            var last = moved.receive()
            while (true) last = withTimeoutOrNull(SETTLED_MS) { moved.receive() } ?: break
            origin = last
        }
    }
    return onGloballyPositioned { moved.trySend(it.positionInRoot()) }.keptBehind((FloatingShadowBlur + Tokens.Surface.ShadowDy).dp) {
        val w = size.width
        val h = size.height
        val cr = CornerRadius(corner.toPx())
        val px = 1.dp.toPx()
        // 1. The one shadow token, only outside the pane: under glass it would show through as a grey smear.
        val ink = shadowColor(dark)
        if (shadow) clipPath(Path().apply { addRoundRect(RoundRect(Rect(Offset.Zero, size), cr)) }, ClipOp.Difference) {
            var clear = 1f
            for ((grow, a) in shadowRings(FloatingShadowBlur, tierShadowAlpha(Tier.Floating, dark) ?: 0f)) {
                val g = grow * px
                clear *= 1f - a
                // Each ring replaces the wider one at the strength they add up to: stacked, every faint ring rounds away.
                drawRoundRect(
                    ink.copy(alpha = 1f - clear),
                    Offset(-g, -g + Tokens.Surface.ShadowDy * px),
                    Size(w + 2 * g, h + 2 * g),
                    CornerRadius(cr.x + g),
                    blendMode = BlendMode.Src,
                )
            }
        }
        fun fill(b: Brush) = drawRoundRect(b, Offset.Zero, size, cr)
        // 2. Frost body: the light repainted inside the pane, wider, more saturated, lifted.
        val sat = if (dark) 1.6f else 1.9f
        val lift = if (dark) 0.03f else 0.05f
        drawRoundRect(frosted(light.base, sat, lift), Offset.Zero, size, cr)
        // One light for the whole screen: the drops sit where the screen's light has them, not where the pane begins.
        val root0 = LightRoot.size
        val anchored = root0.width > 0f
        val rw = if (anchored) root0.width else w
        val rh = if (anchored) root0.height else h
        val ox = if (anchored) origin.x else 0f
        val oy = if (anchored) origin.y else 0f
        val reach = maxOf(rw, rh)
        fun drop(c: Color, x: Float, y: Float, r: Float) {
            val f = frosted(c, sat, lift)
            fill(Brush.radialGradient(0f to f, 0.60f to f.copy(alpha = 0.88f), 1f to f.copy(alpha = 0f), center = Offset(rw * x - ox, rh * y - oy), radius = reach * r))
        }
        drop(light.c1, 0.10f, 0.04f, 0.52f)
        drop(light.c2, 0.94f, 0.94f, 0.50f)
        drop(light.c3, 0.70f, 0.12f, 0.34f)
        drop(light.c1, 0.34f, 0.84f, 0.28f)
        // 2b. The orbs behind the screen, blurred: a wider, softer falloff.
        val root = LightRoot.size
        if (root.width > 0f) {
            for (o in orbs(mood, light)) {
                val c = frosted(o.c, sat, lift).copy(alpha = if (dark) 0.33f else 0.60f)
                fill(
                    Brush.radialGradient(
                        0f to c, 0.48f to c.copy(alpha = c.alpha * 0.47f), 1f to c.copy(alpha = 0f),
                        center = Offset(root.width * o.x - origin.x, root.height * o.y - origin.y),
                        radius = root.width * o.r * 1.35f,
                    ),
                )
            }
        }
        // 3. Tint, 158 degrees.
        val (t0, t1) = cssLine(w, h, 158f)
        fill(
            Brush.linearGradient(
                *(if (dark) arrayOf(0f to Color(0xFF1A2248).copy(alpha = 0.66f), 1f to Color(0xFF0B1028).copy(alpha = 0.60f))
                else arrayOf(0f to Color.White.copy(alpha = 0.62f), 1f to lerp(Color.White, light.base, 0.35f).copy(alpha = 0.46f))),
                start = t0, end = t1,
            ),
        )
        // 4. Gloss sheen, 118 degrees: bright top-left, clear middle, a cool pool bottom-right.
        // The sheen runs across the whole screen, so a pane takes the part that falls on it.
        val (g0r, g1r) = cssLine(rw, rh, 118f)
        val g0 = g0r - Offset(ox, oy)
        val g1 = g1r - Offset(ox, oy)
        val hi = if (dark) Color(0xFFB4CDFF) else Color.White
        // The cool pool and the glow follow the state's own colour, so a warm state stays warm.
        val lo = if (dark) lerp(Color(0xFF6A92FF), light.c1, 0.5f) else lerp(Color(0xFFB0D0FF), light.c1, 0.4f)
        fill(
            Brush.linearGradient(
                *arrayOf(
                    0f to hi.copy(alpha = if (dark) 0.18f else 0.72f),
                    0.30f to hi.copy(alpha = if (dark) 0.07f else 0.34f),
                    0.40f to hi.copy(alpha = 0f),
                    0.72f to lo.copy(alpha = 0f),
                    1f to lo.copy(alpha = if (dark) 0.18f else 0.34f),
                ),
                start = g0, end = g1,
            ),
        )
        // 5. Inner glow: the bottom band glows.
        fill(
            Brush.verticalGradient(
                0f to hi.copy(alpha = 0f),
                1f to hi.copy(alpha = if (dark) 0.14f else 0.34f),
                startY = h * 0.72f, endY = h,
            ),
        )
        // 6. The edge. Where the lens is drawn it draws the edge over its own tint: drawn twice, the highlight doubles.
        if (!lens) floatingEdge(cr.x, dark)
    }
}

/**
 * As `drawBehind`, but painted once and kept as a picture, [reach] beyond the edges: it is painted again when the size
 * or a state read in [paint] changes, not for every frame of what moves over it.
 */
private fun Modifier.keptBehind(reach: Dp = 0.dp, paint: DrawScope.() -> Unit): Modifier = drawWithCache {
    val pad = kotlin.math.ceil(reach.toPx())
    val picture = obtainGraphicsLayer().apply { compositingStrategy = CompositingStrategy.Offscreen }
    val whole = IntSize(kotlin.math.ceil(size.width + 2 * pad).toInt(), kotlin.math.ceil(size.height + 2 * pad).toInt())
    val pane = size
    picture.record(size = whole) { inset(pad, pad, whole.width - pad - pane.width, whole.height - pad - pane.height) { paint() } }
    onDrawBehind { translate(-pad, -pad) { drawLayer(picture) } }
}

/** Whether panes paint the glass layers now. */
@Composable
fun glassOn(): Boolean = LocalLit.current && !LocalModes.current.reducedTransparency && !LocalModes.current.highContrast

/** The modes in effect for this part of the screen (set by `RelayTheme`). */
val LocalModes = staticCompositionLocalOf { Modes() }

/** True on the screens that paint the light: their pages are clear and their cards frosted. */
val LocalLit = staticCompositionLocalOf { false }

/** A page's own fill: clear where the light is painted behind it. */
@Composable
fun pageColor(unlit: Color = MaterialTheme.colorScheme.background): Color = if (LocalLit.current) Color.Transparent else unlit

/** The light behind everything. A change of state glides, or jumps when animations are off. */
@Composable
fun Modifier.relayLight(mood: Mood, dark: Boolean): Modifier {
    val to = calmed(lightColors(mood, dark))
    val spec = if (LocalModes.current.reducedMotion) snap<Color>() else tween(900)
    val base by animateColorAsState(to.base, spec, label = "light")
    val c1 by animateColorAsState(to.c1, spec, label = "light1")
    val c2 by animateColorAsState(to.c2, spec, label = "light2")
    val c3 by animateColorAsState(to.c3, spec, label = "light3")
    return keptBehind {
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
        // The orbs fade all the way out, so none shows an edge beside a pane. The panes show them blurred.
        val shown = LightColors(base, c1, c2, c3)
        for (o in orbs(mood, shown)) {
            val fade = if (dark) 0.55f else 1f
            val centre = Offset(size.width * o.x, size.height * o.y)
            val r = size.width * o.r * 1.35f
            drawCircle(
                Brush.radialGradient(0f to o.c.copy(alpha = 0.6f * fade), 0.5f to o.c.copy(alpha = 0.22f * fade), 1f to o.c.copy(alpha = 0f), center = centre, radius = r),
                r, centre,
            )
        }
        drawRect(lightWash(dark))
    }.onSizeChanged { LightRoot.size = it.toSize() }
}
