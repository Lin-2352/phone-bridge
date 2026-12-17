package dev.phonebridge.app.ui

import dev.phonebridge.app.ui.components.FloatingShadowBlur
import dev.phonebridge.app.ui.components.shadowRings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The floating shadow is a smooth falloff: no bands, the whole token at the edge, nothing at the far end. */
class ShadowRingsTest {
    @Test
    fun a_shadow_falls_off_without_steps() {
        for (alpha in listOf(0.12f, 0.35f)) {
            var seen = 1f
            val profile = shadowRings(FloatingShadowBlur, alpha).map { (_, a) ->
                seen *= 1f - a
                1f - seen
            }
            profile.zipWithNext().forEach { (a, b) ->
                assertTrue("not monotonic", b >= a - 1e-5f)
                assertTrue("a visible step ${b - a}", b - a <= 2f / 255f)
            }
            assertEquals(alpha, profile.last(), 1f / 255f)
            assertTrue(profile.first() <= 2f / 255f)
        }
    }
}
