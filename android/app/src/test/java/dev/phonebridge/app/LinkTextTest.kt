package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** Part 6: one wording for the link, from the state Rust knows (pb-transport presence), on every surface. */
class LinkTextTest {
    @Test fun the_status_line_says_what_the_link_really_is() {
        assertEquals("Connected to DESK", linkTitle(LinkState.Connected, "DESK"))
        assertEquals("Connecting to DESK…", linkTitle(LinkState.Connecting, "DESK"))
        assertEquals("DESK is away", linkTitle(LinkState.Away, "DESK"))
        assertEquals("Can't reach DESK", linkTitle(LinkState.CantReach, "DESK"))
        // Nothing open and nothing failed: the honest answer is that they are paired.
        assertEquals("Paired with DESK", linkTitle(LinkState.Ready, "DESK"))
        assertEquals("Paired with DESK", linkTitle(LinkState.Unknown, "DESK"))
        assertEquals("Paired with DESK", linkTitle(null, "DESK"))
    }

    @Test fun the_tile_is_short_and_never_says_not_connected() {
        assertEquals("Connected to DESK", linkTile(LinkState.Connected, "DESK"))
        assertEquals("Connecting…", linkTile(LinkState.Connecting, "DESK"))
        assertEquals("DESK is away", linkTile(LinkState.Away, "DESK"))
        assertEquals("Can't reach DESK", linkTile(LinkState.CantReach, "DESK"))
        assertEquals("On", linkTile(LinkState.Ready, "DESK"))
        assertEquals("On", linkTile(null, "DESK"))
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
