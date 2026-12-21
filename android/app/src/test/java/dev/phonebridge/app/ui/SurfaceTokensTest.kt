package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import dev.phonebridge.app.ui.components.FloatingShadowBlur
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.contentHairline
import dev.phonebridge.app.ui.components.edgeHighlight
import dev.phonebridge.app.ui.components.shadowColor
import dev.phonebridge.app.ui.components.tierShadowAlpha
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The phone draws its surfaces with the generated `Tokens.Surface`, the values the PC draws with (THEME-FINAL rule 1). */
class SurfaceTokensTest {
    private val sides = listOf(false to 0, true to 1)

    @Test
    fun the_floating_shadow_is_the_token() {
        assertEquals(Tokens.Surface.ShadowBlur, FloatingShadowBlur)
        for ((dark, i) in sides) {
            assertEquals(Tokens.Surface.ShadowAlpha[i], tierShadowAlpha(Tier.Floating, dark))
            assertEquals(Color(Tokens.Surface.ShadowRgb[i]), shadowColor(dark))
        }
    }

    @Test
    fun the_hairline_is_the_token() {
        for ((dark, i) in sides) {
            assertEquals(Color(Tokens.Surface.HairlineRgb[i]).copy(alpha = Tokens.Surface.HairlineAlpha[i]), contentHairline(dark))
        }
    }

    @Test
    fun the_edge_highlight_is_the_token_and_faint_on_the_dark_bars() {
        for ((dark, i) in sides) assertEquals(Tokens.Surface.HighlightAlpha[i], edgeHighlight(dark))
        assertTrue("a bright rim on the dark bars: ${edgeHighlight(true)}", edgeHighlight(true) <= 0.16f)
    }
}
