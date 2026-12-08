package dev.phonebridge.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FileAcceptGateTest {
    /** A fresh install, an old preferences file and a wrongly typed value all keep accepting without an unlock. */
    @Test fun the_switch_is_off_on_a_fresh_install() {
        assertFalse(askUnlockForFilesOn(emptyMap<String, Any>()))
        assertFalse("an old file without the key", askUnlockForFilesOn(mapOf("auto_accept" to true, "unlock_gate" to true)))
        assertFalse("a wrongly typed value", askUnlockForFilesOn(mapOf(ASK_UNLOCK_FILES_KEY to "true")))
        assertTrue(askUnlockForFilesOn(mapOf(ASK_UNLOCK_FILES_KEY to true)))
    }

    @Test fun a_file_accept_needs_no_unlock_by_default() {
        assertFalse(acceptNeedsUnlock(gateOn = true, askForFiles = false))
        assertFalse(acceptNeedsUnlock(gateOn = false, askForFiles = false))
    }

    /** The unlock gate is the one mechanism: with it off nothing asks, whatever the file switch says. */
    @Test fun the_switch_does_nothing_while_the_unlock_gate_is_off() {
        assertFalse(acceptNeedsUnlock(gateOn = false, askForFiles = true))
    }

    @Test fun gate_and_switch_on_open_the_unlock_question() {
        assertTrue(acceptNeedsUnlock(gateOn = true, askForFiles = true))
    }
}
