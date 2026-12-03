package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ControlAutoOffTest {
    @Test
    fun switches_off_once_a_session_has_run_and_nothing_is_active() {
        assertTrue(shouldSwitchOff(keepOn = false, sessionSeen = true, controlledBy = null, sharingWith = null))
    }

    @Test
    fun stays_on_after_the_user_just_turned_it_on() {
        // No session yet: switching off now would undo the user's own tap.
        assertFalse(shouldSwitchOff(keepOn = false, sessionSeen = false, controlledBy = null, sharingWith = null))
    }

    // Part 10 (seen on the device 2026-12-03): switched on and never used, or put back by Android after a session (the
    // fresh service has seen no session), it stayed on for good and payment apps refused to run.
    @Test
    fun left_on_with_no_session_it_switches_off_after_two_minutes() {
        assertTrue(shouldSwitchOffIdle(keepOn = false, sessionSeen = false, controlledBy = null, sharingWith = null))
        assertEquals(120_000L, CONTROL_IDLE_OFF_MS)
    }

    @Test
    fun the_idle_rule_leaves_a_used_or_busy_service_alone() {
        // A session ran: its end switches the service off (shouldSwitchOff), not the idle timer.
        assertFalse(shouldSwitchOffIdle(keepOn = false, sessionSeen = true, controlledBy = null, sharingWith = null))
        assertFalse(shouldSwitchOffIdle(keepOn = false, sessionSeen = false, controlledBy = "DeskTray", sharingWith = null))
        assertFalse(shouldSwitchOffIdle(keepOn = false, sessionSeen = false, controlledBy = null, sharingWith = "DeskTray"))
        assertFalse(shouldSwitchOffIdle(keepOn = false, sessionSeen = false, controlledBy = null, sharingWith = null, holdingVolumeKeys = true))
    }

    @Test
    fun keep_on_also_stops_the_idle_switch_off() {
        assertFalse(shouldSwitchOffIdle(keepOn = true, sessionSeen = false, controlledBy = null, sharingWith = null))
    }

    @Test
    fun stays_on_while_the_pc_still_controls_the_phone() {
        assertFalse(shouldSwitchOff(keepOn = false, sessionSeen = true, controlledBy = "DeskTray", sharingWith = null))
    }

    @Test
    fun stays_on_while_the_screen_is_still_shared() {
        // The phone-screen window taps through the same service.
        assertFalse(shouldSwitchOff(keepOn = false, sessionSeen = true, controlledBy = null, sharingWith = "DeskTray"))
    }

    @Test
    fun keep_on_never_switches_off() {
        // The user chose to keep Control on between sessions (input still pauses while locked).
        assertFalse(shouldSwitchOff(keepOn = true, sessionSeen = true, controlledBy = null, sharingWith = null))
    }

    @Test
    fun stays_on_while_a_share_holds_the_volume_keys() {
        assertFalse(shouldSwitchOff(keepOn = false, sessionSeen = true, controlledBy = null, sharingWith = null, holdingVolumeKeys = true))
    }

    @Test
    fun a_share_that_held_the_keys_counts_as_a_session_once_it_ends() {
        assertTrue(shouldSwitchOff(keepOn = false, sessionSeen = true, controlledBy = null, sharingWith = null, holdingVolumeKeys = false))
    }
}
