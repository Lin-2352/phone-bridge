package dev.phonebridge.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** When the standing 1x1 touch window may be up: it makes Android show "Relay is displaying over other apps". */
class TouchWatchTest {
    private fun wanted(
        running: Boolean = true,
        screenOn: Boolean = true,
        clipboardSync: Boolean = true,
        touchPush: Boolean = true,
        overlayAllowed: Boolean = true,
    ) = touchWatchWanted(running, screenOn, clipboardSync, touchPush, overlayAllowed)

    @Test
    fun the_window_is_up_only_when_every_condition_holds() {
        assertTrue(wanted())
    }

    /** Before this rule the window stayed up with sharing off, so Android's notice showed for nothing. */
    @Test
    fun no_window_while_clipboard_sharing_is_off() {
        assertFalse(wanted(clipboardSync = false))
    }

    @Test
    fun no_window_when_the_person_turned_send_right_away_off() {
        assertFalse(wanted(touchPush = false))
    }

    @Test
    fun no_window_with_the_screen_off() {
        assertFalse(wanted(screenOn = false))
    }

    @Test
    fun no_window_without_display_over_other_apps() {
        assertFalse(wanted(overlayAllowed = false))
    }

    /** A switch flipped in Settings while Relay is off must not raise the window: nothing would ever take it down. */
    @Test
    fun no_window_while_relay_is_off() {
        assertFalse(wanted(running = false))
    }

    /** The row must stay usable while one PC shares the clipboard and another does not, and always be turnable off. */
    @Test
    fun the_row_is_usable_when_any_pc_shares_or_when_it_is_on() {
        assertTrue(touchPushRowEnabled(sharingOnAnyPc = true, touchPush = false))
        assertTrue(touchPushRowEnabled(sharingOnAnyPc = false, touchPush = true))
        assertFalse(touchPushRowEnabled(sharingOnAnyPc = false, touchPush = false))
    }
}
