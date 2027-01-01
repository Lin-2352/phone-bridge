package dev.phonebridge.app

import dev.phonebridge.app.security.GateStep
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.gateOn
import dev.phonebridge.app.security.gateStep
import dev.phonebridge.app.ui.timeline.EntryAction
import dev.phonebridge.app.ui.timeline.HistoryFilter
import dev.phonebridge.app.ui.timeline.entryActions
import dev.phonebridge.app.ui.timeline.historyMatches
import dev.phonebridge.app.ui.timeline.tapHint
import java.io.FileNotFoundException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 7.1: message text is kept sealed for a chosen time, and shown only by the eye or the setting. */
class KeptTextTest {
    private val day = 24L * 3600 * 1000
    private val now = 1_800_000_000_000L
    private val seal = TextSeal { ByteArray(32) { 7 } }

    private fun say(t: String, at: Long = now) = clipTextEntry("PC", t, at = at).copy(said = t)

    private class Disk : TlFile {
        var bytes: ByteArray? = null
        override fun read() = bytes ?: throw FileNotFoundException()
        override fun write(b: ByteArray) { bytes = b }
        override fun delete() { bytes = null }
        override fun setAside() = false
        val text get() = bytes?.decodeToString().orEmpty()
    }

    private inner class Rig(val disk: Disk = Disk(), var keep: KeepText = KeepText.Week) {
        val store = TimelineStore(
            exec = { it.run() }, later = { it.run() }, log = {}, now = { now },
            seal = seal::seal, keep = { keep },
        )
        init { store.start(disk, true) }
    }

    @Test fun a_text_is_written_sealed_and_read_back() {
        val r = Rig()
        r.store.add(say("meet at five"))
        assertFalse("no plain text on disk", r.disk.text.contains("meet"))
        val back = Rig(r.disk).store.entries.value.single()
        assertNull(back.said)
        assertEquals("meet at five", seal.open(back.sealed!!))
        assertNull("another key opens nothing", TextSeal { ByteArray(32) }.open(back.sealed!!))
        assertNull(seal.open("not base64 !"))
    }

    @Test fun until_closed_leaves_the_disk_at_once_and_stays_in_memory() {
        val r = Rig()
        r.store.add(say("meet at five"))
        r.keep = KeepText.Closed
        r.store.keepChanged()
        assertFalse(r.disk.text.contains("\"x\""))
        assertEquals("meet at five", r.store.entries.value.single().said)
    }

    @Test fun a_shorter_choice_deletes_at_once() {
        val r = Rig(keep = KeepText.Forever)
        r.store.add(say("old", now - 10 * day))
        assertTrue(r.disk.text.contains("\"x\""))
        r.keep = KeepText.Week
        r.store.keepChanged()
        val e = r.store.entries.value.single()
        assertNull(e.said)
        assertNull(e.sealed)
        assertFalse(r.disk.text.contains("\"x\""))
    }

    @Test fun a_kept_text_holds_its_entry_until_its_time_is_up() {
        val old = say("x", now - 40 * day)
        assertEquals(1, prune(listOf(old), now, KeepText.Forever).size)
        assertEquals("then 30 days apply", 0, prune(listOf(old), now, KeepText.Month).size)
    }

    @Test fun the_newest_5000_texts_or_8_MB_keep_theirs() {
        val many = prune(List(TEXT_MAX + 2) { say("x", now - it) }, now, KeepText.Forever)
        assertEquals(TEXT_MAX, many.count { it.said != null })
        assertNull("the oldest is let go", many.last().said)
        val big = prune(listOf(say("y".repeat(TEXT_BYTES), now), say("z", now - 1)), now, KeepText.Forever)
        assertEquals(listOf(false, false), big.map { it.said != null })
    }

    @Test fun a_hidden_row_offers_only_the_eye_details_and_delete() {
        val shown = ShownTexts { _, _ -> }
        val e = say("milk and bread")
        val row = shown.screen(e)
        assertNull(row.said)
        assertEquals("Text, 14 characters", summary(row))
        assertEquals(listOf(EntryAction.ShowText, EntryAction.Details, EntryAction.Delete), entryActions(row))
        assertEquals("Press the eye to show this text.", tapHint(row))
        assertFalse("hidden text is not searched", historyMatches(row, HistoryFilter.All, "bread"))
    }

    @Test fun the_eye_shows_for_60_seconds_and_until_Relay_leaves() {
        val timers = mutableListOf<Pair<Long, () -> Unit>>()
        val shown = ShownTexts { ms, f -> timers.add(ms to f) }
        val e = say("milk and bread")
        shown.reveal(e, "milk and bread", shown.leaves)
        assertEquals("milk and bread", shown.screen(e).said)
        assertTrue(historyMatches(shown.screen(e), HistoryFilter.All, "bread"))
        assertEquals("A message has no file to open. Use Copy.", tapHint(shown.screen(e)))
        assertEquals(60_000L, timers.single().first)
        timers.single().second()
        assertNull(shown.screen(e).said)

        shown.reveal(e, "milk and bread", shown.leaves)
        shown.hide()
        assertNull(shown.screen(e).said)

        val asked = shown.leaves
        shown.hide()
        shown.reveal(e, "milk and bread", asked)
        assertNull("opened after Relay left", shown.screen(e).said)
    }

    @Test fun an_old_timer_does_not_cut_a_new_look_short() {
        val timers = mutableListOf<() -> Unit>()
        val shown = ShownTexts { _, f -> timers.add(f) }
        val e = say("a")
        shown.reveal(e, "a", shown.leaves)
        shown.reveal(e, "a", shown.leaves)
        timers.first()()
        assertNotNull(shown.screen(e).said)
    }

    @Test fun with_the_setting_on_texts_are_shown_and_stay() {
        val shown = ShownTexts { _, _ -> }
        shown.showAll(true)
        val e = say("a")
        assertEquals("a", shown.screen(e).said)
        shown.hide()
        assertEquals("a", shown.screen(e).said)
        shown.showAll(false)
        assertNull(shown.screen(e).said)
    }

    @Test fun removing_a_screen_copy_removes_the_stored_entry_and_undo_keeps_its_text() {
        val r = Rig()
        r.store.add(say("meet"))
        val stored = r.store.take(ShownTexts { _, _ -> }.screen(r.store.entries.value.single()))
        assertEquals("meet", stored?.said)
        assertTrue(r.store.entries.value.isEmpty())
    }

    @Test fun the_eye_asks_even_with_the_unlock_gate_off_and_not_without_a_lock() {
        assertEquals(GateStep.Prompt, gateStep(gateOn(Guarded.ShowText, false), available = true, graceOk = false))
        assertEquals(GateStep.ProceedNoGate, gateStep(gateOn(Guarded.ShowText, false), available = false, graceOk = false))
        assertEquals(GateStep.Proceed, gateStep(gateOn(Guarded.AcceptFile, false), available = true, graceOk = false))
    }
}
