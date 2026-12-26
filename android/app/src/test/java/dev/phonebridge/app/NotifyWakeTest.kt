package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowPowerManager
import uniffi.pb_ffi.PbPeer

/** A notification wakes the CPU only when there is a PC it could go to. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class NotifyWakeTest {
    private val app = RuntimeEnvironment.getApplication()

    @Test fun no_pc_no_wake_lock() {
        Bridge.pcs.value = Pcs()
        holdForSend(app)
        assertEquals(null, ShadowPowerManager.getLatestWakeLock())
        Bridge.pcs.value = Pcs(listOf(PbPeer("a", "Desk PC", "f1")))
        holdForSend(app)
        assertNotNull(ShadowPowerManager.getLatestWakeLock())
        Bridge.pcs.value = Pcs()
    }
}
