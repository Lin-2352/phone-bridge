package dev.phonebridge.app

import dev.phonebridge.app.ui.shareDialogModel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.pb_ffi.PbPeer

/** 4.2: "Send without confirming" skips the question only when it is on, the phone is unlocked and the target is paired. */
class ShareConfirmTest {
    @Test fun the_confirm_shows_unless_the_switch_is_on() {
        assertTrue(shareNeedsConfirm(switchOn = false, deviceLocked = false, targetPaired = true))
        assertFalse(shareNeedsConfirm(switchOn = true, deviceLocked = false, targetPaired = true))
    }

    @Test fun a_locked_phone_always_confirms() {
        assertTrue(shareNeedsConfirm(switchOn = true, deviceLocked = true, targetPaired = true))
    }

    @Test fun an_unpaired_target_always_confirms() {
        assertTrue(shareNeedsConfirm(switchOn = true, deviceLocked = false, targetPaired = false))
    }

    @Test fun the_last_pc_picked_is_offered_first() {
        val peers = listOf(PbPeer("a", "Alpha", "F1"), PbPeer("b", "Beta", "F2"), PbPeer("c", "Gamma", "F3"))
        val names = peers.associate { it.id to it.name }
        fun first(extra: String?, last: String?, default: String?) =
            shareDialogModel(peers, shareInitialPc(extra, last, default, peers.map { it.id }), names, defaultId = default).rows.first().id
        assertEquals("c", first(null, "c", "a"))
        assertEquals("a link to a PC beats the last pick", "b", first("b", "c", "a"))
        assertEquals("a last pick that is gone falls back to the default", "a", first(null, "zzz", "a"))
        assertEquals("an extra that is not paired is ignored", "c", first("zzz", "c", "a"))
        assertEquals(null, shareInitialPc(null, null, null, emptyList()))
    }

    @Test fun the_pref_defaults_to_off_and_old_preferences_read_as_off() {
        assertFalse(sendWithoutConfirmOn(emptyMap()))
        assertFalse("an old file without the key", sendWithoutConfirmOn(mapOf("auto_accept" to true, "default_pc" to "a")))
        assertFalse("a wrongly typed value", sendWithoutConfirmOn(mapOf(SEND_WITHOUT_CONFIRM_KEY to "true")))
        assertTrue(sendWithoutConfirmOn(mapOf(SEND_WITHOUT_CONFIRM_KEY to true)))
    }

    @Test fun turning_it_on_asks_for_the_unlock_and_turning_it_off_does_not() {
        assertEquals(dev.phonebridge.app.security.Guarded.AlwaysAllow, dev.phonebridge.app.security.gateFor(dev.phonebridge.app.security.SwitchKey.SendWithoutConfirm, true))
        assertEquals(null, dev.phonebridge.app.security.gateFor(dev.phonebridge.app.security.SwitchKey.SendWithoutConfirm, false))
    }
}
