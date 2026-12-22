package dev.phonebridge.app.devices

import org.junit.Assert.assertEquals
import org.junit.Test

class PhoneNameTest {
    @Test
    fun `the phone goes by the name in its settings`() {
        assertEquals("realme GT NEO 3", phoneName(" realme GT NEO 3 ", "RMX3561"))
        assertEquals("RMX3561", phoneName(null, "RMX3561"))
        assertEquals("RMX3561", phoneName("  ", "RMX3561"))
        assertEquals("Android", phoneName(null, null))
    }
}
