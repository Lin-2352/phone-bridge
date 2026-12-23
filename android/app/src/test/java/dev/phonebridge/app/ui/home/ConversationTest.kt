package dev.phonebridge.app.ui.home

import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.headline
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConversationTest {
    private fun entry(at: Long, dir: TlDir = TlDir.ToPc, name: String? = "a.jpg", kind: TlKind = TlKind.File, size: Long? = 2_100_000) =
        TlEntry(kind, dir, "Studio PC", at, name, size)

    /** Files sent together say their time once, under the last of them. */
    @Test
    fun a_group_says_its_time_once() {
        val first = entry(0)
        assertFalse(endsRun(first, newer = entry(60_000)))
        assertTrue("the newest", endsRun(first, newer = null))
        assertTrue("the other side answers", endsRun(first, newer = entry(60_000, TlDir.ToPhone)))
        assertTrue("later", endsRun(first, newer = entry(6 * 60_000)))
    }

    @Test
    fun a_message_leads_with_the_name() {
        assertEquals("a.jpg" to "2.1 MB", headline(entry(0)))
        // A comma in a name is part of the name.
        assertEquals("Trip, day 2.jpg" to "2.1 MB", headline(entry(0, name = "Trip, day 2.jpg")))
        assertEquals("a.jpg" to null, headline(entry(0, size = null)))
        assertEquals("Text", headline(entry(0, kind = TlKind.ClipText).copy(chars = 14)).first)
    }

    /** While the link is down nothing is shared: a row must not say it is. */
    @Test
    fun a_share_that_lost_its_link_says_so() {
        val live = LiveSession(SessionKind.Screen, "Studio PC", waiting = false) {}
        assertEquals("Sharing your screen with Studio PC", live.title)
        val lost = LiveSession(SessionKind.Screen, "Studio PC", waiting = true) {}
        assertEquals("Reconnecting to Studio PC…", lost.title)
        assertTrue(lost.body, "screen" in lost.body)
        assertEquals("Reconnecting to Studio PC…", LiveSession(SessionKind.Camera, "Studio PC", waiting = true) {}.title)
    }
}
