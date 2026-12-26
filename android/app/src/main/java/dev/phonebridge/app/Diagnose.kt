package dev.phonebridge.app

/** "Why am I not connected?", from this phone's side: one cause, one sentence, one button. Looked at in this order. */
internal enum class WhyNot(val button: String) {
    RelayOff("Turn on"),
    NoWifi("Wi-Fi settings"),
    Vpn("VPN settings"),
    BatterySaver("Battery saver settings"),
    PcAway("Try again");

    fun sentence(pc: String): String = when (this) {
        RelayOff -> "$APP_NAME is off on this phone."
        NoWifi -> "This phone isn't on Wi-Fi."
        Vpn -> "A VPN on this phone is keeping $APP_NAME off your Wi-Fi."
        BatterySaver -> "Battery saver is on, which can cut $APP_NAME's connection."
        PcAway -> "$pc is off, asleep, on another network or not running $APP_NAME."
    }
}

internal const val WHY_NOT_TITLE = "Why am I not connected?"

/**
 * Null: connected, on its way there, or no PC to reach. While Relay runs only a link that has failed ([LinkState.Away],
 * [LinkState.CantReach]) or a network this phone knows to be wrong counts; a link not looked at yet says nothing.
 */
internal fun whyNotConnected(relayOn: Boolean, paired: Boolean, link: LinkState?, net: LanFact, batterySaver: Boolean): WhyNot? = when {
    !paired -> null
    !relayOn -> WhyNot.RelayOff
    link == LinkState.Connected || link == LinkState.Connecting -> null
    net == LanFact.NoLan -> WhyNot.NoWifi
    net == LanFact.VpnBlocked -> WhyNot.Vpn
    link != LinkState.Away && link != LinkState.CantReach -> null
    batterySaver -> WhyNot.BatterySaver
    else -> WhyNot.PcAway
}
