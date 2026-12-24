package dev.phonebridge.app.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.discs
import dev.phonebridge.app.ui.components.edgeLight
import dev.phonebridge.app.ui.components.frosted
import dev.phonebridge.app.ui.components.glassTint
import dev.phonebridge.app.ui.components.gloss
import dev.phonebridge.app.ui.components.lightColors
import dev.phonebridge.app.ui.components.moodFor
import dev.phonebridge.app.ui.components.rimLight
import dev.phonebridge.app.ui.components.shadeOf
import dev.phonebridge.app.ui.components.sheetShadow
import dev.phonebridge.app.ui.components.tinted
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Relay look's wallpaper and glass on the phone (THEME-FINAL, "Glass"), the same colours as the PC's. */
class FrostTest {
    private val rust = File("../../crates/pb-tray/src/frost.rs").readText()

    private fun ratio(a: Color, b: Color): Float {
        val (x, y) = a.luminance() to b.luminance()
        return (maxOf(x, y) + 0.05f) / (minOf(x, y) + 0.05f)
    }

    private fun each(check: (Mood, Boolean, TokenColors) -> Unit) {
        for (dark in listOf(false, true)) for (mood in Mood.entries) check(mood, dark, if (dark) Tokens.RelayDark else Tokens.RelayLight)
    }

    /** Every spot of the frosted wallpaper a pane may lie on, as the pane shows it. */
    @Test
    fun every_word_on_a_pane_stays_readable_wherever_it_lies() = each { mood, dark, t ->
        val seen = tinted(frosted(mood, dark, 40, 88, 5f), dark).toSet().map { Color(it) }
        for ((name, ink) in listOf("text" to t.text, "muted" to t.textMuted, "accent" to t.primary, "danger" to t.dangerText, "warning" to t.warningText)) {
            val worst = seen.minOf { ratio(ink, it) }
            assertTrue("$name $mood dark=$dark: $worst", worst >= 4.5f)
        }
    }

    /** A heading may lie straight on the wallpaper, in the full text colour. */
    @Test
    fun a_heading_on_the_bare_wallpaper_stays_readable() = each { mood, dark, t ->
        for (c in discs(mood, dark).map { it.color } + lightColors(mood, dark).base) {
            assertTrue("$mood dark=$dark: ${ratio(t.text, c)}", ratio(t.text, c) >= 4.5f)
        }
    }

    /** What the owner asked for is a pattern, not a wash: each sheet stands off the one it lies on. */
    @Test
    fun the_wallpaper_is_a_pattern_not_a_wash() = each { mood, dark, _ ->
        val all = discs(mood, dark)
        assertEquals(11, all.size)
        fun apart(a: Color, b: Color) = maxOf(kotlin.math.abs(a.red - b.red), kotlin.math.abs(a.green - b.green), kotlin.math.abs(a.blue - b.blue))
        val bySheet = all.groupBy { it.x < 0.4f }.values.flatMap { it.filter { d -> d.r > 0.1f || d.x < 0.4f }.zipWithNext() }
        assertTrue(bySheet.all { (a, b) -> apart(a.color, b.color) >= 0.015f && a.r > b.r })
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
        for (mood in Mood.entries) {
            for (dark in listOf(false, true)) {
                val row = Regex("""\(Mood::${mood.name}, $dark\) => \((.*?)\),""").find(rust)
                val pc = row!!.groupValues[1].split(",").map { it.trim().removePrefix("0x").toInt(16) }
                val l = lightColors(mood, dark)
                assertEquals("$mood dark=$dark", pc, listOf(l.base, l.pc, l.phone, l.ball).map { it.toArgb() and 0xFFFFFF })
            }
        }
    }

    /** And so is the glass: tint, edge, gloss, the sheets' rim and shadow. */
    @Test
    fun the_glass_matches_the_pc() {
        fun pc(name: String): List<String> {
            val body = Regex("""pub const fn $name\(dark: bool\) -> [^{]*\{\s*if dark \{\s*(.*?)\s*\} else \{\s*(.*?)\s*\}""", RegexOption.DOT_MATCHES_ALL).find(rust)
            return body!!.groupValues.drop(1)
        }
        fun numbers(s: String) = s.trim('(', ')').split(",").map { it.trim() }.map { if (it.startsWith("0x")) it.drop(2).toInt(16).toFloat() else it.toFloat() }
        fun Color.rgb() = (toArgb() and 0xFFFFFF).toFloat()
        for ((i, dark) in listOf(true, false).withIndex()) {
            fun same(name: String, vararg here: Float) = assertEquals("$name dark=$dark", numbers(pc(name)[i]), here.toList())
            val (tint, much) = glassTint(dark)
            same("glass_tint", tint.rgb(), much)
            val (shadow, a) = sheetShadow(dark)
            same("sheet_shadow", shadow.rgb(), a)
            val (lit, between) = edgeLight(dark)
            same("edge_light", lit, between)
            same("gloss", gloss(dark))
            same("rim_light", rimLight(dark))
        }
    }

    /** Cards stand close together on a phone: whole shadows would run into one grey. */
    @Test
    fun a_card_casts_half_the_shadow_of_a_floating_bar() {
        for (dark in listOf(false, true)) {
            val bar = shadeOf(Tier.Floating, dark)
            val card = shadeOf(Tier.Content, dark)
            assertEquals(Tokens.Surface.ShadowAlpha[if (dark) 1 else 0], bar.alpha)
            assertEquals(Tokens.Surface.ShadowBlur, bar.blur)
            assertEquals(Color(Tokens.Surface.ShadowRgb[if (dark) 1 else 0]), bar.color)
            assertEquals(bar.copy(alpha = bar.alpha / 2, blur = bar.blur / 2, dy = bar.dy / 2), card)
        }
    }

    /** The frost is the picture blurred: a spot far inside one sheet keeps its colour, and no edge is left. */
    @Test
    fun frost_is_the_wallpaper_without_its_edges() {
        val (w, h) = 40 to 88
        val soft = frosted(Mood.On, false, w, h, 5f)
        val steps = (0 until h).flatMap { y -> (1 until w).map { x -> Color(soft[y * w + x]) to Color(soft[y * w + x - 1]) } }
        assertTrue(steps.maxOf { (a, b) -> kotlin.math.abs(a.red - b.red) } < 0.12f)
        // The ground shows somewhere, and so do both ripples.
        assertTrue(soft.any { Color(it).blue - Color(it).red > 0.3f })
        assertTrue(soft.any { Color(it).green - Color(it).red > 0.3f })
    }
}
