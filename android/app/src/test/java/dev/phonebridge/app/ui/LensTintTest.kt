package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import dev.phonebridge.app.ui.components.fieldGlass
import dev.phonebridge.app.ui.components.lensTint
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
    fun the_words_of_the_message_box_hold_over_anything() {
        for (dark in listOf(false, true)) {
            val s = if (dark) relayDarkScheme() else relayLightScheme()
            for (under in listOf(Color.Black, Color.White, s.primary)) {
                val field = fieldGlass(dark).compositeOver(lensTint(dark).compositeOver(under))
                val word = ratio(s.onSurfaceVariant, field)
                assertTrue("dark=$dark under=$under: $word", word >= 4.5f)
            }
        }
    }
}
