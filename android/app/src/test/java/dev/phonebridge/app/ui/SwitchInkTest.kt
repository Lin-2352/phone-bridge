package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import dev.phonebridge.app.ui.components.switchInk
import org.junit.Assert.assertTrue
import org.junit.Test

/** A Relay switch is visible in every state: on or off, enabled or not. */
class SwitchInkTest {
    private fun ratio(a: Color, b: Color): Float {
        val (x, y) = a.luminance() to b.luminance()
        return (maxOf(x, y) + 0.05f) / (minOf(x, y) + 0.05f)
    }

    @Test
    fun every_relay_switch_state_can_be_seen() {
        for (dark in listOf(false, true)) {
            val s = if (dark) relayDarkScheme() else relayLightScheme()
            val card = s.surfaceVariant
            for (on in listOf(false, true)) for (enabled in listOf(false, true)) {
                val i = switchInk(s, on, enabled)
                val track = i.track.compositeOver(card)
                val bound = ratio(i.border.compositeOver(card), card)
                assertTrue("boundary $bound dark=$dark on=$on enabled=$enabled", bound >= 3f)
                val knob = ratio(i.thumb.compositeOver(track), track)
                assertTrue("knob $knob dark=$dark on=$on enabled=$enabled", knob >= 3f)
            }
        }
    }
}
