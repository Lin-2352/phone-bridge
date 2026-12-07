package dev.phonebridge.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AutoAcceptTest {
    @Test fun alwaysAllowedIsNotAutoAcceptedWhileLocked() {
        assertFalse(shouldAutoAccept(alwaysAllowed = true, keyguardLocked = true))
        assertTrue(shouldAutoAccept(alwaysAllowed = true, keyguardLocked = false))
        assertFalse(shouldAutoAccept(alwaysAllowed = false, keyguardLocked = false))
    }

    @Test fun inputIsPausedWhileLockedOrAPromptIsUp() {
        assertFalse(inputAllowed(keyguardLocked = true, consentActive = false))
        assertFalse(inputAllowed(keyguardLocked = false, consentActive = true))
        assertTrue(inputAllowed(keyguardLocked = false, consentActive = false))
    }

    @Test fun allowFromNotificationOpensTheQuestionBelowAndroid12() {
        assertTrue(allowActionOpensActivity(29, gateOn = false))
        assertTrue(allowActionOpensActivity(30, gateOn = false))
        assertFalse(allowActionOpensActivity(31, gateOn = false))
    }

    /** On Android 12+ the notification's "Allow once" answered at once, past Relay's own unlock gate. */
    @Test fun allowFromNotificationOpensTheQuestionWhileTheUnlockGateIsOn() {
        assertTrue(allowActionOpensActivity(31, gateOn = true))
        assertTrue(allowActionOpensActivity(36, gateOn = true))
        assertFalse(allowActionOpensActivity(36, gateOn = false))
    }
}
