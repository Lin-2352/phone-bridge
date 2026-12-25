package dev.phonebridge.app

import android.content.Intent
import android.os.BatteryManager
import android.os.Looper
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbLink
import uniffi.pb_ffi.PbLinkState
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class BatteryWatchTest {
    private val app = RuntimeEnvironment.getApplication()
    private val told = ArrayList<Pair<Int?, Boolean>>()

    @After fun off() {
        Bridge.resetLinks(app, begin = false)
        Bridge.node = null
        Bridge.pcs.value = Pcs()
    }

    private fun battery(level: Int, status: Int) {
        @Suppress("DEPRECATION")
        app.sendStickyBroadcast(
            Intent(Intent.ACTION_BATTERY_CHANGED).putExtra(BatteryManager.EXTRA_LEVEL, level)
                .putExtra(BatteryManager.EXTRA_SCALE, 100).putExtra(BatteryManager.EXTRA_STATUS, status),
        )
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test fun the_battery_is_read_only_while_linked() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("a", "Desk PC", "f1"))
            override fun setBattery(percent: UByte?, charging: Boolean) { told += percent?.toInt() to charging }
        }
        BatteryWatch.run = java.util.concurrent.Executor { it.run() }
        val gen = Bridge.resetLinks(app, begin = true)
        fun link(state: PbLinkState) {
            Bridge.linksChanged(app, listOf(PbLink("a", state, 0uL, false)), gen)
            shadowOf(Looper.getMainLooper()).idle()
        }
        battery(64, BatteryManager.BATTERY_STATUS_CHARGING)
        link(PbLinkState.CONNECTING)
        assertEquals("not linked yet", emptyList<Any>(), told)
        link(PbLinkState.CONNECTED)
        assertEquals(listOf(64 to true), told.toList())
        battery(64, BatteryManager.BATTERY_STATUS_CHARGING)
        assertEquals("nothing changed, nothing sent", 1, told.size)
        battery(63, BatteryManager.BATTERY_STATUS_DISCHARGING)
        assertEquals(listOf(64 to true, 63 to false), told.toList())
        link(PbLinkState.CANT_REACH)
        battery(50, BatteryManager.BATTERY_STATUS_DISCHARGING)
        assertEquals("the link is gone: not read", 2, told.size)
    }

    @Test fun the_pcs_battery_shows_only_while_linked() {
        assertEquals("31%", batteryText(PcLink(LinkState.Connected, battery = 31)))
        assertEquals("31%, charging", batteryText(PcLink(LinkState.Connected, battery = 31, charging = true)))
        assertEquals(null, batteryText(PcLink(LinkState.Away, battery = 31)))
        assertEquals("a desk PC has none", null, batteryText(PcLink(LinkState.Connected)))
    }
}
