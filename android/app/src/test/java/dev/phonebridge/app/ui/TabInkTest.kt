package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Test

/** One selected style (THEME-FINAL rule 6): the open tab is a tonal pill with its icon in the accent; words keep the text colour. */
class TabInkTest {
    @Test
    fun the_selected_tab_is_tonal_with_its_icon_in_the_accent() {
        for (s in listOf(relayLightScheme(), relayDarkScheme())) {
            val ink = tabInk(s)
            assertEquals(s.primary.copy(alpha = 0.12f), ink.indicator)
            assertEquals(s.primary, ink.icon)
            assertEquals(s.onSurface, ink.word)
        }
    }
}
