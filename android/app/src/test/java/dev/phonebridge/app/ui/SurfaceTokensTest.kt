package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import dev.phonebridge.app.ui.components.hairline
import org.junit.Assert.assertEquals
import org.junit.Test

/** A solid card's edge is the generated token; its shadow is in `FrostTest`. */
class SurfaceTokensTest {
    private val sides = listOf(false to 0, true to 1)

    @Test
    fun the_hairline_is_the_token() {
        for ((dark, i) in sides) {
            assertEquals(Color(Tokens.Surface.HairlineRgb[i]).copy(alpha = Tokens.Surface.HairlineAlpha[i]), hairline(dark))
        }
    }
}
