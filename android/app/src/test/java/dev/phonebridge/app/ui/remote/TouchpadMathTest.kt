package dev.phonebridge.app.ui.remote

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TouchpadMathTest {
    /** The same swipe over [ms], reported every [step] ms: what the pointer travels in all. */
    private fun swipe(dp: Float, ms: Int, step: Int): Int {
        val pad = PadGesture()
        pad.down()
        return (1..ms / step).sumOf { pad.move(1, dp * step / ms, 0f, step.toLong())?.x ?: 0 }
    }

    @Test fun the_pointer_goes_as_far_however_often_the_phone_reports_touches() {
        val at120 = swipe(120f, 160, 8)
        assertEquals(at120.toFloat(), swipe(120f, 160, 16).toFloat(), 2f)
        assertEquals(at120.toFloat(), swipe(120f, 160, 4).toFloat(), 2f)
        assertTrue("a slow swipe is finer", swipe(120f, 1600, 8) < at120)
    }

    @Test fun pointer_speed_scales_the_way() {
        fun way(speed: Float) = PadGesture(speed).run { down(); move(1, 40f, 0f, 16)!!.x }
        assertEquals(way(1f) * 2f, way(2f).toFloat(), 1f)
    }

    @Test fun the_finger_left_after_a_scroll_does_not_move_the_pointer() {
        val pad = PadGesture()
        pad.down()
        assertEquals(PadOut.Kind.Scroll, pad.move(2, 0f, 20f, 8)!!.kind)
        assertEquals(null, pad.move(1, 30f, 30f, 8))
        pad.down()
        assertEquals("the next touch does", PadOut.Kind.Move, pad.move(1, 30f, 30f, 8)!!.kind)
    }

    @Test fun a_scroll_keeps_the_way_it_began() {
        val down = PadGesture().apply { down(); move(2, 1f, 12f, 8) }.move(2, 5f, 5f, 8)!!
        assertEquals(0, down.x)
        assertEquals(20, down.y)
        // Fingers to the right bring what is on the left: Windows counts that as negative.
        val side = PadGesture().apply { down(); move(2, 12f, 1f, 8) }.move(2, 5f, 5f, 8)!!
        assertEquals(-20, side.x)
        assertEquals(0, side.y)
    }

    @Test fun a_flicked_scroll_runs_on_and_comes_to_rest() {
        val pad = PadGesture()
        pad.down()
        repeat(6) { pad.move(2, 0f, 12f, 8) }
        assertTrue(pad.coasts(sinceLastMoveMs = 8))
        val steps = generateSequence { pad.coast(8) }.take(2_000).toList()
        assertTrue("it ends: ${steps.size}", steps.size < 400)
        assertTrue(steps.first().y > steps[steps.size / 2].y)
        assertTrue(steps.all { it.y >= 0 && it.x == 0 })
    }

    @Test fun a_held_or_slow_scroll_stops_where_it_is() {
        val held = PadGesture().apply { down(); repeat(6) { move(2, 0f, 12f, 8) } }
        assertFalse(held.coasts(sinceLastMoveMs = 120))
        val slow = PadGesture().apply { down(); repeat(6) { move(2, 0f, 0.3f, 8) } }
        assertFalse(slow.coasts(sinceLastMoveMs = 8))
    }

    @Test fun typing_is_what_changed_since_the_last_time() {
        assertEquals(Typed(0, "a"), typedChange(" ", " a"))
        assertEquals("the keyboard still holds the word: only the new letter goes", Typed(0, "b"), typedChange(" a", " ab"))
        assertEquals(Typed(3, "the"), typedChange(" teh".replace("teh", "xeh"), " the"))
        assertEquals(Typed(1, ""), typedChange(" ", ""))
        assertEquals("one emoji is one Backspace", Typed(1, ""), typedChange(" \uD83D\uDE00", " "))
        assertEquals("half an emoji is never kept", Typed(1, "\uD83D\uDE01"), typedChange(" \uD83D\uDE00", " \uD83D\uDE01"))
        assertEquals(Typed(0, ""), typedChange(" ab", " ab"))
    }
}
