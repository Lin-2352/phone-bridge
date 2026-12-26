package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DiagnoseTest {
    private fun why(
        on: Boolean = true, paired: Boolean = true, link: LinkState? = LinkState.CantReach, net: LanFact = LanFact.Ok, saver: Boolean = false,
    ) = whyNotConnected(on, paired, link, net, saver)

    @Test fun each_cause_has_one_sentence_and_one_button() {
        // In the order they are looked at: each row also has every cause below it.
        val table = listOf(
            why(on = false, net = LanFact.NoLan, saver = true) to ("Relay is off on this phone." to "Turn on"),
            why(net = LanFact.NoLan, saver = true) to ("This phone isn't on Wi-Fi." to "Wi-Fi settings"),
            why(net = LanFact.VpnBlocked, saver = true) to ("A VPN on this phone is keeping Relay off your Wi-Fi." to "VPN settings"),
            why(saver = true) to ("Battery saver is on, which can cut Relay's connection." to "Battery saver settings"),
            why() to ("Studio is off, asleep, on another network or not running Relay." to "Try again"),
        )
        for ((cause, said) in table) assertEquals(said, cause!!.sentence("Studio") to cause.button)
        assertEquals(table.size, WhyNot.entries.size)
        assertEquals(WhyNot.PcAway, why(link = LinkState.Away))
    }

    @Test fun nothing_is_said_while_it_works_or_there_is_nothing_to_reach() {
        for (link in listOf(LinkState.Connected, LinkState.Connecting)) assertNull(why(link = link, saver = true))
        for (link in listOf(LinkState.Unknown, LinkState.Ready, null)) assertNull(why(link = link))
        assertNull(why(paired = false))
        assertNull(why(on = false, paired = false))
    }
}
