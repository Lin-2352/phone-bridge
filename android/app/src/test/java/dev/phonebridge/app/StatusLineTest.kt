package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
        assertEquals("No PC paired", st(pc = null).title)
        assertEquals("Pair a PC in $APP_NAME", st(pc = null).detail)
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

    /** Part 9: with a VPN swallowing Relay's traffic the phone said "The PC is off or on another network". */
    @Test fun a_vpn_that_blocks_relay_is_the_reason_given() {
        val s = relayStatus(true, true, "DESK", LinkState.CantReach, net = LanFact.VpnBlocked, discoveryOff = true)
        assertEquals("Not connected to DESK", s.title)
        assertEquals("A VPN on this phone is blocking Relay", s.detail)
        assertEquals("This phone isn't on Wi-Fi", relayStatus(true, true, "DESK", LinkState.CantReach, net = LanFact.NoLan).detail)
        assertNull(relayStatus(true, true, "DESK", LinkState.Connected, net = LanFact.VpnBlocked).detail)
    }

    /** Part 9: the notification was posted again only for a new title, so a new reason never reached it. */
    @Test fun a_new_reason_under_the_same_title_is_a_new_status() {
        val a = relayStatus(true, true, "DESK", LinkState.CantReach)
        val b = relayStatus(true, true, "DESK", LinkState.CantReach, net = LanFact.VpnBlocked)
        assertEquals(a.title, b.title)
        assertTrue(statusPostNeeded(a.key, b.key, dismissed = false, forced = false))
        assertFalse(statusPostNeeded(b.key, b.key, dismissed = false, forced = false))
    }

    /** M3.7 (B5): the service has stopped on purpose, so "Relay is off" would send the user the wrong way. */
    @Test fun a_lost_identity_is_said_before_anything_else() {
        val s = relayStatus(false, false, "DESK", null, identityLost = true)
        assertEquals("Relay can't open its keys", s.title)
    }
}
