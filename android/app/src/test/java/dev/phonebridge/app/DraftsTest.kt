package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.PbPeer

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class DraftsTest {
    private val app = RuntimeEnvironment.getApplication()

    /** A new process: nothing in memory, what was stored is read back. */
    private fun restart() {
        Drafts.of.clear()
        Drafts.load(app)
    }

    /** A send that failed after the PC was removed wrote its draft back. */
    @Test fun a_removed_pcs_draft_stays_gone() {
        val laptop = PbPeer("b", "Laptop", "f2")
        Prefs(app).knownPcs = listOf(PbPeer("a", "Desk PC", "f1"), laptop)
        Drafts.of.clear()
        Drafts.set(app, "a", "typed")
        // As afterPcRemoved does it.
        Prefs(app).dropAllowancesExcept(listOf("b"))
        Prefs(app).forgetPc("a", listOf(laptop))
        assertEquals("gone from the box", null, Drafts.of["a"])
        Drafts.failed(app, "a", "A")
        assertEquals(null, Drafts.of["a"])
        assertEquals(emptyMap<String, String>(), Prefs(app).drafts())
    }

    @Test fun a_failed_message_is_kept_in_front_of_the_next_one() {
        Prefs(app).knownPcs = listOf(PbPeer("a", "Desk PC", "f1"), PbPeer("b", "Laptop", "f2"))
        Drafts.of.clear()
        Drafts.set(app, "a", "B")
        Drafts.failed(app, "a", "A")
        assertEquals("A\nB", Drafts.of["a"])
        Drafts.failed(app, "b", "A")
        assertEquals("nothing typed: it comes back alone", "A", Drafts.of["b"])
        restart()
        assertEquals("A\nB", Drafts.of["a"])
        Drafts.set(app, "a", "")
        restart()
        assertEquals("an emptied box stays empty", null, Drafts.of["a"])
    }
}
