package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Part 6: one wording for the link, from the state Rust knows (pb-transport presence), on every surface. */
class LinkTextTest {
    @Test fun the_status_line_says_what_the_link_really_is() {
        assertEquals("Connected to DESK", linkTitle(LinkState.Connected, "DESK"))
        assertEquals("Connecting to DESK…", linkTitle(LinkState.Connecting, "DESK"))
        // Ruling P2 (owner 2026-12-01): connected or not; the reason goes on the second line.
        assertEquals("Not connected to DESK", linkTitle(LinkState.Away, "DESK"))
        assertEquals("Not connected to DESK", linkTitle(LinkState.CantReach, "DESK"))
        assertEquals("Not connected to DESK", linkTitle(LinkState.Ready, "DESK"))
        assertEquals("Not connected to DESK", linkTitle(LinkState.Unknown, "DESK"))
        assertEquals("Not connected to DESK", linkTitle(null, "DESK"))
        assertEquals("Relay on the PC is paused or closed", linkReason(LinkState.Away))
        assertEquals("The PC is off or on another network", linkReason(LinkState.CantReach))
        assertEquals(null, linkReason(LinkState.Connected))
        assertEquals(null, linkReason(LinkState.Ready))
    }

    /** Audit d5: Home's "last seen" is that PC's own, not the last contact with any PC. */
    @Test fun last_seen_is_the_pcs_own() {
        assertEquals(900L, lastSeenFor(PcLink(LinkState.Away, 900L), savedMs = 500L, anyPcMs = 2_000L))
        assertEquals(500L, lastSeenFor(PcLink(LinkState.Ready, 0L), savedMs = 500L, anyPcMs = 2_000L))
        // Nothing known for that PC yet (an install from before Part 6): the old shared stamp.
        assertEquals(2_000L, lastSeenFor(null, savedMs = 0L, anyPcMs = 2_000L))
    }

    /** Two PCs: each is described by its own state, never by the other's. */
    @Test fun each_pc_reads_its_own_state() {
        val links = mapOf("a" to PcLink(LinkState.Connected), "b" to PcLink(LinkState.CantReach))
        assertEquals(LinkState.Connected, links.stateOf("a"))
        assertEquals(LinkState.CantReach, links.stateOf("b"))
        assertEquals(null, links.stateOf("c"))
        assertEquals(null, links.stateOf(null))
    }
}
