package dev.phonebridge.app.surfaces

import android.service.quicksettings.Tile
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.BridgeTileService
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** The tile as the shade reads it: its state and the line under its name. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class TileStateTest {
    @After fun off() { Bridge.running.value = false }

    @Test
    fun the_tile_shows_off_and_on() {
        val tile = Robolectric.buildService(BridgeTileService::class.java).create().get()
        // Not asked for: a wish with no service would read "Stopped. Tap to start".
        dev.phonebridge.app.Prefs(androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()).enabled = false
        for ((running, state) in listOf(false to Tile.STATE_INACTIVE, true to Tile.STATE_ACTIVE)) {
            Bridge.running.value = running
            tile.onStartListening()
            assertEquals(state, tile.qsTile.state)
            // No node in this test, so a running service reads "Starting".
            assertEquals(if (running) "Starting\u2026" else "Off", tile.qsTile.subtitle)
        }
        tile.onStopListening()
    }
}
