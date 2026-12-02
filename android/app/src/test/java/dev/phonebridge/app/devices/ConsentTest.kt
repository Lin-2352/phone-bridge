package dev.phonebridge.app.devices

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConsentTest {
    @Test
    fun never_denies_without_asking() {
        assertEquals(ConsentStep.AutoDeny, consentStep(Allow.Never, keyguardLocked = false))
        assertEquals("also while locked", ConsentStep.AutoDeny, consentStep(Allow.Never, keyguardLocked = true))
    }

    @Test
    fun always_still_asks_while_locked() {
        assertEquals(ConsentStep.AutoAllow, consentStep(Allow.Always, keyguardLocked = false))
        assertEquals(ConsentStep.Ask, consentStep(Allow.Always, keyguardLocked = true))
    }

    @Test
    fun repeated_never_blocks_do_not_flood_the_timeline() {
        assertEquals(true, shouldNotifyBlock(null, 1_000L))
        assertEquals(false, shouldNotifyBlock(1_000L, 30_000L))
        assertEquals(true, shouldNotifyBlock(1_000L, 61_000L))
        assertEquals("a clock that went back shows it again", true, shouldNotifyBlock(100_000L, 5_000L))
    }

    @Test
    fun ask_asks() {
        assertEquals(ConsentStep.Ask, consentStep(Allow.Ask, keyguardLocked = false))
        assertEquals(ConsentStep.Ask, consentStep(Allow.Ask, keyguardLocked = true))
    }

    /** Ruling P5: Deny, Allow once (never stored) and, when the PC is known, Always allow. */
    @Test
    fun every_question_offers_deny_allow_once_and_always() {
        assertEquals(listOf("Deny", "Allow once", "Always allow"), consentAnswers(alwaysOffered = true))
        assertEquals("an unknown PC cannot be remembered", listOf("Deny", "Allow once"), consentAnswers(alwaysOffered = false))
    }

    /** G7: "Always" chosen in Relay's question is stored only after Android's capture prompt said yes. */
    @Test
    fun always_is_stored_only_after_androids_prompt_said_yes() {
        assertEquals(true, alwaysStoredNow(chosenAlways = true, androidPromptOk = true))
        assertEquals("a cancelled Android prompt stores nothing", false, alwaysStoredNow(chosenAlways = true, androidPromptOk = false))
        assertEquals(false, alwaysStoredNow(chosenAlways = false, androidPromptOk = true))
    }

    /** Fix round 1, I2: a second control request never takes over the question the person is answering. */
    @Test
    fun a_second_request_never_replaces_the_one_shown() {
        assertEquals(SecondAsk.Show, secondAsk(openId = null, incomingId = 7L))
        assertEquals("the same request again", SecondAsk.Same, secondAsk(openId = 7L, incomingId = 7L))
        assertEquals("another PC's request", SecondAsk.Busy, secondAsk(openId = 7L, incomingId = 8L))
    }

    @Test
    fun clipboard_goes_only_to_pcs_with_sync_on() {
        val all = mapOf<String, Any?>("a/clipboard_sync" to true, "b/clipboard_sync" to false, "c/other" to true)
        assertEquals(listOf("a"), peersWith(all, listOf("a", "b", "c", "d"), "clipboard_sync"))
    }

    // Part 10 ruling R10.1: Back denies, and so does any close without an answer (the PC must not wait its timeout).
    @Test fun aWindowClosedWithoutAnAnswerDeclinesForThePc() {
        assertTrue(declineOnClose(answered = false, haveRequest = true, changingConfig = false))
    }

    @Test fun anAnsweredRequestIsNotDeclinedAgainWhenTheWindowCloses() {
        assertFalse(declineOnClose(answered = true, haveRequest = true, changingConfig = false))
    }

    @Test fun aRotationOrThemeChangeIsNotAnAnswer() {
        assertFalse(declineOnClose(answered = false, haveRequest = true, changingConfig = true))
    }

    @Test fun nothingToDeclineWithoutARequest() {
        assertFalse(declineOnClose(answered = false, haveRequest = false, changingConfig = false))
    }
}
