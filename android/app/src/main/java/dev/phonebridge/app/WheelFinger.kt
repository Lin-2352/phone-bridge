package dev.phonebridge.app

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sign

/** The part of the screen a wheel's finger stays in, clear of the status bar, the navigation bar and the back gesture. */
private const val EDGE = 0.08f

/** How much of the way left the finger goes in one frame (about 120 ms for a notch at 120 Hz). */
private const val EASE = 0.3f

/**
 * The finger a mouse wheel moves over the screen. Out of room, it lifts and presses again further back, so a long page
 * scrolls on. Android takes a stroke shorter than [slop] for a tap, so it presses only for more than that.
 */
class WheelFinger(private val w: Float, private val h: Float, private val slop: Float) {
    sealed interface Step {
        data class Press(val x: Float, val y: Float) : Step
        data class Move(val x: Float, val y: Float) : Step
        data object Lift : Step
        data object Wait : Step
        data object End : Step
    }

    var down = false
        private set
    private var pointerX = 0f
    private var pointerY = 0f
    private var x = 0f
    private var y = 0f
    private var leftX = 0f
    private var leftY = 0f
    private var startX = 0f
    private var startY = 0f
    private var travelled = 0f
    private var pressedBefore = false

    /** The wheel turned over the pointer: the finger has [dx], [dy] further to go. */
    fun notch(dx: Float, dy: Float, px: Float, py: Float) {
        pointerX = px
        pointerY = py
        leftX += dx
        leftY += dy
    }

    /** The next frame's step. [idle]: the wheel has not turned for a moment. */
    fun frame(idle: Boolean): Step {
        val far = max(abs(leftX), abs(leftY))
        if (!down) {
            if (far <= slop) return if (idle) Step.End else Step.Wait
            // A stroke's first [slop] scrolls nothing: made up for from the second one on, where it would show as a loss.
            if (pressedBefore) if (abs(leftY) >= abs(leftX)) leftY += slop * sign(leftY) else leftX += slop * sign(leftX)
            x = start(pointerX, leftX, w)
            y = start(pointerY, leftY, h)
            startX = x
            startY = y
            travelled = 0f
            down = true
            pressedBefore = true
            return Step.Press(x, y)
        }
        if (far < 1f) {
            if (!idle) return Step.Wait
            safeEnd()?.let { return move(it.first, it.second) }
            down = false
            return Step.Lift
        }
        val nx = (x + leftX * EASE).coerceIn(w * EDGE, w * (1 - EDGE))
        val ny = (y + leftY * EASE).coerceIn(h * EDGE, h * (1 - EDGE))
        if (nx == x && ny == y) {
            // At the edge: too little left to press for again is dropped.
            if (far <= slop) { leftX = 0f; leftY = 0f }
            safeEnd()?.let { return move(it.first, it.second) }
            down = false
            return Step.Lift
        }
        leftX -= nx - x
        leftY -= ny - y
        return move(nx, ny)
    }

    /** Where the finger must still go for its lift not to be a tap (the wheel turned back at once); null when it may lift. */
    fun safeEnd(): Pair<Float, Float>? {
        if (!down || travelled > slop) return null
        val step = if (startY < h / 2) slop * 1.5f else -slop * 1.5f
        return startX to startY + step
    }

    private fun move(nx: Float, ny: Float): Step {
        x = nx
        y = ny
        travelled = max(travelled, max(abs(x - startX), abs(y - startY)))
        return Step.Move(x, y)
    }

    /** At the pointer, or as far back from it as the way [left] needs (half the screen at most). */
    private fun start(pointer: Float, left: Float, size: Float): Float {
        val need = min(abs(left), size / 2) * sign(left)
        return pointer.coerceIn(size * EDGE - min(need, 0f), size * (1 - EDGE) - max(need, 0f))
    }
}
