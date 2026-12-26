package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.pb_ffi.PbPeer

/** A notification wakes the CPU only when there is a PC it could go to. */
class NotifyWakeTest {
    @Test fun no_pc_no_wake_lock() {
        Bridge.pcs.value = Pcs()
        assertEquals(false, worthWaking())
        Bridge.pcs.value = Pcs(listOf(PbPeer("a", "Desk PC", "f1")))
        assertEquals(true, worthWaking())
        Bridge.pcs.value = Pcs()
    }
}
