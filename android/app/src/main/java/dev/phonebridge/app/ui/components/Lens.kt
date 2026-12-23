package dev.phonebridge.app.ui.components

import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asComposeRenderEffect
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.layer.GraphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import android.graphics.RenderEffect as PlatformEffect
import dev.phonebridge.app.ui.BlurMode
import dev.phonebridge.app.ui.blurMode

/*
 * The lens of the floating bars: a blurred copy of what scrolls under a bar, bent along the bar's edge on
 * Android 13 and later, only blurred on Android 12, and nothing below that (the painted frost stays).
 */

/** How much a bar's tint covers what is under it: bare words need more than words on their own buttons. */
const val TINT_BUTTONS = 0.45f

/** A dark tint needs more: a bright thing behind it would wash the light words out. */
fun tintBare(dark: Boolean): Float = if (dark) 0.72f else 0.55f

/** The tint over the blurred copy: white, or the dark navy. */
fun lensTint(dark: Boolean, alpha: Float = tintBare(dark)): Color = (if (dark) Color(0xFF111735) else Color.White).copy(alpha = alpha)

/** What a bar looks at: the scrolling content's drawing, and where the bars lie over it (root coordinates). */
@Stable
class LensSource {
    var layer: GraphicsLayer? by mutableStateOf(null)
    var origin by mutableStateOf(Offset.Zero)
    val bars = mutableStateMapOf<Any, Pair<Rect, Float>>()
}

/** The source of the screen shown; null where nothing scrolls under a bar. */
val LocalLens = compositionLocalOf<LensSource?> { null }

/** Records the content for the bars to look at, and leaves it out where a bar lies: no sharp words under glass. */
@Composable
fun Modifier.lensSource(source: LensSource?): Modifier {
    if (source == null || !glassOn() || !lensOn()) return this
    val layer = rememberGraphicsLayer()
    DisposableEffect(source, layer) {
        source.layer = layer
        onDispose { source.layer = null }
    }
    return onGloballyPositioned { source.origin = it.positionInRoot() }.drawWithCache {
        // One clip for each bar: a single rounded rectangle is cut on the graphics chip without a mask.
        val under = source.bars.values.map { (rect, corner) ->
            Path().apply { addRoundRect(RoundRect(rect.translate(-source.origin), CornerRadius(corner))) }
        }
        onDrawWithContent {
            layer.record { this@onDrawWithContent.drawContent() }
            withTransform({ under.forEach { clipPath(it, ClipOp.Difference) } }) { drawLayer(layer) }
        }
    }
}

private const val BEND = """
uniform shader content;
uniform float2 size;
uniform float corner;
uniform float band;
uniform float bend;
float edge(float2 p) {
    float2 q = abs(p - size * 0.5) - size * 0.5 + corner;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - corner;
}
half4 main(float2 p) {
    float d = edge(p);
    float t = clamp(1.0 + d / band, 0.0, 1.0);
    float2 out_ = float2(edge(p + float2(1.0, 0.0)) - d, edge(p + float2(0.0, 1.0)) - d);
    return content.eval(p - out_ * bend * t * t);
}
"""

/** Whether the lens is drawn: the blur needs Android 12, and Lite mode has no blur. Without it the painted frost stays. */
@Composable
fun lensOn(): Boolean = blurMode(Build.VERSION.SDK_INT, LocalModes.current) == BlurMode.Blur

/** Draws the lens inside a bar with corners of [corner], and the bar's edge over it. Put it after the bar's own frost. */
@Composable
fun Modifier.lens(source: LensSource?, corner: Dp, tintAlpha: Float? = null): Modifier {
    if (source == null || !glassOn() || !lensOn() || Build.VERSION.SDK_INT < 31) return this
    val copy = rememberGraphicsLayer()
    val dark = dev.phonebridge.app.ui.isDark()
    val tint = lensTint(dark, tintAlpha ?: tintBare(dark))
    val key = remember { Any() }
    var at by remember { mutableStateOf(Offset.Zero) }
    // The shader is built once. A phone that refuses it keeps the blur.
    val shader = remember {
        if (Build.VERSION.SDK_INT < 33) null else try {
            RuntimeShader(BEND)
        } catch (e: IllegalArgumentException) {
            dev.phonebridge.app.AppLog.event("events", "lens_shader_refused", "why" to (e.message ?: "").take(80))
            null
        }
    }
    DisposableEffect(source) { onDispose { source.bars.remove(key) } }
    val round = with(LocalDensity.current) { corner.toPx() }
    return onGloballyPositioned {
        at = it.positionInRoot()
        source.bars[key] = Rect(at, it.size.toSize()) to round
    }.drawWithCache {
        val radius = corner.toPx()
        val shape = Path().apply { addRoundRect(RoundRect(Rect(Offset.Zero, size), CornerRadius(radius))) }
        val blur = PlatformEffect.createBlurEffect(14.dp.toPx(), 14.dp.toPx(), Shader.TileMode.CLAMP)
        val effect = if (shader != null && Build.VERSION.SDK_INT >= 33) {
            shader.setFloatUniform("size", size.width, size.height)
            shader.setFloatUniform("corner", radius)
            shader.setFloatUniform("band", 24.dp.toPx())
            shader.setFloatUniform("bend", 22.dp.toPx())
            PlatformEffect.createChainEffect(PlatformEffect.createRuntimeShaderEffect(shader, "content"), blur)
        } else {
            blur
        }
        copy.renderEffect = effect.asComposeRenderEffect()
        onDrawBehind {
            // On a screen where nothing scrolls under the bar, only the tint and the edge: one bar on every tab.
            val under = source.layer
            clipPath(shape) {
                if (under != null) {
                    copy.record { translate(source.origin.x - at.x, source.origin.y - at.y) { drawLayer(under) } }
                    drawLayer(copy)
                }
                drawRect(tint)
            }
            floatingEdge(radius, dark)
        }
    }
}
