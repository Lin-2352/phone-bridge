package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BlurTest {
    @Test
    fun blur_needs_api_31_and_no_lite() {
        assertEquals("below Android 12 a tinted scrim", BlurMode.Scrim, blurMode(30, Modes()))
        assertEquals(BlurMode.Blur, blurMode(31, Modes()))
        assertEquals(BlurMode.Blur, blurMode(36, Modes()))
        assertEquals("lite gives the scrim", BlurMode.Scrim, blurMode(36, Modes(lite = true)))
        assertEquals("so does a phone that was too slow for it", BlurMode.Scrim, blurMode(36, Modes(blurSlow = true)))
    }

    @Test
    fun reduced_transparency_is_opaque_on_every_api() {
        for (sdk in listOf(29, 31, 36)) {
            assertEquals("api $sdk", BlurMode.Opaque, blurMode(sdk, Modes(reducedTransparency = true)))
            assertEquals("api $sdk", BlurMode.Opaque, blurMode(sdk, Modes(highContrast = true)))
        }
    }

    private val ms = 1_000_000L

    /** Frames one after the other at 120 Hz, from [from] ms on: true when the budget tripped on one of them. */
    private fun FrameBudget.run(from: Long, took: List<Long>, allowed: Long = 8): Boolean =
        took.withIndex().any { (i, t) -> onFrame((from + i * 25 / 3) * ms, t * ms, allowed * ms) }

    @Test
    fun steady_frames_do_not_trip() {
        assertFalse(FrameBudget().run(0, List(600) { 8L }))
    }

    @Test
    fun more_than_a_quarter_late_frames_trip() {
        assertFalse("30 of 120 is a quarter, not more", FrameBudget().run(0, List(121) { i -> if (i in 1..30) 9L else 7L }))
        assertTrue(FrameBudget().run(0, List(121) { i -> if (i in 1..31) 9L else 7L }))
    }

    /** What counts is the time the phone gave that frame: 14 ms is late at 120 Hz and early at 60. */
    @Test
    fun late_is_measured_against_the_frames_own_deadline() {
        assertTrue(FrameBudget().run(0, List(300) { 14L }, allowed = 8))
        assertFalse(FrameBudget().run(0, List(300) { 14L }, allowed = 16))
    }

    @Test
    fun one_spike_does_not_trip() {
        assertFalse(FrameBudget().run(0, listOf(200L) + List(200) { 7L }))
    }

    /** A still screen that redraws now and then says nothing about the blur, however long each of those frames takes. */
    @Test
    fun lone_frames_on_a_resting_screen_do_not_count() {
        val budget = FrameBudget()
        repeat(500) { i -> assertFalse(budget.onFrame(i * 5_000L * ms, 60 * ms, 8 * ms)) }
    }
}
