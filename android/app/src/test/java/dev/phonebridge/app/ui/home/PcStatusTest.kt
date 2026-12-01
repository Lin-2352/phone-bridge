package dev.phonebridge.app.ui.home

import dev.phonebridge.app.LinkState
import org.junit.Assert.assertEquals
import org.junit.Test

class PcStatusTest {
    private val now = 1_800_000_000_000L
    private val min = 60_000L

    @Test
    fun connected_only_while_something_is_live() {
        assertEquals("Connected", pcStatus(link = LinkState.Connected, lastSeenMs = now - 90 * min, nowMs = now, paired = true))
        assertEquals("Last seen 5 min ago", pcStatus(link = LinkState.Ready, lastSeenMs = now - 5 * min, nowMs = now, paired = true))
    }

    @Test
    fun never_seen_says_so() {
        assertEquals("Not seen yet", pcStatus(link = LinkState.Ready, lastSeenMs = 0L, nowMs = now, paired = false))
    }

    @Test
    fun paired_without_a_stamp_says_paired() {
        // Upgraded from a version that kept no "last seen": the PC has reached this phone before.
        assertEquals("Paired", pcStatus(link = LinkState.Ready, lastSeenMs = 0L, nowMs = now, paired = true))
        assertEquals("Connected", pcStatus(link = LinkState.Connected, lastSeenMs = 0L, nowMs = now, paired = true))
    }

    @Test
    fun away_and_unreachable_keep_the_last_seen_time() {
        assertEquals("Connecting\u2026", pcStatus(link = LinkState.Connecting, lastSeenMs = now - 5 * min, nowMs = now, paired = true))
        assertEquals("Away \u00b7 last seen 5 min ago", pcStatus(LinkState.Away, now - 5 * min, now, true))
        assertEquals("Can't reach it \u00b7 last seen 5 min ago", pcStatus(LinkState.CantReach, now - 5 * min, now, true))
        assertEquals("Can't reach it", pcStatus(LinkState.CantReach, 0L, now, true))
    }

    @Test
    fun ago_matches_the_pc_wording() {
        assertEquals("Last seen just now", pcStatus(LinkState.Ready, now - 59_000, now, true))
        assertEquals("Last seen 1 min ago", pcStatus(LinkState.Ready, now - 60_000, now, true))
        assertEquals("Last seen 2 h ago", pcStatus(LinkState.Ready, now - 125 * min, now, true))
        assertEquals("Last seen yesterday", pcStatus(LinkState.Ready, now - 30 * 60 * min, now, true))
        assertEquals("Last seen 3 days ago", pcStatus(LinkState.Ready, now - 3 * 24 * 60 * min, now, true))
        // A clock that moved backwards is not "in the future".
        assertEquals("Last seen just now", pcStatus(LinkState.Ready, now + 5 * min, now, true))
    }
}
