package dev.phonebridge.app.ui.components

import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Matrix
import android.graphics.Shader
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.layer.CompositingStrategy
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toIntSize
import androidx.compose.ui.unit.toSize
import dev.phonebridge.app.ui.moves
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlin.math.sqrt

/*
 * The Relay look's wallpaper (docs/v2/design/THEME-FINAL-2026-12.md, "Glass"), the PC's `frost.rs` on the phone: behind
 * every screen two ripples, one from the PC and one from this phone, whose colours are the connection's state, and the
 * frosted copy of them that every pane shows.
 */

/** The ground, the PC's ripple, the phone's ripple and the ball between them. */
data class LightColors(val base: Color, val pc: Color, val phone: Color, val ball: Color)

private fun of(base: Long, pc: Long, phone: Long, ball: Long) =
    LightColors(Color(0xFF000000 or base), Color(0xFF000000 or pc), Color(0xFF000000 or phone), Color(0xFF000000 or ball))

fun lightColors(mood: Mood, dark: Boolean): LightColors = when (mood) {
    Mood.On -> if (dark) of(0x080B1A, 0x2A46C6, 0x0C6975, 0x863823) else of(0xF1F4FF, 0x7E98FF, 0x1FB3C1, 0xFF9072)
    // While something moves only the phone's ripple turns warm: the screen must not change colour for a file.
    Mood.Sending -> if (dark) of(0x080B1A, 0x2A46C6, 0x7E4A10, 0x863823) else of(0xF1F4FF, 0x7E98FF, 0xFFB25A, 0xFF9072)
    Mood.Connecting -> if (dark) of(0x080B1A, 0x263C9C, 0x23405F, 0x3E3182) else of(0xEEF1FB, 0x8FA6F5, 0x9DB4D6, 0xB9AEEC)
    Mood.Paused -> if (dark) of(0x0A0C16, 0x333D68, 0x1F444C, 0x3D365C) else of(0xEDEFF5, 0xA3ACCB, 0x9CC2C9, 0xB4AECB)
    Mood.Off -> if (dark) of(0x0B0C12, 0x2E3344, 0x20242F, 0x2A2E3D) else of(0xEFF0F4, 0xB4BBCB, 0xC3C8D4, 0xC0C5D2)
}

/** [a] moved [t] of the way to [b], each of red, green and blue by itself, as the PC mixes. */
private fun mix(a: Color, b: Color, t: Float): Color =
    Color(a.red + (b.red - a.red) * t, a.green + (b.green - a.green) * t, a.blue + (b.blue - a.blue) * t)

/** One round sheet: its colour, its middle in fractions of the screen, and its radius of the longer side. */
class Disc(val color: Color, val x: Float, val y: Float, val r: Float)

/** Each sheet has more of the ripple's colour than the one it lies on. */
private val StrengthLight = floatArrayOf(0.16f, 0.34f, 0.54f, 0.72f, 0.88f)
private val StrengthDark = floatArrayOf(0.16f, 0.33f, 0.50f, 0.66f, 0.80f)
private val PcRings = floatArrayOf(0.50f, 0.40f, 0.305f, 0.215f, 0.13f)
private val PhoneRings = floatArrayOf(0.46f, 0.365f, 0.275f, 0.19f, 0.11f)

/** The sheets of a state from the lowest to the highest, laid for an upright screen. */
fun discs(mood: Mood, dark: Boolean): List<Disc> {
    val l = lightColors(mood, dark)
    val strength = if (dark) StrengthDark else StrengthLight
    // Each lies a little off its neighbour, as if thrown.
    fun pc(k: Int) = Disc(mix(l.base, l.pc, strength[k]), 0.05f + 0.010f * k, 0.02f + 0.006f * k, PcRings[k])
    fun phone(k: Int) = Disc(mix(l.base, l.phone, strength[k]), 1f - 0.012f * k, 0.80f - 0.004f * k, PhoneRings[k])
    // The ball lies behind the head of every page: sharp beside the glass, soft under it.
    val ball = Disc(l.ball, 0.74f, 0.105f, 0.085f)
    return listOf(phone(0), pc(0), phone(1), pc(1), ball) + (2..4).flatMap { listOf(phone(it), pc(it)) }
}

/** The light a sheet's edge catches: white at this strength at the rim, none from [RIM_FROM] of the radius inward. */
fun rimLight(dark: Boolean): Float = if (dark) 0.10f else 0.34f

private const val RIM_FROM = 0.78f

/** The shadow a sheet throws on the one below: its colour, and its alpha at the sheet's edge. */
fun sheetShadow(dark: Boolean): Pair<Color, Float> = if (dark) Color(0xFF000000) to 0.50f else Color(0xFF3A50B0) to 0.16f

/** How much more colour frosted glass shows than lies behind it: it gathers it. */
internal const val GATHER = 1.7f

/** The tint over the frosted wallpaper of a pane that holds text: its colour and alpha. */
fun glassTint(dark: Boolean): Pair<Color, Float> = if (dark) Color(0xFF161C38) to 0.58f else Color(0xFFFFFFFF) to 0.70f

/** A round shadow at [mid]: [color] at [alpha] up to [inner], falling softly to nothing at [outer]. */
internal fun DrawScope.halo(mid: Offset, inner: Float, outer: Float, color: Color, alpha: Float) {
    val t = inner / outer
    fun at(k: Float, a: Float) = (t + (1f - t) * k) to color.copy(alpha = alpha * a)
    val fall = arrayOf(at(0f, 1f), at(0.25f, 0.854f), at(0.5f, 0.5f), at(0.75f, 0.146f), at(1f, 0f))
    drawCircle(Brush.radialGradient(*fall, center = mid, radius = outer), outer, mid)
}

private fun DrawScope.paint(mood: Mood, dark: Boolean) {
    drawRect(lightColors(mood, dark).base)
    val (shade, alpha) = sheetShadow(dark)
    for (d in discs(mood, dark)) {
        val mid = Offset(d.x * size.width, d.y * size.height)
        val r = d.r * size.maxDimension
        halo(mid + Offset(0f, 5.dp.toPx()), r, r + 26.dp.toPx(), shade, alpha)
        val sheet = arrayOf(0f to d.color, RIM_FROM to d.color, 1f to mix(d.color, Color.White, rimLight(dark)))
        drawCircle(Brush.radialGradient(*sheet, center = mid, radius = r), r, mid)
    }
}

/** The frosted copy is kept this much smaller: nothing in it is sharp. */
private const val SMALLER = 12f

/** How deep the frost is. */
private val Depth = 26.dp

/** The wallpaper on [w] by [h] pixels as frosted glass shows it: blurred by [sigma] pixels, with more of its colour. */
internal fun frosted(mood: Mood, dark: Boolean, w: Int, h: Int, sigma: Float): IntArray {
    val light = lightColors(mood, dark)
    val c = Array(3) { FloatArray(w * h) }
    fun fill(color: Color, from: Int, to: Int) {
        c[0].fill(color.red, from, to)
        c[1].fill(color.green, from, to)
        c[2].fill(color.blue, from, to)
    }
    fill(light.base, 0, w * h)
    for (d in discs(mood, dark)) {
        val r = d.r * maxOf(w, h)
        for (y in 0 until h) {
            val up = y + 0.5f - d.y * h
            val half = sqrt((r * r - up * up).coerceAtLeast(0f))
            val from = (d.x * w - half).roundToInt().coerceIn(0, w)
            val to = (d.x * w + half).roundToInt().coerceIn(from, w)
            fill(d.color, y * w + from, y * w + to)
        }
    }
    c.forEach { blur(it, w, h, sigma) }
    return IntArray(w * h) { i ->
        val r = c[0][i]
        val g = c[1][i]
        val b = c[2][i]
        val grey = (1f - GATHER) * (0.213f * r + 0.715f * g + 0.072f * b)
        Color((GATHER * r + grey).coerceIn(0f, 1f), (GATHER * g + grey).coerceIn(0f, 1f), (GATHER * b + grey).coerceIn(0f, 1f)).toArgb()
    }
}

/** [frost] under a pane's tint. */
internal fun tinted(frost: IntArray, dark: Boolean): IntArray {
    val (tint, alpha) = glassTint(dark)
    return IntArray(frost.size) { mix(Color(frost[it]), tint, alpha).toArgb() }
}

/** Three box blurs each way come very close to a Gaussian of [sigma]. The picture goes on beyond its edges. */
private fun blur(c: FloatArray, w: Int, h: Int, sigma: Float) {
    val r = ((sqrt(4 * sigma * sigma + 1) - 1) / 2).roundToInt().coerceAtLeast(1)
    val line = FloatArray(maxOf(w, h))
    fun pass(from: Int, step: Int, n: Int) {
        for (i in 0 until n) line[i] = c[from + i * step]
        var sum = r * line[0]
        for (i in 0..r) sum += line[minOf(i, n - 1)]
        for (i in 0 until n) {
            c[from + i * step] = sum / (2 * r + 1)
            sum += line[minOf(i + r + 1, n - 1)] - line[maxOf(i - r, 0)]
        }
    }
    repeat(3) {
        for (y in 0 until h) pass(y * w, 1, w)
        for (x in 0 until w) pass(x, w, h)
    }
}

/** The wallpaper of one state: sharp for the screen, frosted for the panes. Each is painted once and kept. */
@Stable
internal class Sheet(val mood: Mood, val dark: Boolean, comes: Boolean) {
    /** How far it has come in over the one before it. */
    val come = Animatable(if (comes) 0f else 1f)
    var layer: GraphicsLayer? = null
    private var painted = Size.Zero
    private var frostedAt = Size.Zero
    private var bare: Brush? = null
    private var pane: Brush? = null

    fun lay(on: DrawScope) = with(on) {
        val layer = layer ?: return
        if (painted != size) {
            painted = size
            layer.compositingStrategy = CompositingStrategy.Offscreen
            layer.record(Density(density, fontScale), layoutDirection, size.toIntSize()) { paint(mood, dark) }
        }
        layer.alpha = come.value
        drawLayer(layer)
    }

    /** What a pane shows, lying where the screen has it: under its tint, or without for a bar that lays its own. */
    fun frost(on: DrawScope, screen: Size, tint: Boolean): Brush = with(on) {
        if (frostedAt != screen) {
            frostedAt = screen
            val w = ceil(screen.width / SMALLER).toInt().coerceAtLeast(1)
            val h = ceil(screen.height / SMALLER).toInt().coerceAtLeast(1)
            val frost = frosted(mood, dark, w, h, Depth.toPx() / SMALLER)
            bare = brush(frost, w, h)
            pane = brush(tinted(frost, dark), w, h)
        }
        checkNotNull(if (tint) pane else bare)
    }

    private fun brush(pixels: IntArray, w: Int, h: Int): Brush {
        val picture = Bitmap.createBitmap(pixels, w, h, Bitmap.Config.ARGB_8888)
        val shader = BitmapShader(picture, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP)
        shader.setLocalMatrix(Matrix().apply { setScale(SMALLER, SMALLER) })
        return ShaderBrush(shader)
    }
}

/** What the screens of a window lie on. A new state's wallpaper comes in over the old one. */
@Stable
class Wall {
    internal var size by mutableStateOf(Size.Zero)
    internal val sheets = mutableStateListOf<Sheet>()

    internal fun show(mood: Mood, dark: Boolean, travels: Boolean) {
        val last = sheets.lastOrNull()
        if (last?.mood == mood && last.dark == dark) return
        // The words change colour at once with the theme, so the ground does too.
        val comes = travels && last?.dark == dark
        if (!comes) sheets.clear()
        sheets.add(Sheet(mood, dark, comes))
    }
}

/** The wallpaper under this part of the screen; none in the Native look, with transparency turned down and in Lite mode. */
val LocalWall = staticCompositionLocalOf<Wall?> { null }

private const val COMES_MS = 900

@Composable
internal fun rememberWall(mood: Mood, dark: Boolean): Wall {
    val wall = remember { Wall() }
    // Not after the composition: the frame that has the new colours of the words must have the new ground too.
    wall.show(mood, dark, moves())
    for (sheet in wall.sheets.toList()) key(sheet) {
        sheet.layer = rememberGraphicsLayer()
        LaunchedEffect(sheet) {
            sheet.come.animateTo(1f, tween(COMES_MS))
            val under = wall.sheets.indexOf(sheet)
            if (under > 0) wall.sheets.removeRange(0, under)
        }
    }
    return wall
}

/** Lays the wallpaper behind everything on the screen. */
internal fun Modifier.wallpaper(wall: Wall): Modifier =
    onSizeChanged { wall.size = it.toSize() }.drawBehind { wall.sheets.forEach { it.lay(this) } }
