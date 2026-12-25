package dev.phonebridge.app.ui.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AttentionTest {
    @Test
    fun nothing_needed_is_empty() {
        assertTrue(needs(notifyAccess = true, screenshotsOn = true, photosGranted = true, controlOn = true, controlWaiting = true, pcForgot = false, appNotificationsOn = true).isEmpty())
        assertTrue(needs(notifyAccess = true, screenshotsOn = false, photosGranted = false, controlOn = false, controlWaiting = false, pcForgot = false, appNotificationsOn = true).isEmpty())
    }

    @Test
    fun priority_order_is_fixed() {
        assertEquals(listOf(Need.NotificationAccess, Need.PcForgotPhone), needs(false, false, true, true, false, true, appNotificationsOn = true))
        assertEquals(
            listOf(Need.NotificationAccess, Need.PhotosPermission, Need.ControlOff, Need.PcForgotPhone, Need.AppNotificationsOff),
            needs(notifyAccess = false, screenshotsOn = true, photosGranted = false, controlOn = false, controlWaiting = true, pcForgot = true, appNotificationsOn = false),
        )
    }

    @Test
    fun photos_only_matter_when_screenshots_are_on() {
        assertEquals(listOf(Need.PhotosPermission), needs(true, screenshotsOn = true, photosGranted = false, controlOn = true, controlWaiting = false, pcForgot = false, appNotificationsOn = true))
        assertTrue(needs(true, screenshotsOn = false, photosGranted = false, controlOn = true, controlWaiting = false, pcForgot = false, appNotificationsOn = true).isEmpty())
        assertTrue(needs(true, screenshotsOn = true, photosGranted = true, controlOn = true, controlWaiting = false, pcForgot = false, appNotificationsOn = true).isEmpty())
    }

    @Test
    fun control_off_only_matters_while_a_request_waits() {
        assertEquals(listOf(Need.ControlOff), needs(true, false, true, controlOn = false, controlWaiting = true, pcForgot = false, appNotificationsOn = true))
        assertTrue(needs(true, false, true, controlOn = false, controlWaiting = false, pcForgot = false, appNotificationsOn = true).isEmpty())
        assertTrue(needs(true, false, true, controlOn = true, controlWaiting = true, pcForgot = false, appNotificationsOn = true).isEmpty())
    }

    @Test
    fun control_waiting_never_without_a_refusal() {
        assertFalse(controlWaiting(refusedAtMs = 0, nowMs = 1_000, controlOn = false))
        assertFalse(controlWaiting(refusedAtMs = 0, nowMs = 60_000, controlOn = false))
    }

    @Test
    fun control_waiting_within_two_minutes_of_a_refusal() {
        val at = 1_700_000_000_000
        assertTrue(controlWaiting(at, nowMs = at, controlOn = false))
        assertTrue(controlWaiting(at, nowMs = at + 119_000, controlOn = false))
        assertTrue(controlWaiting(at, nowMs = at + 120_000, controlOn = false))
    }

    @Test
    fun control_waiting_ends_after_the_window() {
        val at = 1_700_000_000_000
        assertFalse(controlWaiting(at, nowMs = at + 120_001, controlOn = false))
        assertFalse(controlWaiting(at, nowMs = at + 3_600_000, controlOn = false))
        assertTrue(controlWaiting(at, nowMs = at + 200_000, controlOn = false, windowMs = 300_000))
    }

    @Test
    fun control_waiting_is_false_once_control_runs() {
        val at = 1_700_000_000_000
        assertFalse(controlWaiting(at, nowMs = at + 1_000, controlOn = true))
    }

    @Test
    fun a_refusal_in_the_future_does_not_count() {
        // The clock moved back after the refusal: not shown until it would have expired anyway.
        val at = 1_700_000_000_000
        assertFalse(controlWaiting(at, nowMs = at - 1_000, controlOn = false))
    }

    @Test
    fun app_notifications_off_comes_last() {
        assertEquals(listOf(Need.AppNotificationsOff), needs(true, false, true, true, false, false, appNotificationsOn = false))
        assertEquals(listOf(Need.PcForgotPhone, Need.AppNotificationsOff), needs(true, false, true, true, false, true, appNotificationsOn = false))
    }

    /** M3.7 (B5): nothing else on Home works until the identity is reset, so it comes first. */
    @Test fun a_lost_identity_comes_first() {
        assertEquals(
            Need.IdentityLost,
            needs(false, true, false, false, true, true, appNotificationsOn = false, identityLost = true).first(),
        )
        assertTrue(Need.IdentityLost !in needs(true, true, true, true, false, false, appNotificationsOn = true))
    }

    /**
     * Part 9: the card is shown while a VPN is measured to swallow Relay's traffic and the PC is not connected. It
     * used to wait for a send from this phone to fail, so a link that could not connect never showed it.
     */
    @Test fun the_vpn_card_shows_while_a_vpn_blocks_a_paired_pc() {
        val text = vpnHint(blocked = true, paired = true, connected = false)!!
        assertTrue(text, "Reconnect the VPN" in text && "LAN" in text && "turn the VPN off" in text)
        assertEquals(null, vpnHint(blocked = false, paired = true, connected = false))
        assertEquals(null, vpnHint(blocked = true, paired = false, connected = false))
    }

    /** A VPN that lets the LAN through must not leave a card on Home that never goes away. */
    @Test fun a_working_link_shows_no_vpn_card() {
        assertEquals(null, vpnHint(blocked = true, paired = true, connected = true))
    }

    @Test fun vpn_on_comes_after_every_other_need() {
        val all = needs(false, true, false, false, true, true, appNotificationsOn = false, identityLost = true, vpnOn = true)
        assertEquals(Need.VpnOn, all.last())
        assertEquals(Need.IdentityLost, all.first())
        assertTrue(Need.VpnOn !in needs(true, true, true, true, false, false, appNotificationsOn = true))
    }

    /** P1: with no PC paired, or Relay off, nothing is missing its way to a PC. */
    @Test fun notification_access_is_asked_only_with_a_pc_and_relay_on() {
        fun asks(pcPaired: Boolean, relayOn: Boolean) =
            Need.NotificationAccess in needs(false, false, true, true, false, false, appNotificationsOn = true, pcPaired = pcPaired, relayOn = relayOn)
        assertTrue(asks(pcPaired = true, relayOn = true))
        assertFalse("no PC paired", asks(pcPaired = false, relayOn = true))
        assertFalse("Relay off", asks(pcPaired = true, relayOn = false))
    }
}
