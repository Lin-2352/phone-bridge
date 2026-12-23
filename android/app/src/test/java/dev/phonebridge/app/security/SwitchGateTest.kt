package dev.phonebridge.app.security

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** AND-3: the Quick panel and Settings ask for the same unlock before these switches turn on. */
class SwitchGateTest {
    @Test
    fun share_clipboard_on_needs_the_unlock() {
        // Settings has asked with AlwaysAllow since the gate came in: what you copy goes to a PC without a question.
        assertEquals(Guarded.AlwaysAllow, gateFor(SwitchKey.ShareClipboard, turningOn = true))
    }

    @Test
    fun accept_automatically_on_needs_the_unlock() {
        assertEquals(Guarded.AutoAccept, gateFor(SwitchKey.AcceptAutomatically, turningOn = true))
    }

    @Test
    fun passwords_and_codes_on_needs_the_unlock() {
        // Turning it on sends text an app marked sensitive to the PC: as much an "always allow" as Share clipboard.
        assertEquals(Guarded.AlwaysAllow, gateFor(SwitchKey.PasswordsAndCodes, turningOn = true))
    }

    @Test
    fun the_always_switches_on_need_the_unlock() {
        // Each one makes every paired PC "Always allow" for control, screen or audio (C10.4).
        for (k in listOf(SwitchKey.LetPcControl, SwitchKey.ShowScreenWithoutAsking, SwitchKey.ShareAudioWithoutAsking)) {
            assertEquals("$k", Guarded.AlwaysAllow, gateFor(k, turningOn = true))
        }
    }

    @Test
    fun turning_anything_off_never_does() {
        for (k in SwitchKey.entries) assertNull("$k off", gateFor(k, turningOn = false))
    }

    @Test
    fun every_reason_reads_like_the_switch() {
        for (k in SwitchKey.entries) {
            val r = switchReason(k)
            assertTrue("$k: \"$r\"", r.isNotBlank() && r[0].isUpperCase() && !r.endsWith("."))
        }
    }

    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }

    /**
     * A write of one of these switches' stored values: the Prefs setters, a PC's own switch, or the all-PCs Always
     * switches (control through [dev.phonebridge.app.Bridge.setAllowControl], screen, audio).
     */
    private val write = Regex(
        """\.(clipboardSync|autoAccept|sendSensitive|allowControl|allowScreen|audioSkipConfirmPhoneToPc)\s*=(?!=)|\.setPcFlag\(|Bridge\.setAllowControl\(""",
    )

    /** The one wrapper whose body is the write itself: its callers are what the scan checks. */
    private fun insideWrapper(lines: List<String>, i: Int): Boolean =
        lines.subList(maxOf(0, i - 3), i).any { it.contains("fun setAllowControl(") }

    /**
     * Every place that writes one of these switches does it in the change it hands to [flipSwitch] (so [gateFor]
     * decides), either on the same line or in a `val apply = { ... }` that flipSwitch receives within a few lines.
     * Prefs (the setters themselves) is the only exception.
     */
    @Test
    fun the_panel_and_settings_use_one_rule() {
        val hits = mutableListOf<String>()
        val bypass = mutableListOf<String>()
        root.walkTopDown().filter { it.isFile && it.extension == "kt" && it.name != "Prefs.kt" }.forEach { f ->
            val lines = f.readLines()
            lines.forEachIndexed { i, line ->
                if (line.trimStart().startsWith("//") || line.trimStart().startsWith("*")) return@forEachIndexed
                if (!write.containsMatchIn(line) || insideWrapper(lines, i)) return@forEachIndexed
                val where = "${f.name}:${i + 1}"
                hits += where
                val viaRule = line.contains("flipSwitch(") ||
                    (line.contains("val apply = {") && lines.drop(i + 1).take(4).any { it.contains("flipSwitch(") })
                if (!viaRule) bypass += where
            }
        }
        // The scan must see the known places, or it proves nothing.
        assertTrue("found only $hits", hits.any { it.startsWith("Quick.kt") } && listOf("SharePages.kt", "PhonePages.kt", "PcPages.kt").all { f -> hits.any { it.startsWith(f) } })
        assertEquals("writes that skip gateFor", emptyList<String>(), bypass)
    }
}
