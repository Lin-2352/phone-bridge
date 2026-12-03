package dev.phonebridge.app.security

import androidx.lifecycle.Lifecycle
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Fix round 2: a prompt that never answers (not shown because the window's state was saved, or dismissed without a
 * callback) must not hold [OnePrompt] for good, or every gated switch and consent Allow is ignored meanwhile.
 */
class PromptBackstopTest {
    @Test
    fun only_a_started_window_may_prompt() {
        assertFalse(mayPrompt(Lifecycle.State.DESTROYED))
        assertFalse(mayPrompt(Lifecycle.State.INITIALIZED))
        assertFalse("created (stopped, state may be saved)", mayPrompt(Lifecycle.State.CREATED))
        assertTrue(mayPrompt(Lifecycle.State.STARTED))
        assertTrue(mayPrompt(Lifecycle.State.RESUMED))
    }

    @Test
    fun the_wait_is_two_minutes() {
        assertEquals(120_000L, PROMPT_TIMEOUT_MS)
    }

    @Test
    fun a_never_answering_unlock_releases_the_guard_after_the_timeout() = runBlocking {
        val one = OnePrompt()
        var cancelled = false
        // A short timeout stands in for the two minutes; the outer limit turns a hang into a failure.
        val answer = withTimeout(5_000) {
            one.exclusive {
                answerWithin(50) {
                    try {
                        awaitCancellation()
                    } finally {
                        cancelled = true // where the real prompt's invokeOnCancellation cancels the authentication
                    }
                }
            }
        }
        assertEquals("no answer counts as no", false, answer)
        assertTrue("the prompt was cancelled", cancelled)
        assertTrue("the guard is free again", one.tryBegin())
    }

    @Test
    fun an_answer_in_time_stands() = runBlocking {
        assertTrue(answerWithin(5_000) { true })
        assertFalse(answerWithin(5_000) { false })
    }
}
