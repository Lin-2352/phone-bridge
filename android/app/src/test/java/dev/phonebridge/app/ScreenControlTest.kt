package dev.phonebridge.app

import dev.phonebridge.app.devices.Allow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenControlTest {
    @Test fun a_pc_set_to_never_is_view_only_even_with_relay_control_on() {
        assertEquals(SCREEN_CONTROL_NOT_ALLOWED, screenControlState(Allow.Never, serviceOn = true, inputPaused = false))
        assertEquals(SCREEN_CONTROL_NOT_ALLOWED, screenControlState(Allow.Never, serviceOn = false, inputPaused = true))
    }

    @Test fun relay_control_off_says_so_before_a_pause() {
        assertEquals(SCREEN_CONTROL_SERVICE_OFF, screenControlState(Allow.Ask, serviceOn = false, inputPaused = true))
        assertEquals(SCREEN_CONTROL_SERVICE_OFF, screenControlState(Allow.Always, serviceOn = false, inputPaused = false))
    }

    @Test fun a_locked_phone_or_a_prompt_pauses_and_otherwise_it_is_available() {
        assertEquals(SCREEN_CONTROL_PAUSED, screenControlState(Allow.Ask, serviceOn = true, inputPaused = true))
        assertEquals(SCREEN_CONTROL_AVAILABLE, screenControlState(Allow.Ask, serviceOn = true, inputPaused = false))
    }

    /** The notice and the consent text promise touch only when it works: never for a PC set to Never. */
    @Test fun touch_is_promised_only_when_it_works() {
        assertTrue(screenTouchUsable(Allow.Ask, serviceOn = true))
        assertTrue(screenTouchUsable(Allow.Always, serviceOn = true))
        assertFalse(screenTouchUsable(Allow.Never, serviceOn = true))
        assertFalse(screenTouchUsable(Allow.Ask, serviceOn = false))
    }

    @Test fun input_is_dropped_for_not_allowed_and_service_off_only() {
        assertTrue(screenInputDropped(SCREEN_CONTROL_NOT_ALLOWED))
        assertTrue(screenInputDropped(SCREEN_CONTROL_SERVICE_OFF))
        assertFalse(screenInputDropped(SCREEN_CONTROL_PAUSED))
        assertFalse(screenInputDropped(SCREEN_CONTROL_AVAILABLE))
    }
}
