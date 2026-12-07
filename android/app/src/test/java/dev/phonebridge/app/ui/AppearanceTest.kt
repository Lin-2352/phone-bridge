package dev.phonebridge.app.ui

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppearanceTest {
    private val marker: ColorScheme = relayLightScheme().copy(primary = Color.Red)

    /** ColorScheme has no value equality, so compare the roles that decide how a screen is drawn. */
    private fun sameRoles(a: ColorScheme, b: ColorScheme) =
        a.primary == b.primary && a.surface == b.surface && a.onSurface == b.onSurface && a.background == b.background

    @Test
    fun material_index_matches_look_and_mode() {
        assertEquals(Tokens.Materials[0], materialFor(Look.Native, dark = false))
        assertEquals(Tokens.Materials[1], materialFor(Look.Native, dark = true))
        assertEquals(Tokens.Materials[2], materialFor(Look.Relay, dark = false))
        assertEquals(Tokens.Materials[3], materialFor(Look.Relay, dark = true))
    }

    @Test
    fun native_without_dynamic_colour_uses_the_native_scheme() {
        val noDynamic: (Boolean) -> ColorScheme? = { null }
        for (sdk in listOf(30, 31)) {
            assertTrue(sameRoles(nativeLightScheme(), colorSchemeFor(Look.Native, false, sdk, noDynamic)))
            assertTrue(sameRoles(nativeDarkScheme(), colorSchemeFor(Look.Native, true, sdk, noDynamic)))
        }
    }

    @Test
    fun native_on_31_uses_dynamic_when_available() {
        val dynamic: (Boolean) -> ColorScheme? = { marker }
        assertEquals(marker, colorSchemeFor(Look.Native, false, 31, dynamic))
        assertEquals(marker, colorSchemeFor(Look.Native, true, 36, dynamic))
    }

    @Test
    fun relay_ignores_dynamic_colour() {
        val dynamic: (Boolean) -> ColorScheme? = { marker }
        assertTrue(sameRoles(relayLightScheme(), colorSchemeFor(Look.Relay, false, 36, dynamic)))
        assertFalse(sameRoles(marker, colorSchemeFor(Look.Relay, false, 36, dynamic)))
    }

    @Test
    fun tint_tables_follow_the_look() {
        assertEquals(Tokens.Light, tokensFor(Look.Native, dark = false))
        assertEquals(Tokens.Dark, tokensFor(Look.Native, dark = true))
        assertEquals(Tokens.RelayLight, tokensFor(Look.Relay, dark = false))
        assertEquals(Tokens.RelayDark, tokensFor(Look.Relay, dark = true))
    }

    /** The widget follows the look. Native keeps the static tables: its colours are not the wallpaper's there. */
    @Test
    fun widget_follows_the_look() {
        for (dark in listOf(false, true)) {
            assertTrue(sameRoles(if (dark) nativeDarkScheme() else nativeLightScheme(), widgetScheme(Look.Native, dark)))
            assertTrue(sameRoles(if (dark) relayDarkScheme() else relayLightScheme(), widgetScheme(Look.Relay, dark)))
        }
    }

    @Test
    fun defaults_are_native_system_full_effects() {
        val d = Appearance.DEFAULT
        assertEquals(Look.Native, d.look)
        assertEquals(0, d.mode)
        assertEquals(false, d.reduceTransparency)
        assertEquals(false, d.liteForced)
    }
}
