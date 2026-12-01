package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StatusLineTest {
    private fun st(
        running: Boolean = true, ready: Boolean = true, pc: String? = "DESK", link: LinkState? = LinkState.Ready,
        controller: String? = null,
    ) = relayStatus(running, ready, pc, link, controller)

    @Test fun a_taken_discovery_port_is_said_when_the_pc_cannot_be_reached() {
        val s = relayStatus(true, true, "DESK", LinkState.CantReach, null, discoveryOff = true)
        assertEquals("Not connected to DESK", s.title)
        assertEquals("Can't look for it on a new network: another app uses port 47199", s.detail)
        // Connected: nothing to say.
        assertNull(relayStatus(true, true, "DESK", LinkState.Connected, null, discoveryOff = true).detail)
    }

    /** Part 5 B3: while the phone's capture waits for the PC's retry, every surface says so (it is muted and capturing). */
    @Test fun a_held_audio_share_says_it_is_waiting_for_the_pc() {
        val s = relayStatus(true, true, "DESK", LinkState.CantReach, null, audioHeld = "DESK")
        assertEquals("Waiting for DESK", s.title)
        assertEquals("Phone audio goes on when it is back", s.detail)
        // The link is back (a session is open): Connected wins, the hold is over.
        assertEquals("Connected to DESK", relayStatus(true, true, "DESK", LinkState.Connected, null, audioHeld = "DESK").title)
        // Off, still starting and key-loss answers are unchanged by a stale hold.
        assertEquals("$APP_NAME is off", relayStatus(false, false, "DESK", null, null, audioHeld = "DESK").title)
    }

    @Test fun off_starting_unpaired() {
        assertEquals("$APP_NAME is off", st(running = false).title)
        assertEquals("Starting\u2026", st(ready = false).title)
        assertEquals("Not paired yet", st(pc = null).title)
    }

    @Test fun every_link_state_is_said_as_it_is() {
        assertEquals("Connected to DESK", st(link = LinkState.Connected).title)
        assertEquals("Connecting to DESK\u2026", st(link = LinkState.Connecting).title)
        assertEquals("Not connected to DESK", st(link = LinkState.Away).title)
        assertEquals("Relay on the PC is paused or closed", st(link = LinkState.Away).detail)
        assertEquals("Not connected to DESK", st(link = LinkState.CantReach).title)
        assertEquals("Not connected to DESK", st(link = LinkState.Ready).title)
        assertNull(st(link = LinkState.Connected).detail)
    }

    @Test fun controlling_wins() {
        assertEquals("DESK is controlling this phone", st(controller = "DESK", link = LinkState.Connected).title)
    }

    @Test fun the_status_line_never_carries_a_last_seen_time() {
        // Last seen lives on the Home card only (owner, 2026-11-09).
        assertNull(st().detail)
        assertEquals("The PC is off or on another network", st(link = LinkState.CantReach).detail)
    }

    /** M3.7 (B5): the service has stopped on purpose, so "Relay is off" would send the user the wrong way. */
    @Test fun a_lost_identity_is_said_before_anything_else() {
        val s = relayStatus(false, false, "DESK", null, identityLost = true)
        assertEquals("Relay can't open its keys", s.title)
    }
}
