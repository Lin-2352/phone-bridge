package dev.phonebridge.app.ui.home

import dev.phonebridge.app.LanFact
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.linkStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class PcStatusTest {
    private val now = 1_800_000_000_000L
    private val min = 60_000L

    /**
     * C9.5 (BOTH-2): Home's PC card words the link only through LinkText.kt, as the notification, tile, widget and
     * PC do. "Away · last seen…", "Can't reach it" and "Paired" were Home's own words.
     */
    @Test
    fun home_words_the_link_only_through_link_text() {
        for (s in LinkState.entries + listOf(null)) {
            assertEquals("$s", linkStatus(s), pcStatus(s, lastSeenMs = 0L, nowMs = now))
            assertEquals("$s", linkStatus(s, seenAgo = "5 min ago"), pcStatus(s, lastSeenMs = now - 5 * min, nowMs = now))
            for (net in LanFact.entries) {
                assertEquals("$s $net", linkStatus(s, net, "5 min ago"), pcStatus(s, now - 5 * min, now, net))
            }
            for (old in listOf("Away", "Can't reach it", "Paired", "Not seen yet")) {
                assertFalse("$s: $old", old in pcStatus(s, now - 5 * min, now) || old in pcStatus(s, 0L, now))
            }
        }
    }

    @Test
    fun connected_says_nothing_more() {
        assertEquals("Connected", pcStatus(LinkState.Connected, lastSeenMs = now - 90 * min, nowMs = now))
        assertEquals("Connecting…", pcStatus(LinkState.Connecting, now - 5 * min, now))
    }

    @Test
    fun not_connected_keeps_the_last_seen_time_and_the_reason() {
        // Last seen lives on Home only (owner, 2026-11-09).
        assertEquals("Not connected · last seen 5 min ago", pcStatus(LinkState.Ready, now - 5 * min, now))
        assertEquals("Not connected · last seen 5 min ago\nRelay on the PC is paused or closed", pcStatus(LinkState.Away, now - 5 * min, now))
        assertEquals("Not connected\nThe PC is off or on another network", pcStatus(LinkState.CantReach, 0L, now))
        assertEquals("Not connected", pcStatus(LinkState.Ready, 0L, now))
    }

    @Test
    fun ago_matches_the_pc_wording() {
        assertEquals("Not connected · last seen just now", pcStatus(LinkState.Ready, now - 59_000, now))
        assertEquals("Not connected · last seen 1 min ago", pcStatus(LinkState.Ready, now - 60_000, now))
        assertEquals("Not connected · last seen 2 h ago", pcStatus(LinkState.Ready, now - 125 * min, now))
        assertEquals("Not connected · last seen yesterday", pcStatus(LinkState.Ready, now - 30 * 60 * min, now))
        assertEquals("Not connected · last seen 3 days ago", pcStatus(LinkState.Ready, now - 3 * 24 * 60 * min, now))
        // A clock that moved backwards is not "in the future".
        assertEquals("Not connected · last seen just now", pcStatus(LinkState.Ready, now + 5 * min, now))
    }
}
