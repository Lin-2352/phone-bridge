package dev.phonebridge.app

/**
 * What this phone knows about one paired PC, as Rust knows it (pb-transport `presence`, through `PbLink`).
 * This file is the only place a link is worded: the status notification, the tile, the Quick panel, the widget,
 * Home and Settings all come here, so they can never disagree.
 */
enum class LinkState { Unknown, Connecting, Connected, Ready, Away, CantReach }

/** [network] is the Wi-Fi name the PC sent and [address] the PC's own, both only while linked and never saved. */
data class PcLink(
    val state: LinkState,
    val lastContactMs: Long = 0L,
    val network: String? = null,
    val address: String? = null,
    val battery: Int? = null,
    val charging: Boolean = false,
)

/** The PC's battery for its page, while linked. */
fun batteryText(link: PcLink?): String? {
    val percent = link?.takeIf { it.state == LinkState.Connected }?.battery ?: return null
    return if (link.charging) "$percent%, charging" else "$percent%"
}

fun Map<String, PcLink>.stateOf(id: String?): LinkState? = id?.let { this[it]?.state }

/**
 * Home's "last seen" for one PC: its own last contact ([link], or [savedMs] from an earlier run), else the old
 * shared stamp [anyPcMs] (an install from before the per-PC one).
 */
fun lastSeenFor(link: PcLink?, savedMs: Long, anyPcMs: Long): Long {
    val own = maxOf(link?.lastContactMs ?: 0L, savedMs)
    return if (own > 0L) own else anyPcMs
}

/**
 * What to save as one PC's "last seen" after a links change (P8 item 4): its newest reported contact [contactMs], and
 * [nowMs] when the link was Connected and is not any more (it was up until now; Rust's last contact can be hours old
 * then). Never older than [savedMs].
 */
fun lastSeenAfter(before: LinkState?, after: LinkState?, contactMs: Long, nowMs: Long, savedMs: Long): Long {
    val closedNow = before == LinkState.Connected && after != LinkState.Connected
    return maxOf(savedMs, contactMs, if (closedNow) nowMs else 0L)
}

/**
 * The status line for one PC (notification, Quick panel, widget, Settings). Ruling P2 (owner, 2026-12-01): connected
 * means the two can reach each other through Relay right now; anything else is "not connected", and [linkReason]
 * says why when it is known.
 */
fun linkTitle(state: LinkState?, pc: String): String = when (state) {
    LinkState.Connecting -> "Connecting to $pc…"
    else -> "${linkWord(state)} to $pc"
}

/** The link in a word, for a place that already names the PC (C9.5): Connected, Connecting…, Not connected. */
fun linkWord(state: LinkState?): String = when (state) {
    LinkState.Connected -> "Connected"
    LinkState.Connecting -> "Connecting…"
    LinkState.Away, LinkState.CantReach, LinkState.Ready, LinkState.Unknown, null -> "Not connected"
}

/**
 * Home's line under the PC's name: [linkWord] (connected, with the network's name [via]), then while not connected the last contact ([seenAgo], "5 min ago";
 * last seen lives on Home only, owner 2026-11-09) and, on a line of its own, [linkReason].
 */
fun linkStatus(state: LinkState?, net: LanFact = LanFact.Ok, seenAgo: String? = null, via: String? = null): String {
    val word = linkWord(state)
    if (state == LinkState.Connected && via != null) return "$word \u00b7 $via"
    if (state == LinkState.Connected || state == LinkState.Connecting) return word
    val head = if (seenAgo != null) "$word · last seen $seenAgo" else word
    return linkReason(state, net)?.let { "$head\n$it" } ?: head
}

/**
 * Why it is not connected, when that is known (the notification's second line). Ruling P17 (2026-12-01): what this
 * phone knows itself ([net]: a VPN swallowing Relay's traffic, no Wi-Fi) comes before what it guesses about the PC.
 */
fun linkReason(state: LinkState?, net: LanFact = LanFact.Ok): String? = when {
    state == LinkState.Connected || state == LinkState.Connecting -> null
    net == LanFact.VpnBlocked -> "A VPN on this phone is blocking Relay"
    net == LanFact.NoLan -> "This phone isn't on Wi-Fi"
    state == LinkState.Away -> "Relay on the PC is paused or closed"
    state == LinkState.CantReach -> "The PC is off or on another network"
    else -> null
}

fun linkStateOf(s: uniffi.pb_ffi.PbLinkState): LinkState = when (s) {
    uniffi.pb_ffi.PbLinkState.UNKNOWN -> LinkState.Unknown
    uniffi.pb_ffi.PbLinkState.CONNECTING -> LinkState.Connecting
    uniffi.pb_ffi.PbLinkState.CONNECTED -> LinkState.Connected
    uniffi.pb_ffi.PbLinkState.READY -> LinkState.Ready
    uniffi.pb_ffi.PbLinkState.AWAY -> LinkState.Away
    uniffi.pb_ffi.PbLinkState.CANT_REACH -> LinkState.CantReach
}

/** Tell the node whether to hold the link now (screen on/off, service start, pairing). */
fun syncLink(ctx: android.content.Context) {
    val app = ctx.applicationContext
    val screenOn = app.getSystemService(android.os.PowerManager::class.java).isInteractive
    val node = Bridge.node
    val on = linkWanted(screenOn, node != null)
    if (!on && node != null) {
        // The idle close must leave before the CPU sleeps, or the PC waits for its watchdog instead.
        runCatching {
            app.getSystemService(android.os.PowerManager::class.java)
                .newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "relay:link-close")
                .acquire(2_000L)
        }
    }
    node?.setLinkWanted(on)
}
