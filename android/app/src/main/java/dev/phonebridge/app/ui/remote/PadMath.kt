package dev.phonebridge.app.ui.remote

import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.hypot

/** One thing the pad sends: pointer pixels, or wheel units (120 a notch, up and right positive as Windows counts). */
data class PadOut(val kind: Kind, val x: Int, val y: Int) { enum class Kind { Move, Scroll } }

/** Pointer travel per dp of finger travel, before the speed gain. */
private const val POINTER_SCALE = 1.6f

/** Wheel units per dp. */
private const val SCROLL_SCALE = 4f

/** A scroll chooses its way (up and down, or sideways) once the fingers went this far, in dp. */
private const val AXIS_DP = 2f

/** A lifted scroll runs on above this speed and rests below [REST], in dp per ms. */
private const val FLICK = 0.25f
private const val REST = 0.02f

/** How fast a running scroll slows down: to a third in this many ms, as Android's own lists feel. */
private const val COAST_MS = 325f

/** Faster swipes travel further (light acceleration on top of Windows'). [dpPerMs] is time-based: how often the phone reports touches does not matter. */
private fun gain(dpPerMs: Float): Float = 1.1f + (dpPerMs * 0.7f).coerceAtMost(1.4f)

/**
 * The fingers on the pad as what the PC gets. Distances are in dp. Once two fingers were down the touch is a scroll
 * until every finger is up, so the one that lifts last never throws the pointer. [speed] is the person's own setting.
 */
class PadGesture(private val speed: Float = 1f) {
    private var scrolling = false
    private var sideways: Boolean? = null
    private var wayX = 0f
    private var wayY = 0f
    private var restX = 0f
    private var restY = 0f
    private var velocity = 0f

    /** The first finger came down. */
    fun down() {
        scrolling = false
        sideways = null
        wayX = 0f; wayY = 0f; restX = 0f; restY = 0f; velocity = 0f
    }

    /** [fingers] moved by [dx], [dy] on average in [ms]; null when there is nothing to send. */
    fun move(fingers: Int, dx: Float, dy: Float, ms: Long): PadOut? {
        val t = ms.coerceAtLeast(1)
        if (fingers < 2) {
            if (scrolling) return null
            val g = gain(hypot(dx, dy) / t) * POINTER_SCALE * speed
            return out(PadOut.Kind.Move, dx * g, dy * g)
        }
        if (!scrolling) { restX = 0f; restY = 0f }
        scrolling = true
        wayX += dx; wayY += dy
        val side = sideways ?: run {
            if (hypot(wayX, wayY) < AXIS_DP) return null
            // Pages are read down: sideways only when it is clearly meant.
            (abs(wayX) > abs(wayY) * 1.5f).also { sideways = it }
        }
        val along = if (side) dx else dy
        // Light smoothing: the last event before a lift is often a short one.
        velocity = velocity * 0.6f + along / t * 0.4f
        return scroll(along)
    }

    /** Whether the scroll runs on after the fingers left, [sinceLastMoveMs] after they last moved. */
    fun coasts(sinceLastMoveMs: Long): Boolean = scrolling && sinceLastMoveMs < 50 && abs(velocity) > FLICK

    /** The next [ms] of a running scroll; null when it has come to rest. */
    fun coast(ms: Long): PadOut? {
        if (abs(velocity) < REST) return null
        val step = velocity * ms
        velocity *= exp(-ms / COAST_MS)
        return scroll(step) ?: PadOut(PadOut.Kind.Scroll, 0, 0)
    }

    private fun scroll(along: Float): PadOut? =
        if (sideways == true) out(PadOut.Kind.Scroll, -along * SCROLL_SCALE, 0f) else out(PadOut.Kind.Scroll, 0f, along * SCROLL_SCALE)

    /** Whole units go, the fraction waits for the next one. */
    private fun out(kind: PadOut.Kind, x: Float, y: Float): PadOut? {
        restX += x; restY += y
        val ix = restX.toInt()
        val iy = restY.toInt()
        if (ix == 0 && iy == 0) return null
        restX -= ix; restY -= iy
        return PadOut(kind, ix, iy)
    }
}

/** What typing did to the text: so many characters gone from its end, then [text]. */
data class Typed(val back: Int, val text: String)

/**
 * The keys that turn [old] into [new]. The phone's keyboard hands over the whole text each time, sometimes twice before
 * the field is drawn again, and may change the last word: only the difference is sent.
 */
fun typedChange(old: String, new: String): Typed {
    var same = old.commonPrefixWith(new).length
    if (same > 0 && old[same - 1].isHighSurrogate()) same--
    return Typed(old.codePointCount(same, old.length), new.substring(same))
}
