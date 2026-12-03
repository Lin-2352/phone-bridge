package dev.phonebridge.app.devices

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * BOTH-1 #1: Share clipboard, Notifications on PC and Accept files automatically speak for every paired PC. While
 * Relay is off the node gives no PC list, so a change then must reach each PC through the list stored when Relay
 * last ran; the next start applies each PC's own flag ([dev.phonebridge.app.Bridge.applyPeerSwitches]).
 */
class SwitchWhileOffTest {
    private val a = "a".repeat(64)
    private val b = "b".repeat(64)
    private val stored = setOf(a, b)

    /** What the next start tells the node: the PCs (the node's own list then) whose flag is on. */
    private fun onAtNextStart(all: Map<String, Any?>, key: String): List<String> = listOf(a, b).filter { all["$it/$key"] == true }

    @Test
    fun a_switch_changed_while_relay_is_off_survives_the_next_start() {
        // Accept files automatically was on for both PCs; turned off while Relay is off (live = null).
        val auto = mapOf<String, Any?>("$a/auto_accept" to true, "$b/auto_accept" to true, "auto_accept" to true)
        val autoOff = withPcSwitch(auto + ("auto_accept" to false), "auto_accept", live = null, stored = stored, on = false)
        assertEquals("auto-accept stays off", emptyList<String>(), onAtNextStart(autoOff, "auto_accept"))
        assertFalse("Settings reads off", allPcsSwitch(pcSwitchFlags(autoOff, "auto_accept", null, stored), false))
        assertFalse("the node reads off", anyPcSwitch(pcSwitchFlags(autoOff, "auto_accept", null, stored), false))

        // Share clipboard was off; turned on while Relay is off.
        val clip = mapOf<String, Any?>("clipboard_sync" to false)
        val clipOn = withPcSwitch(clip + ("clipboard_sync" to true), "clipboard_sync", live = null, stored = stored, on = true)
        assertEquals("clipboard stays on", listOf(a, b), onAtNextStart(clipOn, "clipboard_sync"))
        assertTrue("Settings reads on", allPcsSwitch(pcSwitchFlags(clipOn, "clipboard_sync", null, stored), false))
    }

    @Test
    fun while_relay_runs_the_nodes_list_wins() {
        val c = "c".repeat(64)
        val after = withPcSwitch(emptyMap(), "auto_accept", live = listOf(c), stored = stored, on = true)
        assertEquals(mapOf<String, Any?>("$c/auto_accept" to true), after)
        assertEquals(listOf(true), pcSwitchFlags(after, "auto_accept", listOf(c), stored))
    }

    @Test
    fun with_no_pc_paired_the_global_key_stands() {
        val after = withPcSwitch(mapOf("auto_accept" to false), "auto_accept", live = null, stored = emptySet(), on = false)
        assertEquals(mapOf<String, Any?>("auto_accept" to false), after)
        assertTrue("no flags: the stored value is read", pcSwitchFlags(after, "auto_accept", null, emptySet()).isEmpty())
    }

    /** Prefs is a thin wrapper: its three per-PC switch helpers read the PC list only through these rules. */
    @Test
    fun prefs_reads_and_writes_through_the_stored_list() {
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val text = File(root, "dev/phonebridge/app/Prefs.kt").readText().replace("\r\n", "\n")
        for (fn in listOf("private fun allPc(", "private fun anyPc(", "private fun setForAllPcs(")) {
            val start = text.indexOf(fn)
            assertTrue("$fn is in Prefs.kt", start >= 0)
            val body = text.substring(start, text.indexOf("\n\n", start))
            assertTrue("$fn goes through pcSwitchFlags or withPcSwitch:\n$body", "pcSwitchFlags(" in body || "withPcSwitch(" in body)
            assertTrue("$fn passes the stored list:\n$body", "pairedPcs" in body)
        }
    }
}
