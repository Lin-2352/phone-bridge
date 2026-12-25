package dev.phonebridge.app

import dev.phonebridge.app.ui.home.pcStatus

/**
 * The one answer to "how is Relay doing with my PC", shared by the status notification, the Quick
 * Settings tile and panel, the widget and (through [pcStatus]) Home.
 */
data class RelayStatus(val title: String, val detail: String?, private val detailIsName: Boolean = false) {
    /** Both parts on one line (widget, Quick panel). A network's name keeps its capital. */
    val line: String get() = when {
        detail == null -> title
        detailIsName -> "$title \u00b7 $detail"
        else -> "$title \u00b7 ${detail.replaceFirstChar { it.lowercase() }}"
    }

    /** What the notification shows, both lines: it is posted again when this changes, not only the title. */
    val key: String get() = if (detail == null) title else "$title\n$detail"
}

/**
 * [running] the service runs; [ready] its node is up (until then the PC is unknown); [link] is what Rust knows
 * about that PC (every share is a connection of its own PC). The words for the link are [linkTitle]'s and [linkReason]'s.
 */
fun relayStatus(
    running: Boolean, ready: Boolean, pc: String?, link: LinkState?,
    controller: String? = null, discoveryOff: Boolean = false,
    identityLost: Boolean = false, audioHeld: String? = null, net: LanFact = LanFact.Ok, via: String? = null,
): RelayStatus = when {
    // The service stopped on purpose: "is off" would send the user the wrong way.
    identityLost -> RelayStatus("$APP_NAME can't open its keys", "Reset and pair again from $APP_NAME's Home screen")
    !running -> RelayStatus("$APP_NAME is off", null)
    !ready -> RelayStatus("Starting\u2026", null)
    controller != null -> RelayStatus("$controller is controlling this phone", null)
    pc == null -> RelayStatus("No PC paired", "Pair a PC in $APP_NAME")
    link == LinkState.Connected -> RelayStatus(linkTitle(link, pc), via, detailIsName = true)
    // The phone's audio capture waits for the PC's retry (muted, capturing, nothing sent): say so on every surface.
    audioHeld != null -> RelayStatus("Waiting for $audioHeld", "Phone audio goes on when it is back")
    link == LinkState.CantReach && discoveryOff && net == LanFact.Ok -> RelayStatus(linkTitle(link, pc), DISCOVERY_OFF_TEXT)
    else -> RelayStatus(linkTitle(link, pc), linkReason(link, net))
}

/** Said while the PC is away and another app holds the discovery port. */
const val DISCOVERY_OFF_TEXT = "Can't look for it on a new network: another app uses port 47199"
