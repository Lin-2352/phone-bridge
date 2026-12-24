package dev.phonebridge.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Canvas
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.CanvasDrawScope
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.GlobalPositionAwareModifierNode
import androidx.compose.ui.node.ModifierNodeElement
import androidx.compose.ui.node.invalidateDraw
import androidx.compose.ui.platform.InspectorInfo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.Tokens
import dev.phonebridge.app.ui.isDark
import kotlin.math.roundToInt

/*
 * The Relay look's frosted glass (docs/v2/design/THEME-FINAL-2026-12.md, "Glass"): a pane shows the wallpaper behind it
 * blurred, under one tint, with light on its edge and a soft shadow around it.
 */

/** A card on the page, or a bar that floats over what scrolls. */
enum class Tier { Content, Floating }

/** Which piece of its card a row draws, where a list lays a card out row by row. */
enum class Part(val begins: Boolean, val ends: Boolean) {
    Whole(true, true), Top(true, false), Middle(false, false), Bottom(false, true);

    companion object {
        /** The piece of the row at [index] of [count]. */
        fun of(index: Int, count: Int): Part = when {
            count <= 1 -> Whole
            index == 0 -> Top
            index == count - 1 -> Bottom
            else -> Middle
        }
    }
}

/** White on the edge of a pane, at its two lit corners and between them. */
fun edgeLight(dark: Boolean): Pair<Float, Float> = if (dark) 0.34f to 0.08f else 0.95f to 0.40f

/** White along the top of a pane, gone a little further down. */
fun gloss(dark: Boolean): Float = if (dark) 0.07f else 0.16f

/** The soft shadow around a pane, in dp. */
data class Shade(val color: Color, val alpha: Float, val blur: Float, val dy: Float)

/** A bar casts the one shadow of `Tokens.Surface`. Cards stand close together and cast half of it. */
fun shadeOf(tier: Tier, dark: Boolean): Shade {
    val k = if (dark) 1 else 0
    val part = if (tier == Tier.Floating) 1f else 0.5f
    val t = Tokens.Surface
    return Shade(Color(t.ShadowRgb[k]), t.ShadowAlpha[k] * part, t.ShadowBlur * part, t.ShadowDy * part)
}

/** Whether panes are glass now. */
@Composable
fun glassOn(): Boolean = LocalWall.current != null

/** A pane with corners of [corner]: frosted glass on the wallpaper, a solid card where there is none. */
@Composable
fun Modifier.pane(corner: Dp, tier: Tier = Tier.Content, part: Part = Part.Whole): Modifier {
    val shape = if (part == Part.Whole) RoundedCornerShape(corner) else PieceShape(corner, part)
    if (!LocalLit.current) return clip(shape).background(cardColor())
    val wall = LocalWall.current
    val lens = wall != null && tier == Tier.Floating && lensOn()
    // The clip gives what lies on the pane a layer of its own: the pane is painted again as it moves, its words are not.
    return then(GlassElement(wall, cardColor(), isDark(), corner, tier, part, lens)).clip(shape)
}

/** The outline of a piece: its card's, which goes on past the end where the next piece begins. */
private data class PieceShape(val corner: Dp, val part: Part) : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density): Outline {
        val r = with(density) { corner.toPx() }.coerceAtMost(size.minDimension / 2)
        return Outline.Rounded(RoundRect(cardOf(size, part, r), CornerRadius(r)))
    }
}

/** The card a piece of [size] is cut from, seen from the piece; past its open ends it goes on by [over]. */
private fun cardOf(size: Size, part: Part, over: Float): Rect =
    Rect(0f, if (part.begins) 0f else -over, size.width, if (part.ends) size.height else size.height + over)

/** The 1 px edge of a solid card. */
fun hairline(dark: Boolean): Color {
    val k = if (dark) 1 else 0
    return Color(Tokens.Surface.HairlineRgb[k]).copy(alpha = Tokens.Surface.HairlineAlpha[k])
}

private data class GlassElement(
    /** What the pane shows frosted; without it the pane is [solid]. */
    val wall: Wall?,
    val solid: Color,
    val dark: Boolean,
    val corner: Dp,
    val tier: Tier,
    val part: Part,
    val lens: Boolean,
) : ModifierNodeElement<GlassNode>() {
    override fun create() = GlassNode(this)

    override fun update(node: GlassNode) {
        node.look = this
        node.invalidateDraw()
    }

    override fun InspectorInfo.inspectableProperties() {
        name = "glass"
    }
}

/** Shows the frosted wallpaper where the pane lies on the screen, and again wherever it moves. */
private class GlassNode(var look: GlassElement) : Modifier.Node(), DrawModifierNode, GlobalPositionAwareModifierNode {
    private var at = Offset.Zero
    private val shine = Shine()

    override fun onGloballyPositioned(coordinates: LayoutCoordinates) {
        val now = coordinates.positionInRoot()
        if (now == at) return
        at = now
        invalidateDraw()
    }

    override fun ContentDrawScope.draw() {
        // The tab bar folded away by the keyboard has no shadow either.
        if (size.isEmpty()) return
        val r = look.corner.toPx().coerceAtMost(size.minDimension / 2)
        val shade = shadeOf(look.tier, look.dark)
        val reach = (shade.blur + shade.dy).dp.toPx()
        val card = cardOf(size, look.part, r + reach)
        if (look.part == Part.Whole) {
            card(card, r, shade)
        } else {
            val (top, bottom) = (if (look.part.begins) -reach else 0f) to (if (look.part.ends) size.height + reach else size.height)
            clipRect(-reach, top, size.width + reach, bottom) { card(card, r, shade) }
        }
        drawContent()
    }

    private fun DrawScope.card(card: Rect, r: Float, shade: Shade) {
        val round = CornerRadius(r)
        val wall = look.wall
        if (wall == null) {
            val px = 1.dp.toPx()
            drawRoundRect(look.solid, card.topLeft, card.size, round)
            drawRoundRect(hairline(look.dark), card.topLeft + Offset(px / 2, px / 2), Size(card.width - px, card.height - px), CornerRadius(r - px / 2), style = Stroke(px))
            return
        }
        shadow(card, r, look.corner.toPx(), shade)
        translate(-at.x, -at.y) {
            for (sheet in wall.sheets) {
                val frost = sheet.frost(this, wall.size, tint = !look.lens)
                drawRoundRect(frost, card.topLeft + at, card.size, round, alpha = sheet.come.value)
            }
        }
        // Where the lens is drawn it draws the light over its own tint.
        if (!look.lens) with(shine) { on(card, r, look.dark, look.part) }
    }
}

/** The light on a pane: along its top, and on its edge, brightest at two opposite corners. */
internal class Shine {
    private var of: Any? = null
    private var top: Brush = SolidColor(Color.Transparent)
    private var edge: Brush = SolidColor(Color.Transparent)

    fun DrawScope.on(card: Rect, corner: Float, dark: Boolean, part: Part = Part.Whole) {
        val now = listOf(size, dark, part)
        if (of != now) {
            of = now
            val (lit, between) = edgeLight(dark)
            fun white(a: Float) = Color.White.copy(alpha = a)
            val (w, h) = size
            // A piece has one lit corner or none, and its light is gone where the next piece begins.
            val gone = 1f / (1f / (w * w) + 1f / (h * h))
            val fall = Offset(gone / w, gone / h)
            edge = when (part) {
                Part.Whole -> Brush.linearGradient(0f to white(lit), 0.42f to white(between), 0.72f to white(between), 1f to white(lit), start = card.topLeft, end = card.bottomRight)
                Part.Top -> Brush.linearGradient(listOf(white(lit), white(between)), Offset.Zero, fall)
                Part.Middle -> SolidColor(white(between))
                Part.Bottom -> Brush.linearGradient(listOf(white(lit), white(between)), Offset(w, h), Offset(w, h) - fall)
            }
            top = Brush.verticalGradient(listOf(white(gloss(dark)), white(0f)), card.top, card.top + minOf(0.46f * card.height, 64.dp.toPx()))
        }
        if (part.begins) drawRoundRect(top, card.topLeft, card.size, CornerRadius(corner))
        val px = 1.dp.toPx()
        drawRoundRect(edge, card.topLeft + Offset(px / 2, px / 2), Size(card.width - px, card.height - px), CornerRadius(corner - px / 2), style = Stroke(px))
    }
}

/** Round shadows, one for each corner radius: its quarters go to the corners, its middle is stretched along the sides. */
internal val shadows = HashMap<Any, ImageBitmap>()

/** The shadow of [card]. A low one has smaller corners than its [full] ones, and squeezes their picture: one that folds away makes no new one in every frame. */
private fun DrawScope.shadow(card: Rect, corner: Float, full: Float, shade: Shade) {
    val inner = corner.roundToInt().coerceAtLeast(1)
    val kept = full.roundToInt().coerceAtLeast(1)
    val reach = shade.blur.dp.toPx().roundToInt()
    val c = kept + reach
    val n = 2 * c + 1
    val round = shadows.getOrPut(Triple(kept, reach, shade)) {
        ImageBitmap(n, n).also { picture ->
            CanvasDrawScope().draw(this, layoutDirection, Canvas(picture), Size(n.toFloat(), n.toFloat())) {
                halo(center, kept.toFloat(), c.toFloat(), shade.color, shade.alpha)
            }
        }
    }
    // Whole pixels: between two pieces that share half a pixel a line would show.
    fun ends(a: Float, b: Float): IntArray {
        val (from, to) = a.roundToInt() to b.roundToInt()
        return intArrayOf(from - reach, from + inner, maxOf(to - inner, from + inner), to + reach)
    }
    val dy = shade.dy.dp.toPx()
    val xs = ends(card.left, card.right)
    val ys = ends(card.top + dy, card.bottom + dy)
    val from = intArrayOf(0, c, c + 1, n)
    for (i in 0..2) for (j in 0..2) {
        val to = IntSize(xs[i + 1] - xs[i], ys[j + 1] - ys[j])
        if ((i == 1 && j == 1) || to.width <= 0 || to.height <= 0) continue
        drawImage(
            round,
            IntOffset(from[i], from[j]),
            IntSize(from[i + 1] - from[i], from[j + 1] - from[j]),
            IntOffset(xs[i], ys[j]),
            to,
            filterQuality = if (inner == kept) FilterQuality.None else FilterQuality.Low,
        )
    }
}
