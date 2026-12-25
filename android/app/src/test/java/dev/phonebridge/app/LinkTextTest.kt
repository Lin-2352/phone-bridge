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

    /** C9.5: where the PC is already named (Home's card) the link is the same word without the name. */
    @Test fun the_word_is_the_title_without_the_name() {
        assertEquals("Connected", linkWord(LinkState.Connected))
        assertEquals("Connecting…", linkWord(LinkState.Connecting))
        for (s in LinkState.entries + listOf(null)) {
            val expected = if (s == LinkState.Connecting) "Connecting to DESK…" else "${linkWord(s)} to DESK"
            assertEquals("$s", expected, linkTitle(s, "DESK"))
        }
    }

    /** Home's line: the word, the last-seen time while not connected, and the reason under it. */
    @Test fun the_home_line_is_the_word_then_the_reason() {
        assertEquals("Connected", linkStatus(LinkState.Connected, seenAgo = "5 min ago"))
        assertEquals("Connecting…", linkStatus(LinkState.Connecting, LanFact.NoLan, "5 min ago"))
        assertEquals("Not connected", linkStatus(LinkState.Ready))
        assertEquals("Not connected · last seen 5 min ago", linkStatus(LinkState.Unknown, seenAgo = "5 min ago"))
        assertEquals("Not connected · last seen 5 min ago\nRelay on the PC is paused or closed", linkStatus(LinkState.Away, seenAgo = "5 min ago"))
        assertEquals("Not connected\nA VPN on this phone is blocking Relay", linkStatus(LinkState.CantReach, LanFact.VpnBlocked))
        assertEquals("Not connected\nThis phone isn't on Wi-Fi", linkStatus(null, LanFact.NoLan))
    }

    /** Task 1.4: a connected link names the network it runs over, where the PC is already named. */
    @Test fun a_connected_link_names_its_network() {
        assertEquals("Connected · Campus WiFi", linkStatus(LinkState.Connected, via = "Campus WiFi"))
        assertEquals("no name known", "Connected", linkStatus(LinkState.Connected, via = null))
        assertEquals("Connecting…", linkStatus(LinkState.Connecting, via = "Campus WiFi"))
        assertEquals("Not connected", linkStatus(LinkState.Ready, via = "Campus WiFi"))
        assertEquals("the word stays: \"Connected to X\" is built from it", "Connected", linkWord(LinkState.Connected))
        val status = relayStatus(true, true, "Desk PC", LinkState.Connected, via = "Campus WiFi")
        assertEquals("Connected to Desk PC", status.title)
        assertEquals("Campus WiFi", status.detail)
        assertEquals("a name keeps its capital", "Connected to Desk PC · Campus WiFi", status.line)
    }

    /** Audit d5: Home's "last seen" is that PC's own, not the last contact with any PC. */
    /** Ruling P17 (2026-12-01): what this phone knows itself comes first; nothing is said that it does not know. */
    @Test fun the_reason_is_what_this_phone_knows_first() {
        assertEquals("A VPN on this phone is blocking Relay", linkReason(LinkState.CantReach, LanFact.VpnBlocked))
        assertEquals("A VPN on this phone is blocking Relay", linkReason(LinkState.Away, LanFact.VpnBlocked))
        assertEquals("This phone isn't on Wi-Fi", linkReason(LinkState.CantReach, LanFact.NoLan))
        assertEquals("This phone isn't on Wi-Fi", linkReason(LinkState.Unknown, LanFact.NoLan))
        assertEquals("Relay on the PC is paused or closed", linkReason(LinkState.Away, LanFact.Ok))
        assertEquals("The PC is off or on another network", linkReason(LinkState.CantReach, LanFact.Ok))
        assertEquals(null, linkReason(LinkState.Connected, LanFact.VpnBlocked))
        assertEquals(null, linkReason(LinkState.Connecting, LanFact.NoLan))
    }

    @Test fun last_seen_is_the_pcs_own() {
        assertEquals(900L, lastSeenFor(PcLink(LinkState.Away, 900L), savedMs = 500L, anyPcMs = 2_000L))
        assertEquals(500L, lastSeenFor(PcLink(LinkState.Ready, 0L), savedMs = 500L, anyPcMs = 2_000L))
        // Nothing known for that PC yet (an install from before Part 6): the old shared stamp.
        assertEquals(2_000L, lastSeenFor(null, savedMs = 0L, anyPcMs = 2_000L))
    }

    /** P8 item 4: the link was up until it closed, so "last seen" is the moment it closed, not its last report. */
    @Test fun a_link_that_closes_was_seen_until_now() {
        assertEquals(5_000L, lastSeenAfter(LinkState.Connected, LinkState.CantReach, contactMs = 1_000L, nowMs = 5_000L, savedMs = 900L))
        assertEquals(5_000L, lastSeenAfter(LinkState.Connected, LinkState.Ready, contactMs = 0L, nowMs = 5_000L, savedMs = 0L))
        // The service stops (links cleared) while Connected.
        assertEquals(5_000L, lastSeenAfter(LinkState.Connected, null, contactMs = 0L, nowMs = 5_000L, savedMs = 900L))
        // No close: the newest reported contact, never going back.
        assertEquals(1_000L, lastSeenAfter(LinkState.Connected, LinkState.Connected, contactMs = 1_000L, nowMs = 5_000L, savedMs = 900L))
        assertEquals(1_000L, lastSeenAfter(LinkState.Away, LinkState.CantReach, contactMs = 1_000L, nowMs = 5_000L, savedMs = 900L))
        assertEquals(900L, lastSeenAfter(null, LinkState.Connecting, contactMs = 0L, nowMs = 5_000L, savedMs = 900L))
        assertEquals(900L, lastSeenAfter(LinkState.Ready, LinkState.Away, contactMs = 800L, nowMs = 5_000L, savedMs = 900L))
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
