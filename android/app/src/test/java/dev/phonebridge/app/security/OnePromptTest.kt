package dev.phonebridge.app.security

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Fix round 1: one unlock prompt at a time, so an answer never applies to another switch's change. */
class OnePromptTest {
    @Test
    fun a_second_flip_while_a_prompt_is_pending_is_ignored() {
        val one = OnePrompt()
        assertTrue(one.tryBegin())
        assertFalse("a prompt is pending", one.tryBegin())
        one.end()
        assertTrue("released", one.tryBegin())
    }

    @Test
    fun the_pending_prompt_is_released_on_success_failure_cancel_and_error() = runBlocking {
        val one = OnePrompt()
        assertEquals(true, one.exclusive { true })
        assertTrue("after success", one.tryBegin()); one.end()
        assertEquals(false, one.exclusive { false })
        assertTrue("after a failed or cancelled unlock", one.tryBegin()); one.end()

        val crash = runCatching { one.exclusive<Boolean> { error("prompt failed") } }
        assertTrue(crash.isFailure)
        assertTrue("after an error", one.tryBegin()); one.end()

        // The window closes while the prompt is up: the coroutine is cancelled.
        val answer = CompletableDeferred<Boolean>()
        val job = launch(start = CoroutineStart.UNDISPATCHED) { one.exclusive { answer.await() } }
        assertNull("a second one while it waits is ignored", one.exclusive { true })
        job.cancel()
        job.join()
        assertTrue("after the cancel", one.tryBegin()); one.end()
    }
}
