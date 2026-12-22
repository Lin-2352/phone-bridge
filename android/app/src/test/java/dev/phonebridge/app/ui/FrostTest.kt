package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.calmed
import dev.phonebridge.app.ui.components.contentFill
import dev.phonebridge.app.ui.components.tierShadowAlpha
import dev.phonebridge.app.ui.components.lightColors
import dev.phonebridge.app.ui.components.lightWash
import dev.phonebridge.app.ui.components.moodFor
import dev.phonebridge.app.ui.components.paneAlpha
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Relay look's light and frost on the phone (REDESIGN-COMBINED), the same colours as the PC's. */
class FrostTest {
    private fun ratio(a: Color, b: Color): Float {
        val (x, y) = a.luminance() to b.luminance()
        return (maxOf(x, y) + 0.05f) / (minOf(x, y) + 0.05f)
    }

    @Test
    fun text_stays_readable_on_the_light_and_on_the_frost() {
        for (dark in listOf(false, true)) {
            val t = if (dark) Tokens.RelayDark else Tokens.RelayLight
            for (mood in Mood.entries) {
                val l = lightColors(mood, dark)
                for (c in listOf(l.base, l.c1, l.c2, l.c3)) {
                    val bare = lightWash(dark).compositeOver(c)
                    val pane = t.surfaceVariant.copy(alpha = paneAlpha(dark)).compositeOver(bare)
                    for (bg in listOf(bare, pane)) {
                        assertTrue("text $mood dark=$dark", ratio(t.text, bg) >= 4.5f)
                        assertTrue("muted $mood dark=$dark", ratio(t.textMuted, bg) >= 4.5f)
                        assertTrue("accent $mood dark=$dark", ratio(t.primary, bg) >= 4.5f)
                    }
                }
            }
        }
    }

    @Test
    fun the_light_follows_what_is_true() {
        assertEquals(Mood.Paused, moodFor(running = false, link = LinkState.Connected, passing = true))
        assertEquals(Mood.On, moodFor(true, LinkState.Connected, false))
        // Home says "Not connected" then, so nothing may look connected.
        assertEquals(Mood.Off, moodFor(true, LinkState.Ready, false))
        assertEquals(Mood.Sending, moodFor(true, LinkState.Ready, true))
        assertEquals(Mood.Sending, moodFor(true, LinkState.Connected, true))
        assertEquals(Mood.Connecting, moodFor(true, LinkState.Connecting, false))
        assertEquals(Mood.Off, moodFor(true, LinkState.Away, true))
        assertEquals(Mood.Off, moodFor(true, null, false))
    }

    /** One design, two codebases: the phone's colours are the PC's, number for number. */
    @Test
    fun the_colours_match_the_pc() {
        val rust = File("../../crates/pb-tray/src/frost.rs").readText()
        for (mood in Mood.entries) {
            for (dark in listOf(false, true)) {
                val row = Regex("""\(Mood::${mood.name}, $dark\) => \((.*?)\),""").find(rust)
                val pc = row!!.groupValues[1].split(",").map { it.trim().removePrefix("0x").toInt(16) }
                val l = lightColors(mood, dark)
                assertEquals("$mood dark=$dark", pc, listOf(l.base, l.c1, l.c2, l.c3).map { it.toArgb() and 0xFFFFFF })
            }
        }
    }

    @Test
    fun content_casts_no_shadow_and_only_floating_things_cast_the_token() {
        for (dark in listOf(false, true)) {
            assertEquals(null, tierShadowAlpha(Tier.Content, dark))
            val a = tierShadowAlpha(Tier.Floating, dark)!!
            assertTrue(a > 0f && a <= 0.35f)
        }
    }

    @Test
    fun text_on_a_content_row_holds_4_5_to_1_over_the_worst_light() {
        for (dark in listOf(false, true)) {
            val t = if (dark) Tokens.RelayDark else Tokens.RelayLight
            for (mood in Mood.entries) {
                val l = calmed(lightColors(mood, dark))
                for (c in listOf(l.base, l.c1, l.c2, l.c3)) {
                    val row = contentFill(dark).compositeOver(lightWash(dark).compositeOver(c))
                    assertTrue("text $mood dark=$dark", ratio(t.text, row) >= 4.5f)
                    assertTrue("muted $mood dark=$dark", ratio(t.textMuted, row) >= 4.5f)
                }
            }
        }
    }

    @Test
    fun the_calm_light_keeps_hue_but_not_full_saturation() {
        fun sat(c: Color) = maxOf(c.red, c.green, c.blue) - minOf(c.red, c.green, c.blue)
        for (dark in listOf(false, true)) for (mood in Mood.entries) {
            val l = lightColors(mood, dark)
            val k = calmed(l)
            assertTrue("$mood dark=$dark", sat(k.c1) < sat(l.c1) || sat(l.c1) == 0f)
            assertTrue("$mood dark=$dark lost its colour", sat(k.c1) >= sat(l.base) - 0.001f)
        }
    }
}
