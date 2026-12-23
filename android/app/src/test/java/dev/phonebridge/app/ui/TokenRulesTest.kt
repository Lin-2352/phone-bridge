package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** M4.3: the rule the motion tokens come with, written next to its caller. */
class TokenRulesTest {
    @Test fun reduced_motion_cuts_springs() {
        val s = Tokens.Springs.Standard
        assertNull(springOrCut(s, Modes(reducedMotion = true)))
        assertEquals(s, springOrCut(s, Modes()))
    }

    @Test fun effects_springs_never_overshoot() {
        assertEquals(true, Tokens.Springs.Effects.dampingRatio >= 1f)
    }
}
