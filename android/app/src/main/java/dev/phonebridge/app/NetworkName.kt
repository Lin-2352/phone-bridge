package dev.phonebridge.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import java.net.InetAddress
import java.net.NetworkInterface

/** One address of an interface, with its prefix length. */
data class Subnet(val address: String, val prefix: Int)

data class LocalNet(val name: String, val subnets: List<Subnet>)

/** This phone's interfaces and which of them are Android's own Wi-Fi, each with its gateways. Held in memory only, never saved or logged. */
data class NetView(val nets: List<LocalNet> = emptyList(), val wifis: Map<String, List<String>> = emptyMap())

private val NO_NAME = listOf("tun", "wg", "ppp", "rmnet", "ccmni")
private val USB = listOf("rndis", "usb", "ncm")

/**
 * What to call the network the link to the PC at [pcAddr] runs over, or null to say just "Connected". The interface
 * whose subnet holds that address decides (the narrowest one). Not [isLocalIface]: some phones use `wlan0` for the
 * hotspot.
 */
fun networkLabel(pcAddr: String?, nets: List<LocalNet>, wifis: Map<String, List<String>>, sentName: String?): String? {
    val pc = addressBytes(pcAddr) ?: return null
    // Before the subnets: a link-local address decides none, and it can still be the gateway.
    if (wifis.values.flatten().any { addressBytes(it)?.contentEquals(pc) == true }) return "PC's hotspot"
    val iface = nets.flatMap { n -> n.subnets.map { n.name to it } }
        .filter { (_, s) -> holds(s, pc) }
        .maxByOrNull { it.second.prefix }?.first ?: return null
    val name = iface.lowercase()
    return when {
        NO_NAME.any { name.startsWith(it) } -> null
        USB.any { name.startsWith(it) } -> "USB"
        iface in wifis -> sentName?.takeIf { it.isNotBlank() } ?: "Wi-Fi"
        else -> "This phone's hotspot"
    }
}

/** The bytes of a literal address (an IPv4-mapped one as IPv4); null for anything else, so nothing is looked up. */
private fun addressBytes(a: String?): ByteArray? {
    if (a == null || !(':' in a || a.count { it == '.' } == 3) || !a.all { it in "0123456789abcdefABCDEF.:" }) return null
    return runCatching { InetAddress.getByName(a).address }.getOrNull()
}

private fun holds(s: Subnet, pc: ByteArray): Boolean {
    val own = addressBytes(s.address) ?: return false
    // Link-local is on every interface, so it decides nothing.
    if (own.size != pc.size || s.prefix !in 1..own.size * 8 || InetAddress.getByAddress(own).isLinkLocalAddress) return false
    return (0 until s.prefix).all { bit -> (own[bit / 8].toInt() xor pc[bit / 8].toInt()) and (0x80 shr (bit % 8)) == 0 }
}

/** The interfaces as they are now. Asks the system, so never on the main thread. */
fun readNetView(ctx: Context): NetView = runCatching {
    val nets = NetworkInterface.getNetworkInterfaces()?.toList().orEmpty().filter { it.isUp && !it.isLoopback }.map { i ->
        LocalNet(i.name, i.interfaceAddresses.mapNotNull { a -> a.address.hostAddress?.let { Subnet(it.substringBefore('%'), a.networkPrefixLength.toInt()) } })
    }
    val cm = ctx.getSystemService(ConnectivityManager::class.java)
    // A VPN can report the Wi-Fi transport too. A phone can be on two Wi-Fi networks at once.
    val wifis = cm.allNetworks.mapNotNull { n ->
        cm.getNetworkCapabilities(n)
            ?.takeIf { it.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) && !it.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }
            ?.let { cm.getLinkProperties(n) }
    }.mapNotNull { l ->
        val gateways = l.routes.filter { it.isDefaultRoute }.mapNotNull { it.gateway?.takeUnless { g -> g.isAnyLocalAddress }?.hostAddress?.substringBefore('%') }
        l.interfaceName?.let { it to gateways }
    }.toMap()
    NetView(nets, wifis)
}.getOrDefault(NetView())
