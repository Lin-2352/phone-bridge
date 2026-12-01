package dev.phonebridge.app.widget

import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.LinkState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WidgetStateTest {
    @Test
    fun labels_cover_off_unpaired_connected_unreachable() {
        assertEquals("$APP_NAME is off", widgetLabel(running = false, pcName = "DESK", link = LinkState.Connected))
        assertEquals("$APP_NAME is off", widgetLabel(running = false, pcName = null, link = null))
        assertEquals("Not paired yet", widgetLabel(running = true, pcName = null, link = null))
        assertEquals("Connected to DESK", widgetLabel(running = true, pcName = "DESK", link = LinkState.Connected))
        assertEquals("Paired with DESK", widgetLabel(running = true, pcName = "DESK", link = LinkState.Ready))
        assertEquals("Can't reach DESK", widgetLabel(true, "DESK", LinkState.CantReach))
        assertEquals("Starting\u2026", widgetLabel(running = false, pcName = null, link = null, starting = true))
    }

    @Test
    fun connected_means_a_live_session_as_on_home() {
        assertFalse(widgetConnected(running = false, pc = "DESK", sessions = 1, controlledBy = null, screenTo = null, cameraTo = null))
        assertFalse(widgetConnected(running = true, pc = null, sessions = 1, controlledBy = null, screenTo = null, cameraTo = null))
        assertFalse(widgetConnected(running = true, pc = "DESK", sessions = 0, controlledBy = null, screenTo = null, cameraTo = null))
        assertTrue(widgetConnected(running = true, pc = "DESK", sessions = 1, controlledBy = null, screenTo = null, cameraTo = null))
        assertTrue(widgetConnected(running = true, pc = "DESK", sessions = 0, controlledBy = "DESK", screenTo = null, cameraTo = null))
        assertTrue(widgetConnected(running = true, pc = "DESK", sessions = 0, controlledBy = null, screenTo = "DESK", cameraTo = null))
        assertTrue(widgetConnected(running = true, pc = "DESK", sessions = 0, controlledBy = null, screenTo = null, cameraTo = "DESK"))
    }

    /**
     * Part 5 F1: after a dead link a screen or camera share keeps its capture for 30 s, still listed (Stop works) but
     * the PC is not in contact: status, tile and widget must not read "Connected" for it.
     */
    @Test
    fun a_share_waiting_for_a_resume_is_not_contact() {
        assertEquals("DESK", inContact("DESK", waitingForResume = false))
        assertEquals(null, inContact("DESK", waitingForResume = true))
        assertEquals(null, inContact(null, waitingForResume = false))
        val shown = inContact("DESK", waitingForResume = true)
        assertFalse(widgetConnected(running = true, pc = "DESK", sessions = 0, controlledBy = null, screenTo = shown, cameraTo = null))
    }
}
