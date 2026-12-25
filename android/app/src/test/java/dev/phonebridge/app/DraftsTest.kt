package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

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

    @Test fun a_failed_message_is_kept_in_front_of_the_next_one() {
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
