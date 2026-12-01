package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class IdleTest {
    @Test
    fun no_sampling_when_idle() {
        // No PC session and no Relay screen: no timer at all, screen on or off.
        assertNull(sampleIntervalMs(sessionActive = false, uiVisible = false, interactive = true))
        assertNull(sampleIntervalMs(sessionActive = false, uiVisible = false, interactive = false))
    }

    @Test
    fun sampling_during_a_session() {
        assertEquals(10_000L, sampleIntervalMs(sessionActive = true, uiVisible = false, interactive = true))
        assertEquals(60_000L, sampleIntervalMs(sessionActive = true, uiVisible = false, interactive = false))
        assertEquals(10_000L, sampleIntervalMs(sessionActive = false, uiVisible = true, interactive = true))
    }

}
