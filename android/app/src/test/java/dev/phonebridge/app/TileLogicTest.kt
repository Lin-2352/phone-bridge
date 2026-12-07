package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

class TileLogicTest {
    /** With the keys lost a start can only fail: the tap goes to Relay, where Reset is. */
    @Test fun aTapWithLostKeysOpensRelayInsteadOfStarting() {
        assertEquals(TileClick.OpenReset, tileClick(shownOn = false, locked = false, identityLost = true))
        assertEquals(TileClick.OpenReset, tileClick(shownOn = false, locked = true, identityLost = true))
        assertEquals(TileClick.Stop, tileClick(shownOn = true, locked = false, identityLost = true))
    }

    @Test
    fun turningOnWhileUnlockedGoesThroughTheForegroundActivity() {
        // A background service start can be refused silently by the system
        // (realme): with the phone unlocked the tile never relies on it.
        assertEquals(TileClick.StartViaActivity, tileClick(shownOn = false, locked = false))
    }

    @Test
    fun turningOnWhileLockedStartsDirectlyWithoutAnUnlockPrompt() {
        // On the lock screen a tap must not demand a fingerprint first.
        assertEquals(TileClick.StartDirect, tileClick(shownOn = false, locked = true))
    }

    @Test
    fun turningOffStopsTheServiceLockedOrNot() {
        assertEquals(TileClick.Stop, tileClick(shownOn = true, locked = false))
        assertEquals(TileClick.Stop, tileClick(shownOn = true, locked = true))
    }

    @Test
    fun aKilledAppIsShownAsStoppedNotAsOn() {
        // The saved wish is "on" but nothing runs (Android killed it): the
        // tile says so and a tap starts it.
        assertEquals("Stopped. Tap to start", tileSubtitle(wished = true, running = false, starting = false, linked = null))
        assertEquals("Off", tileSubtitle(wished = false, running = false, starting = false, linked = null))
    }

    @Test
    fun theSubtitleFollowsTheRealState() {
        assertEquals("Starting\u2026", tileSubtitle(wished = true, running = false, starting = true, linked = null))
        assertEquals("On", tileSubtitle(wished = true, running = true, starting = false, linked = null))
        assertEquals("On", tileSubtitle(wished = true, running = true, starting = false, linked = "RMX PC", link = LinkState.Connected))
    }

    @Test
    fun aPairedPcNotInContactIsNotShownAsHealthy() {
        // F1: the active tile used to print the PC name whether or not it was reachable.
        // No last-seen time on the tile (owner, 2026-11-09): Home is the one place for it.
        assertEquals("On", tileSubtitle(true, true, false, "RMX PC", link = LinkState.Ready))
        assertEquals("On", tileSubtitle(true, true, false, "RMX PC", link = LinkState.CantReach))
        // Ruling P2 (owner: "in quick tiles it's okay now, it shows Relay On"): the tile is Relay's on/off switch.
        assertEquals("On", tileSubtitle(true, true, false, "RMX PC", link = LinkState.Away))
        assertEquals("On", tileSubtitle(true, true, false, null, link = null))
    }

    /** Part 5 F3: with the keys unreadable a tap can only fail ("Stopped. Tap to start" sent the person the wrong way). */
    @Test
    fun aTileWithUnreadableKeysSaysToResetNotToStart() {
        assertEquals(
            "Reset in $APP_NAME",
            tileSubtitle(wished = true, running = false, starting = false, linked = null, identityLost = true),
        )
        assertEquals("Off", tileSubtitle(wished = false, running = false, starting = false, linked = null, identityLost = false))
    }

    /** Audit d8: the service runs but its node is not up yet: every other surface says Starting, so does the tile. */
    @Test fun a_running_service_whose_node_is_not_up_says_starting() {
        assertEquals("Starting\u2026", tileSubtitle(wished = true, running = true, starting = false, linked = "RMX PC", link = null, nodeReady = false))
    }

    /** P8 item 5: a start that never comes up sends no event; the open tile repaints just after "Starting" lapses. */
    @Test fun a_starting_tile_repaints_when_the_start_lapses() {
        val since = 1_000L
        val repaint = startingRepaintMs(since, nowMs = 3_000L)
        org.junit.Assert.assertNotNull(repaint)
        // Painted again after the window ends (so the paint sees it ended), and not long after.
        org.junit.Assert.assertTrue(3_000L + repaint!! > since + STARTING_SHOWN_MS)
        org.junit.Assert.assertTrue(3_000L + repaint <= since + STARTING_SHOWN_MS + 1_000L)
        assertEquals(null, startingRepaintMs(0L, nowMs = 3_000L))
        assertEquals("already lapsed", null, startingRepaintMs(since, nowMs = since + STARTING_SHOWN_MS + 1))
    }
}
