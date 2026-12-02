package dev.phonebridge.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.StrictMode
import android.util.Log
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface

/** What the routing rule needs to know about one network. */
data class NetSnapshot(
    val id: Long,
    val wifi: Boolean = false,
    val ethernet: Boolean = false,
    val cellular: Boolean = false,
    val vpn: Boolean = false,
)

/**
 * The network Relay should use for the local network while a VPN is up: the Wi-Fi (else the Ethernet) network
 * that is not itself a tunnel. Null when no VPN is up (nothing changes for people without one) or when the phone
 * has no Wi-Fi or Ethernet (a PC cannot be reached over mobile data anyway). Relay's relay servers are off, so
 * everything it sends is local-network traffic.
 */
fun lanNetworkToBind(nets: List<NetSnapshot>): Long? {
    if (nets.none { it.vpn }) return null
    val lan = nets.filter { !it.vpn }
    return (lan.firstOrNull { it.wifi } ?: lan.firstOrNull { it.ethernet })?.id
}

/** The text of the "wants to send" question: tapping the body does not answer it, so it says where the answer is. */
fun offerNotificationText(sizeBytes: ULong): String =
    "%.1f MB. Swipe down for Accept or Decline".format(sizeBytes.toDouble() / 1_048_576)

/**
 * What this phone itself knows about why a PC cannot be reached ([LanFact], measured), as one sentence every
 * surface shares (send, Touchpad, pairing); null when the network is fine, so the caller keeps its own words.
 */
fun lanBlame(net: LanFact): String? = when (net) {
    LanFact.VpnBlocked -> "A VPN on this phone is blocking $APP_NAME: reconnect it now that you are on Wi-Fi, allow LAN connections (or exclude $APP_NAME) in the VPN app, or turn it off."
    LanFact.NoLan -> "This phone isn't on Wi-Fi."
    LanFact.Ok -> null
}

/** The "did not receive" notification: says what the phone knows about the network, else asks if Relay runs there. */
fun notReceivedText(peerName: String, fileName: String, net: LanFact): String =
    "$peerName did not receive $fileName. ${lanBlame(net) ?: "Is $APP_NAME running there?"}"

/**
 * What this phone knows itself about reaching a PC on the local network (Part 9, ruling P17). [VpnBlocked]: a VPN is
 * up and Relay's traffic for the Wi-Fi's own addresses still leaves through the tunnel (measured, never guessed
 * from Android's answer to the binding: a VPN can refuse the binding and still let the local network through).
 * [NoLan]: no Wi-Fi or Ethernet, and no hotspot or USB link a PC could be on.
 */
enum class LanFact { Ok, NoLan, VpnBlocked }

/**
 * The [LanFact] for these networks. [wifiAddrs] are the LAN network's own IPv4 addresses, [probeLocal] the address a
 * socket aimed inside that network got (null: not measured), [otherLocal] whether a hotspot or USB link is up.
 */
fun lanFact(
    nets: List<NetSnapshot>,
    wifiAddrs: Set<String>,
    probeLocal: String?,
    otherLocal: Boolean,
    hotspotAddrs: Set<String> = emptySet(),
    hotspotProbe: String? = null,
): LanFact {
    val lan = nets.any { !it.vpn && (it.wifi || it.ethernet) }
    if (!lan) {
        if (!otherLocal) return LanFact.NoLan
        // A hotspot or USB link this phone hosts: with a VPN up its range is measured like the Wi-Fi's (ruling R10.6).
        if (nets.none { it.vpn } || hotspotProbe == null) return LanFact.Ok
        return if (hotspotProbe in hotspotAddrs) LanFact.Ok else LanFact.VpnBlocked
    }
    if (nets.none { it.vpn } || probeLocal == null) return LanFact.Ok
    return if (probeLocal in wifiAddrs) LanFact.Ok else LanFact.VpnBlocked
}

/**
 * A hotspot or USB-tethering interface (a PC may be on it although the phone has no Wi-Fi network of its own).
 * `wlan0` is the Wi-Fi client, which Android reports as a network of its own; mobile data, tunnels and loopback are not local.
 */
fun isLocalIface(name: String): Boolean {
    val n = name.lowercase()
    if (n == "wlan0") return false
    return listOf("ap", "swlan", "softap", "wlan", "rndis", "usb", "ncm", "eth", "bt-pan").any { n.startsWith(it) }
}

/**
 * Where the route probe aims: the LAN's gateway, else the next address in its own range (an IPv4 address only).
 * No packet is sent: a UDP socket is only connected, which makes the kernel pick its route and source address.
 */
fun probeTarget(gateway: String?, addr: String): String? {
    fun octets(a: String?) = a?.split('.')?.takeIf { p -> p.size == 4 && p.all { it.toIntOrNull() in 0..255 } }?.map { it.toInt() }
    val own = octets(addr) ?: return null
    if (octets(gateway) != null && gateway != "0.0.0.0") return gateway
    return (own.take(3) + (own[3] xor 1)).joinToString(".")
}

/**
 * Where the probe aims on a hotspot or USB link this phone hosts: a neighbour address inside its own range (the phone
 * is usually the gateway itself, so there is none to ask for). No packet is sent.
 */
fun hotspotTarget(addr: String): String? {
    val o = addr.split('.').takeIf { p -> p.size == 4 && p.all { it.toIntOrNull() in 0..255 } }?.map { it.toInt() } ?: return null
    val last = if (o[3] < 254) o[3] + 1 else o[3] - 1
    return (o.take(3) + last).joinToString(".")
}

/** The binding asked of Android: what it granted, and the (Wi-Fi, VPNs) pair it last refused (not asked again). */
data class BindState(val boundId: Long? = null, val refusedFor: Pair<Long, Set<Long>>? = null)

enum class BindStep { Bind, Unbind, Keep }

/** What to ask Android now: a refusal is asked again only when the Wi-Fi or the VPN changed. */
fun bindStep(s: BindState, want: Long?, vpnIds: Set<Long>): BindStep = when {
    want == null -> if (s.boundId != null) BindStep.Unbind else BindStep.Keep
    want == s.boundId -> BindStep.Keep
    s.refusedFor == (want to vpnIds) -> BindStep.Keep
    else -> BindStep.Bind
}

/** The state after asking: a refused binding is never remembered as bound. */
fun afterBind(s: BindState, want: Long, vpnIds: Set<Long>, ok: Boolean): BindState =
    if (ok) BindState(boundId = want) else BindState(refusedFor = want to vpnIds)

/** Which transports each network had: signal-strength updates change a network's capabilities every few seconds. */
class TransportsSeen {
    private val seen = HashMap<Long, Int>()

    /** True when [id]'s transports differ from the last ones seen (a new network counts). */
    @Synchronized fun changed(id: Long, transports: Int): Boolean = seen.put(id, transports) != transports

    @Synchronized fun forget(id: Long) { seen.remove(id) }
}

fun transportBits(c: NetworkCapabilities): Int =
    (if (c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) 1 else 0) or
        (if (c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) 2 else 0) or
        (if (c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) 4 else 0) or
        (if (c.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) 8 else 0)

/**
 * While a VPN is up, Relay's own traffic goes to the Wi-Fi network directly (`bindProcessToNetwork`): this is an
 * app-level route, not a change to the VPN or to any setting. Android only honours it when the VPN app allows
 * bypass (`VpnService.Builder.allowBypass`); a refusal is logged as one, kept, and asked again only when the Wi-Fi or
 * the VPN changes. Whether the local network is reachable anyway is measured each time ([fact]). Sockets made before
 * the binding keep their old route, so the caller binds before the node starts and tells the node when this reports
 * a change.
 */
object LanRoute {
    private const val TAG = "PhoneBridge"
    private var state = BindState()

    /** What this phone knows about its route to the local network (the reason on every surface, Home's VPN card). */
    @Volatile var fact: LanFact = LanFact.Ok
        private set

    /** True when the binding or [fact] changed (the node and the status then need to hear of it). */
    @Synchronized
    fun refresh(ctx: Context): Boolean = runCatching {
        val cm = ctx.getSystemService(ConnectivityManager::class.java)
        val nets = cm.allNetworks.mapNotNull { n ->
            val c = cm.getNetworkCapabilities(n) ?: return@mapNotNull null
            NetSnapshot(
                id = n.networkHandle,
                wifi = c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI),
                ethernet = c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
                cellular = c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
                vpn = c.hasTransport(NetworkCapabilities.TRANSPORT_VPN),
            ) to n
        }
        val snaps = nets.map { it.first }
        val vpnOn = snaps.any { it.vpn }
        val want = lanNetworkToBind(snaps)
        val vpnIds = snaps.filter { it.vpn }.map { it.id }.toSet()
        var changed = false
        when (bindStep(state, want, vpnIds)) {
            BindStep.Keep -> Unit
            BindStep.Unbind -> {
                val ok = cm.bindProcessToNetwork(null)
                Log.i(TAG, "LANROUTE unbound ok=$ok vpn=$vpnOn")
                AppLog.event("events", "lan_route", "bound" to false, "vpn" to vpnOn, "why" to "unbound")
                state = BindState()
                changed = true
            }
            BindStep.Bind -> {
                val id = want!!
                val ok = cm.bindProcessToNetwork(nets.first { it.first.id == id }.second)
                // A refusal must not leave the process bound to a network that is gone.
                if (!ok && state.boundId != null) cm.bindProcessToNetwork(null)
                Log.i(TAG, if (ok) "LANROUTE bound to wifi/ethernet vpn=$vpnOn" else "LANROUTE refused: the VPN does not let apps route around it")
                AppLog.event("events", "lan_route", "bound" to ok, "vpn" to vpnOn, "why" to if (ok) "bound" else "refused")
                changed = ok || state.boundId != null
                state = afterBind(state, id, vpnIds, ok)
            }
        }
        val now = measure(cm, nets)
        if (now != fact) {
            Log.i(TAG, "LANROUTE fact=$now")
            AppLog.event("events", "lan_fact", "fact" to now.name)
            fact = now
            changed = true
        }
        changed
    }.getOrElse {
        Log.i(TAG, "LANROUTE failed: ${it.message}")
        AppLog.event("events", "lan_route", "why" to "failed", "type" to it.javaClass.simpleName)
        false
    }

    private fun measure(cm: ConnectivityManager, nets: List<Pair<NetSnapshot, Network>>): LanFact {
        val snaps = nets.map { it.first }
        val lan = nets.firstOrNull { !it.first.vpn && it.first.wifi } ?: nets.firstOrNull { !it.first.vpn && it.first.ethernet }
        if (lan == null) {
            val hotspot = otherLocalAddrs()
            val probe = if (snaps.any { it.vpn }) hotspot.firstOrNull()?.let(::hotspotTarget)?.let(::probeLocal) else null
            return lanFact(snaps, emptySet(), null, otherLocal = hotspot.isNotEmpty(), hotspotAddrs = hotspot, hotspotProbe = probe)
        }
        if (snaps.none { it.vpn }) return LanFact.Ok
        val lp = cm.getLinkProperties(lan.second) ?: return LanFact.Ok
        val addrs = lp.linkAddresses.mapNotNull { (it.address as? Inet4Address)?.hostAddress }.toSet()
        val gateway = lp.routes.firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }?.gateway?.hostAddress
        val target = addrs.firstOrNull()?.let { probeTarget(gateway, it) }
        return lanFact(snaps, addrs, target?.let(::probeLocal), otherLocal = false)
    }

    /** The source address the kernel picks for a socket aimed at [target] (connect only: nothing is sent). */
    private fun probeLocal(target: String): String? {
        val old = StrictMode.getThreadPolicy()
        StrictMode.setThreadPolicy(StrictMode.ThreadPolicy.Builder(old).permitNetwork().build())
        return try {
            DatagramSocket().use { s ->
                s.connect(InetAddress.getByName(target), 9)
                s.localAddress?.takeUnless { it.isAnyLocalAddress }?.hostAddress
            }
        } catch (_: Throwable) {
            null
        } finally {
            StrictMode.setThreadPolicy(old)
        }
    }

    /** The IPv4 addresses of a hotspot or USB interface that is up (empty: none, so no PC can be on it). */
    private fun otherLocalAddrs(): Set<String> = runCatching {
        NetworkInterface.getNetworkInterfaces()?.toList().orEmpty()
            .filter { it.isUp && isLocalIface(it.name) }
            .flatMap { i -> i.inetAddresses.toList().filter { it is Inet4Address && it.isSiteLocalAddress }.mapNotNull { it.hostAddress } }
            .toSet()
    }.getOrDefault(emptySet())
}
