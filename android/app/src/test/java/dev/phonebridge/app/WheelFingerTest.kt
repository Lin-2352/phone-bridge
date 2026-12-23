package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

/** Bug 3: the wheel stopped at the screen's edge, and a small turn there was a tap. */
class WheelFingerTest {
    private val w = 1080f
    private val h = 2412f
    private val slop = 20f

    private class Run(val scrolled: Float, val presses: List<Float>, val shortest: Float)

    /** Runs the wheel until it ends; what the page scrolled (each stroke loses its first [slop]), and each stroke's length. */
    private fun run(f: WheelFinger, notches: List<Float>, pointerY: Float): Run {
        notches.forEach { f.notch(0f, it, w / 2, pointerY) }
        val presses = ArrayList<Float>()
        val strokes = ArrayList<Float>()
        var start = 0f
        var last = 0f
        var scrolled = 0f
        repeat(2_000) {
            when (val s = f.frame(idle = true)) {
                is WheelFinger.Step.Press -> { start = s.y; last = s.y; presses += s.y }
                is WheelFinger.Step.Move -> last = s.y
                WheelFinger.Step.Lift -> { strokes += abs(last - start); scrolled += last - start }
                WheelFinger.Step.Wait -> {}
                WheelFinger.Step.End -> return Run(scrolled, presses, strokes.minOrNull() ?: 0f)
            }
        }
        error("the wheel never ended")
    }

    @Test fun a_long_turn_goes_on_past_the_edge() {
        val r = run(WheelFinger(w, h, slop), List(12) { -h / 5 }, pointerY = 300f)
        val lost = (r.presses.size - 1) * slop
        assertEquals(-12 * h / 5, r.scrolled + lost, 2f)
        assertTrue(r.presses.size > 1)
    }

    @Test fun it_never_presses_on_the_system_bars() {
        for (y in listOf(1f, h - 2f)) for (dir in listOf(1f, -1f)) {
            run(WheelFinger(w, h, slop), List(8) { dir * h / 5 }, y).presses.forEach { assertTrue("$it", it in h * 0.08f..h * 0.92f) }
        }
    }

    @Test fun a_turn_too_small_to_scroll_presses_nothing() =
        assertTrue(run(WheelFinger(w, h, slop), listOf(8f), 1000f).presses.isEmpty())

    @Test fun turning_back_at_once_is_not_a_tap() {
        val f = WheelFinger(w, h, slop)
        f.notch(0f, 60f, w / 2, 1000f)
        assertTrue(f.frame(idle = false) is WheelFinger.Step.Press)
        val r = run(f, listOf(-60f), 1000f)
        assertTrue("${r.shortest}", r.shortest > slop || r.shortest == 0f)
        assertTrue(f.safeEnd() == null)
    }
}
