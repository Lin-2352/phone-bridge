package dev.phonebridge.app.audio

import org.junit.Assert.assertEquals
import org.junit.Test

/** Relay's network threads run at the capture thread's priority while a share runs, and get their own back after. */
class NetworkBoostTest {
    private val prio = mutableMapOf(11 to 0, 12 to 0, 13 to -2)
    private val boost = NetworkBoost(get = { prio.getValue(it) }, set = { tid, p -> if (tid !in prio) throw IllegalArgumentException("gone"); prio[tid] = p })

    @Test fun raise_sets_each_thread_and_lower_gives_back_what_it_had() {
        boost.raise(listOf(11, 13), -16)
        assertEquals(mapOf(11 to -16, 12 to 0, 13 to -16), prio)
        boost.lower()
        assertEquals(mapOf(11 to 0, 12 to 0, 13 to -2), prio)
    }

    @Test fun a_second_raise_keeps_the_first_saved_levels() {
        boost.raise(listOf(11), -16)
        boost.raise(listOf(11, 12), -16)
        boost.lower()
        assertEquals(0, prio[11])
        assertEquals(0, prio[12])
    }

    @Test fun lowering_twice_or_without_a_raise_changes_nothing() {
        boost.lower()
        boost.raise(listOf(11), -16)
        boost.lower()
        prio[11] = -4
        boost.lower()
        assertEquals(-4, prio[11])
    }

    @Test fun a_thread_that_is_gone_is_skipped_and_reported() {
        val raised = boost.raise(listOf(11, 99), -16)
        assertEquals(listOf(11), raised)
        boost.lower()
        assertEquals(0, prio[11])
    }
}
