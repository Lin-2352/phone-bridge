package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LanRouteTest {
    private val wifi = NetSnapshot(id = 1, wifi = true)
    private val cell = NetSnapshot(id = 2, cellular = true)
    private val vpn = NetSnapshot(id = 3, vpn = true)
    private val ethernet = NetSnapshot(id = 4, ethernet = true)

    @Test fun noVpnMeansNoBinding() = assertNull(lanNetworkToBind(listOf(wifi, cell)))

    @Test fun vpnWithWifiBindsTheWifi() = assertEquals(1L, lanNetworkToBind(listOf(cell, vpn, wifi)))

    @Test fun vpnWithoutAnyLanNetworkBindsNothing() = assertNull(lanNetworkToBind(listOf(cell, vpn)))

    @Test fun ethernetCountsAsLanAndWifiIsPreferred() {
        assertEquals(4L, lanNetworkToBind(listOf(vpn, ethernet)))
        assertEquals(1L, lanNetworkToBind(listOf(vpn, ethernet, wifi)))
    }

    @Test fun aVpnOverWifiIsNotTheLanNetwork() {
        // The tunnel itself reports Wi-Fi as its transport on some phones: never bind to the tunnel.
        val tunnelOverWifi = NetSnapshot(id = 9, wifi = true, vpn = true)
        assertNull(lanNetworkToBind(listOf(tunnelOverWifi)))
        assertEquals(1L, lanNetworkToBind(listOf(tunnelOverWifi, wifi)))
    }

    // Part 9: whether a VPN swallows the local network is measured (where a socket for the Wi-Fi's own range would
    // leave from), never guessed from Android's answer to the binding: a VPN can refuse the binding and still let
    // the local network through.
    private val wifiAddr = setOf("10.21.12.26")

    @Test fun a_vpn_that_swallows_the_lan_reads_blocked() =
        assertEquals(LanFact.VpnBlocked, lanFact(listOf(cell, vpn, wifi), wifiAddr, probeLocal = "10.2.0.2", otherLocal = false))

    @Test fun a_vpn_that_lets_the_lan_through_is_not_blocked() =
        assertEquals(LanFact.Ok, lanFact(listOf(cell, vpn, wifi), wifiAddr, probeLocal = "10.21.12.26", otherLocal = false))

    @Test fun an_unmeasured_route_is_never_called_blocked() =
        assertEquals(LanFact.Ok, lanFact(listOf(vpn, wifi), wifiAddr, probeLocal = null, otherLocal = false))

    @Test fun without_a_vpn_nothing_is_blocked() =
        assertEquals(LanFact.Ok, lanFact(listOf(wifi), wifiAddr, probeLocal = "192.0.2.9", otherLocal = false))

    @Test fun mobile_data_alone_reads_no_lan_unless_a_hotspot_or_usb_link_is_up() {
        assertEquals(LanFact.NoLan, lanFact(listOf(cell), emptySet(), null, otherLocal = false))
        assertEquals(LanFact.NoLan, lanFact(listOf(cell, vpn), emptySet(), null, otherLocal = false))
        // The PC may be on this phone's hotspot or its USB cable: "not on Wi-Fi" would be the wrong reason.
        assertEquals(LanFact.Ok, lanFact(listOf(cell), emptySet(), null, otherLocal = true))
    }

    // Part 10 (ruling R10.6): the phone hosts the hotspot, a VPN is up, the PC joined it. The hotspot's own range is
    // measured like the Wi-Fi's: a VPN that takes it into the tunnel must read blocked, not "fine".
    private val hotspotAddr = setOf("192.168.43.1")

    @Test fun a_vpn_that_swallows_the_hotspot_reads_blocked() =
        assertEquals(
            LanFact.VpnBlocked,
            lanFact(listOf(cell, vpn), emptySet(), null, otherLocal = true, hotspotAddrs = hotspotAddr, hotspotProbe = "10.2.0.2"),
        )

    @Test fun a_vpn_that_lets_the_hotspot_through_is_ok() =
        assertEquals(
            LanFact.Ok,
            lanFact(listOf(cell, vpn), emptySet(), null, otherLocal = true, hotspotAddrs = hotspotAddr, hotspotProbe = "192.168.43.1"),
        )

    @Test fun a_hotspot_without_a_vpn_is_ok_without_a_probe() =
        assertEquals(LanFact.Ok, lanFact(listOf(cell), emptySet(), null, otherLocal = true, hotspotAddrs = hotspotAddr, hotspotProbe = null))

    @Test fun an_unmeasured_hotspot_route_is_never_called_blocked() =
        assertEquals(LanFact.Ok, lanFact(listOf(cell, vpn), emptySet(), null, otherLocal = true, hotspotAddrs = hotspotAddr, hotspotProbe = null))

    @Test fun the_hotspot_probe_aims_at_a_neighbour_in_its_own_range() {
        assertEquals("192.168.43.2", hotspotTarget("192.168.43.1"))
        assertEquals("192.168.43.253", hotspotTarget("192.168.43.254"))
        assertEquals("192.168.43.9", hotspotTarget("192.168.43.8"))
        assertNull(hotspotTarget("not an address"))
    }

    @Test fun hotspot_and_usb_interfaces_are_local_and_mobile_or_tunnel_ones_are_not() {
        for (n in listOf("ap0", "wlan1", "swlan0", "rndis0", "usb0", "eth0")) assertTrue(n, isLocalIface(n))
        for (n in listOf("ccmni0", "rmnet_data1", "tun0", "lo", "dummy0", "v4-rmnet_data0", "ppp0", "wlan0")) assertTrue(n, !isLocalIface(n))
    }

    @Test fun a_refused_binding_is_not_remembered_as_bound() {
        val after = afterBind(BindState(), want = 1, vpnIds = setOf(3), ok = false)
        assertNull(after.boundId)
        // Asking again for the same Wi-Fi under the same VPN changes nothing.
        assertEquals(BindStep.Keep, bindStep(after, want = 1, vpnIds = setOf(3)))
    }

    @Test fun a_refusal_is_retried_when_the_vpn_or_the_wifi_changes() {
        val refused = afterBind(BindState(), want = 1, vpnIds = setOf(3), ok = false)
        assertEquals(BindStep.Bind, bindStep(refused, want = 1, vpnIds = setOf(5)))
        assertEquals(BindStep.Bind, bindStep(refused, want = 7, vpnIds = setOf(3)))
    }

    @Test fun a_granted_binding_is_kept_and_dropped_when_no_vpn_is_left() {
        val bound = afterBind(BindState(), want = 1, vpnIds = setOf(3), ok = true)
        assertEquals(1L, bound.boundId)
        assertEquals(BindStep.Keep, bindStep(bound, want = 1, vpnIds = setOf(3)))
        assertEquals(BindStep.Unbind, bindStep(bound, want = null, vpnIds = emptySet()))
        assertEquals(BindStep.Keep, bindStep(BindState(), want = null, vpnIds = emptySet()))
    }

    @Test fun the_probe_aims_inside_the_lan_itself() {
        assertEquals("10.21.0.1", probeTarget(gateway = "10.21.0.1", addr = "10.21.12.26"))
        assertEquals("10.21.12.27", probeTarget(gateway = null, addr = "10.21.12.26"))
        assertEquals("10.21.12.26", probeTarget(gateway = "0.0.0.0", addr = "10.21.12.27"))
        assertNull(probeTarget(gateway = null, addr = "fe80::1"))
    }

    @Test fun a_signal_change_alone_is_not_a_network_change() {
        val seen = TransportsSeen()
        assertTrue(seen.changed(1L, 0b0010))
        assertTrue(!seen.changed(1L, 0b0010))
        assertTrue(seen.changed(1L, 0b0110))
        seen.forget(1L)
        assertTrue(seen.changed(1L, 0b0110))
    }

    @Test fun aFailedSendNamesTheVpnWhenItBlocksRelay() {
        val t = notReceivedText("My PC", "a.pdf", LanFact.VpnBlocked)
        assertTrue(t, "VPN" in t && "My PC" in t && "a.pdf" in t)
    }

    @Test fun aFailedSendSaysWhenThePhoneIsNotOnWifi() {
        val t = notReceivedText("My PC", "a.pdf", LanFact.NoLan)
        assertTrue(t, "Wi-Fi" in t && "VPN" !in t)
    }

    @Test fun whatThePhoneKnowsAboutTheNetworkIsOneSentenceForEverySurface() {
        assertNull(lanBlame(LanFact.Ok))
        assertTrue("VPN" in lanBlame(LanFact.VpnBlocked)!!)
        assertTrue("Wi-Fi" in lanBlame(LanFact.NoLan)!!)
    }

    @Test fun theOfferNotificationSaysWhereTheAnswerIs() {
        val t = offerNotificationText(300_000UL)
        assertTrue(t, "300 KB" in t && "Accept" in t && "Decline" in t)
    }

    @Test fun aFailedSendStaysPlainWithoutAVpn() =
        assertEquals("My PC did not receive a.pdf. Is Relay running there?", notReceivedText("My PC", "a.pdf", LanFact.Ok))
}
