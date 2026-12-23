package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LiteTest {
    private val full = LiteSignals(
        forced = false,
        lowRam = false,
        totalMemBytes = 8L shl 30,
        sdk = 36,
        powerSave = false,
        animatorScale = 1f,
        slowFrames = false,
    )

    @Test
    fun no_signal_means_full_effects() {
        assertNull(liteReason(full))
    }

    @Test
    fun forced_is_reported_first() {
        val s = full.copy(forced = true, lowRam = true, powerSave = true, slowFrames = true)
        assertEquals(LiteReason.Forced, liteReason(s))
    }

    @Test
    fun low_ram_device_turns_lite_on() {
        assertEquals(LiteReason.LowRam, liteReason(full.copy(lowRam = true)))
    }

    @Test
    fun small_memory_turns_lite_on() {
        assertEquals(LiteReason.SmallMemory, liteReason(full.copy(totalMemBytes = 2L shl 30)))
        assertNull("3 GB is enough", liteReason(full.copy(totalMemBytes = 3L shl 30)))
    }

    @Test
    fun old_android_turns_lite_on() {
        assertEquals(LiteReason.OldAndroid, liteReason(full.copy(sdk = 30)))
    }

    @Test
    fun battery_saver_turns_lite_on() {
        assertEquals(LiteReason.BatterySaver, liteReason(full.copy(powerSave = true)))
    }

    @Test
    fun animations_off_turn_lite_on() {
        assertEquals(LiteReason.AnimationsOff, liteReason(full.copy(animatorScale = 0f)))
    }

    /** Slow frames take the blur, never the movement: that would make a slow phone feel stiff as well. */
    @Test
    fun slow_frames_drop_the_blur_and_nothing_else() {
        val slow = full.copy(slowFrames = true)
        assertNull(liteReason(slow))
        assertEquals(LiteSwitch(checked = false, enabled = true, supporting = "Blur is off because it was slow on this phone"), liteSwitch(manual = false, signals = slow))
        assertEquals(LiteSwitch(checked = true, enabled = true, supporting = "No blur and no idle animation"), liteSwitch(manual = true, signals = slow.copy(forced = true)))
    }

    /** C10.2: the switch shows the state in effect; when something else forces Lite it reads on, is disabled, and says why. */
    @Test
    fun the_lite_switch_shows_the_effective_state() {
        assertEquals(LiteSwitch(checked = false, enabled = true, supporting = "No blur and no idle animation"), liteSwitch(manual = false, signals = full))
        assertEquals(LiteSwitch(checked = true, enabled = true, supporting = "No blur and no idle animation"), liteSwitch(manual = true, signals = full.copy(forced = true)))
        val saver = full.copy(powerSave = true)
        assertEquals(LiteSwitch(checked = true, enabled = false, supporting = "On while battery saver is on"), liteSwitch(manual = false, signals = saver))
        // Turned on by hand as well: still forced, so still disabled and still says why.
        assertEquals(LiteSwitch(checked = true, enabled = false, supporting = "On while battery saver is on"), liteSwitch(manual = true, signals = saver.copy(forced = true)))
        // Every other reason Lite turns on by itself is shown the same way.
        for (s in listOf(full.copy(lowRam = true), full.copy(totalMemBytes = 2L shl 30), full.copy(sdk = 30), full.copy(animatorScale = 0f))) {
            val sw = liteSwitch(manual = false, signals = s)
            assertEquals("$s", true, sw.checked)
            assertEquals("$s", false, sw.enabled)
            assertEquals("$s", true, sw.supporting.startsWith("On ") && !sw.supporting.endsWith("."))
        }
        assertEquals("On while animations are off", liteSwitch(false, full.copy(animatorScale = 0f)).supporting)
    }
}
