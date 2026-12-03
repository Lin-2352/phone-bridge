package dev.phonebridge.app.ui

import dev.phonebridge.app.ui.components.linkFlows
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The link line on Home moves only while something is passing (a share). Connected is the normal state whenever
 * the phone's screen is on, so a line that flowed while merely connected redrew Home at the display's full rate
 * for as long as it was open (measured 2026-12-04: about 126 frames a second, 37% of a core on the main thread).
 */
class LinkFlowTest {
    @Test fun an_idle_connected_link_does_not_move() = assertFalse(linkFlows(connected = true, sharing = false, reducedMotion = false))

    @Test fun a_share_moves_the_line() = assertTrue(linkFlows(connected = true, sharing = true, reducedMotion = false))

    @Test fun reduced_motion_never_moves_it() = assertFalse(linkFlows(connected = true, sharing = true, reducedMotion = true))

    @Test fun a_link_that_is_not_up_never_moves() = assertFalse(linkFlows(connected = false, sharing = true, reducedMotion = false))
}
