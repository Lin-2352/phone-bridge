package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** What "Connected · …" names: decided by the interface whose subnet holds the PC's address. */
class NetworkNameTest {
    private fun net(name: String, vararg subnets: Pair<String, Int>) = LocalNet(name, subnets.map { Subnet(it.first, it.second) })

    private val wifi = net("wlan0", "192.0.2.20" to 24, "fe80::20" to 64)
    private val hotspot = net("wlan1", "198.51.100.1" to 24, "fe80::1" to 64)
    private val usb = net("rndis0", "203.0.113.1" to 24)
    private val nets = listOf(wifi, hotspot, usb)

    @Test fun the_interface_that_holds_the_pc_decides() {
        fun label(pc: String?, all: List<LocalNet> = nets, gateway: String? = "192.0.2.1", sent: String? = "Campus WiFi") =
            networkLabel(pc, all, "wlan0", gateway, sent)

        val rows = listOf(
            Triple("the Wi-Fi, by the name the PC sent", label("192.0.2.7"), "Campus WiFi"),
            Triple("the Wi-Fi, no name sent", label("192.0.2.7", sent = null), "Wi-Fi"),
            Triple("a blank name is no name", label("192.0.2.7", sent = "  "), "Wi-Fi"),
            Triple("the PC is the gateway", label("192.0.2.1"), "PC's hotspot"),
            Triple("this phone's hotspot", label("198.51.100.7"), "This phone's hotspot"),
            Triple("USB", label("203.0.113.7"), "USB"),
            Triple("usb0", label("192.0.2.7", listOf(net("usb0", "192.0.2.20" to 24))), "USB"),
            Triple("ncm0", label("192.0.2.7", listOf(net("ncm0", "192.0.2.20" to 24))), "USB"),
            Triple("a phone whose hotspot is wlan0", networkLabel("192.0.2.7", listOf(wifi), null, null, "Campus WiFi"), "This phone's hotspot"),
            Triple("an IPv4-mapped address", label("::ffff:192.0.2.7"), "Campus WiFi"),
            Triple("IPv6 in the Wi-Fi's range", label("2001:db8:1::7", listOf(net("wlan0", "2001:db8:1::20" to 64))), "Campus WiFi"),
            Triple("link-local is on every interface", label("fe80::7"), null),
            Triple("the narrower range wins", label("192.0.2.7", listOf(net("tun0", "192.0.2.1" to 8), wifi)), "Campus WiFi"),
            Triple("no address", label(null), null),
            Triple("an address no interface holds", label("10.9.8.7"), null),
            Triple("not an address", label("desk.example"), null),
        ) + listOf("tun0", "wg0", "ppp0", "rmnet_data0", "ccmni0").map {
            Triple("$it has no name", label("192.0.2.7", listOf(net(it, "192.0.2.20" to 24))), null)
        }
        for ((what, got, want) in rows) assertEquals(what, want, got)
    }
}
