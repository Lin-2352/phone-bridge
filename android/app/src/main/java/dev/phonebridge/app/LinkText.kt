package dev.phonebridge.app

/**
 * What this phone knows about one paired PC, as Rust knows it (pb-transport `presence`, through `PbLink`).
 * This file is the only place a link is worded: the status notification, the tile, the Quick panel, the widget,
 * Home and Settings all come here, so they can never disagree.
 */
enum class LinkState { Unknown, Connecting, Connected, Ready, Away, CantReach }

data class PcLink(val state: LinkState, val lastContactMs: Long = 0L)

fun Map<String, PcLink>.stateOf(id: String?): LinkState? = id?.let { this[it]?.state }

/**
 * Home's "last seen" for one PC: its own last contact ([link], or [savedMs] from an earlier run), else the old
 * shared stamp [anyPcMs] (an install from before the per-PC one).
 */
fun lastSeenFor(link: PcLink?, savedMs: Long, anyPcMs: Long): Long {
    val own = maxOf(link?.lastContactMs ?: 0L, savedMs)
    return if (own > 0L) own else anyPcMs
}

/** The status line for one PC (notification, Quick panel, widget). */
fun linkTitle(state: LinkState?, pc: String): String = when (state) {
    LinkState.Connected -> "Connected to $pc"
    LinkState.Connecting -> "Connecting to $pc…"
    LinkState.Away -> "$pc is away"
    LinkState.CantReach -> "Can't reach $pc"
    // Nothing open and nothing failed (the phone's screen was off, or the link is turned off): they are paired.
    LinkState.Ready, LinkState.Unknown, null -> "Paired with $pc"
}

/** The tile's second line: short, and "On" when nothing more is known. */
fun linkTile(state: LinkState?, pc: String): String = when (state) {
    LinkState.Connected -> "Connected to $pc"
    LinkState.Connecting -> "Connecting…"
    LinkState.Away -> "$pc is away"
    LinkState.CantReach -> "Can't reach $pc"
    LinkState.Ready, LinkState.Unknown, null -> "On"
}

fun linkStateOf(s: uniffi.pb_ffi.PbLinkState): LinkState = when (s) {
    uniffi.pb_ffi.PbLinkState.UNKNOWN -> LinkState.Unknown
    uniffi.pb_ffi.PbLinkState.CONNECTING -> LinkState.Connecting
    uniffi.pb_ffi.PbLinkState.CONNECTED -> LinkState.Connected
    uniffi.pb_ffi.PbLinkState.READY -> LinkState.Ready
    uniffi.pb_ffi.PbLinkState.AWAY -> LinkState.Away
    uniffi.pb_ffi.PbLinkState.CANT_REACH -> LinkState.CantReach
}

/** Tell the node whether to hold the link now (screen on/off, service start, pairing, the switch). */
fun syncLink(ctx: android.content.Context) {
    val app = ctx.applicationContext
    val screenOn = app.getSystemService(android.os.PowerManager::class.java).isInteractive
    val node = Bridge.node
    val on = linkWanted(screenOn, Prefs(app).stayConnected, node != null)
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
