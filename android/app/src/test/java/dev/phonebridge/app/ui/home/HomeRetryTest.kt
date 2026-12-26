package dev.phonebridge.app.ui.home

import dev.phonebridge.app.ui.components.Mood
import org.junit.Assert.assertEquals
import org.junit.Test

class HomeRetryTest {
    @Test fun try_again_is_offered_only_while_the_pc_is_out_of_reach() {
        assertEquals(listOf(Mood.Off), Mood.entries.filter(::offersRetry))
    }
}
