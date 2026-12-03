package dev.phonebridge.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Android's own prompt (screen capture, camera or microphone permission) can be answered after the request is gone:
 * the native side stops waiting 35 s after the request arrived (`SHARE_ANSWER_TIMEOUT`, audio `ASK_TIMEOUT`). A yes
 * after that must not start a share nobody waits for (seen on the device 2026-12-04: "Start now" at 40.5 s).
 */
class ConsentLateTest {
    @Test fun an_answer_after_the_window_is_too_late() {
        assertTrue(answerTooLate(askedAtMs = 1_000, nowMs = 41_500))
        assertTrue("the native wait ends at exactly 35 s", answerTooLate(askedAtMs = 1_000, nowMs = 36_000))
        assertTrue(answerTooLate(askedAtMs = 0, nowMs = 10_000, windowMs = 5_000))
    }

    @Test fun a_late_answer_saves_no_always_allow() {
        // "Always allow" chosen and Android's prompt said yes, but after the PC stopped waiting: nothing is stored.
        assertFalse(storesAlways(chose = true, androidPromptOk = true, tooLate = true))
        assertTrue(storesAlways(chose = true, androidPromptOk = true, tooLate = false))
        assertFalse(storesAlways(chose = true, androidPromptOk = false, tooLate = false))
        assertFalse(storesAlways(chose = false, androidPromptOk = true, tooLate = false))
    }

    @Test fun an_answer_inside_the_window_is_not() {
        assertFalse(answerTooLate(askedAtMs = 1_000, nowMs = 1_000))
        assertFalse(answerTooLate(askedAtMs = 1_000, nowMs = 35_999))
        assertFalse(answerTooLate(askedAtMs = 0, nowMs = 4_999, windowMs = 5_000))
    }
}
