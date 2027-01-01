package dev.phonebridge.app.widget

import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.LinkState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class WidgetStateTest {
    @Test
    fun the_widget_line_follows_what_is_running_now() {
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        val bridge = dev.phonebridge.app.Bridge
        val prefs = dev.phonebridge.app.Prefs(ctx)
        try {
            // A fresh process, as after a restart.
            assertEquals("$APP_NAME is off", widgetLine(ctx))
            bridge.running.value = true
            assertEquals("Starting\u2026", widgetLine(ctx))
            prefs.identityLost = true
            assertEquals("$APP_NAME can't open its keys", widgetLine(ctx).substringBefore(" \u00b7"))
            assertTrue(widgetLine(ctx), "reset and pair again" in widgetLine(ctx))
        } finally {
            bridge.running.value = false
            prefs.identityLost = false
        }
    }

    /** F10: a PC in control is said on the widget, as on the status notification. */
    @Test
    fun the_widget_says_that_a_pc_is_in_control() {
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        val bridge = dev.phonebridge.app.Bridge
        try {
            bridge.running.value = true
            bridge.nodeReady.value = true
            bridge.controlledBy.value = "Desk PC"
            assertEquals("Desk PC is controlling this phone", widgetLine(ctx))
        } finally {
            bridge.running.value = false
            bridge.nodeReady.value = false
            bridge.controlledBy.value = null
        }
    }

    @Test
    fun labels_cover_off_unpaired_connected_unreachable() {
        assertEquals("$APP_NAME is off", widgetLabel(running = false, pcName = "DESK", link = LinkState.Connected))
        assertEquals("$APP_NAME is off", widgetLabel(running = false, pcName = null, link = null))
        assertEquals("No PC paired · pair a PC in $APP_NAME", widgetLabel(running = true, pcName = null, link = null))
        assertEquals("Connected to DESK", widgetLabel(running = true, pcName = "DESK", link = LinkState.Connected))
        assertEquals("Not connected to DESK", widgetLabel(running = true, pcName = "DESK", link = LinkState.Ready))
        assertEquals("Not connected to DESK · the PC is off or on another network", widgetLabel(true, "DESK", LinkState.CantReach))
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

    /** M8: the text names the default PC, so the colour follows only that PC's link (another PC's session does not count). */
    @Test
    fun the_colour_follows_the_default_pcs_link_only() {
        assertTrue(widgetHighlighted(running = true, defaultLink = LinkState.Connected))
        assertFalse("another PC connected, the default only paired", widgetHighlighted(running = true, defaultLink = LinkState.Ready))
        assertFalse(widgetHighlighted(running = true, defaultLink = LinkState.Away))
        assertFalse(widgetHighlighted(running = true, defaultLink = null))
        assertFalse("Relay off", widgetHighlighted(running = false, defaultLink = LinkState.Connected))
    }

    /**
     * P8 item 2: "Connecting", "Not connected" and "Waiting" go stale as much as "Connected" when the process dies
     * without onDestroy, so the alarm is armed whenever Relay runs; "Relay is off" is what a fresh process draws.
     */
    @Test
    fun the_stale_alarm_runs_whenever_relay_runs() {
        assertTrue(widgetStaleAlarm(running = true))
        assertFalse(widgetStaleAlarm(running = false))
    }

    @Test
    fun three_buttons_only_where_each_gets_a_finger() {
        assertEquals(false, chooserIsButton(110f, several = true))
        assertEquals(true, chooserIsButton(160f, several = true))
        assertEquals(false, chooserIsButton(240f, several = false))
    }

    /** The power button takes a third 48 dp place, and a fourth beside the chooser; narrower, the send buttons keep theirs. */
    @Test
    fun power_button_only_where_it_gets_a_finger_too() {
        assertFalse(powerIsButton(110f, several = false))
        assertTrue(powerIsButton(160f, several = false))
        assertFalse(powerIsButton(110f, several = true))
        assertFalse(powerIsButton(211f, several = true))
        assertTrue(powerIsButton(212f, several = true))
    }
}
