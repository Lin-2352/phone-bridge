package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import dev.phonebridge.app.ui.components.TINT_BUTTONS
import dev.phonebridge.app.ui.components.lensTint
import dev.phonebridge.app.ui.home.BUTTON_FILL
import org.junit.Assert.assertTrue
import org.junit.Test

/** Whatever lies under a bar, the bar's quiet words stay readable on its tint. */
class LensTintTest {
    private fun ratio(a: Color, b: Color): Float {
        val (hi, lo) = listOf(a.luminance(), b.luminance()).sortedDescending()
        return (hi + 0.05f) / (lo + 0.05f)
    }

    @Test
    fun a_tabs_word_holds_on_the_bar_over_anything() {
        // The word sits on the bar itself, beside the tonal pill: a bright message may scroll behind it.
        for (dark in listOf(false, true)) {
            val s = if (dark) relayDarkScheme() else relayLightScheme()
            for (under in listOf(Color.Black, Color.White, s.primary)) {
                val word = ratio(tabInk(s).word, lensTint(dark).compositeOver(under))
                assertTrue("dark=$dark under=$under: $word", word >= 4.5f)
            }
        }
    }

    @Test
    fun the_quiet_words_hold_over_black_and_white() {
        for (dark in listOf(false, true)) {
            val s = if (dark) relayDarkScheme() else relayLightScheme()
            for (under in listOf(Color.Black, Color.White)) {
                val bare = ratio(s.onSurface, lensTint(dark).compositeOver(under))
                assertTrue("tab bar dark=$dark under=$under: $bare", bare >= 4.5f)
                val button = s.surface.copy(alpha = BUTTON_FILL).compositeOver(lensTint(dark, TINT_BUTTONS).compositeOver(under))
                val dock = ratio(s.onSurfaceVariant, button)
                assertTrue("dock dark=$dark under=$under: $dock", dock >= 4.5f)
            }
        }
    }
}
