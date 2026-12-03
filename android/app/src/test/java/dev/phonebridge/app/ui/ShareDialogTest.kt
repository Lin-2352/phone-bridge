package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.pb_ffi.PbPeer

/** The share target's "Send to <PC>?" dialog and its PC list (finding AND-2). */
class ShareDialogTest {
    private fun peer(id: String, name: String) = PbPeer(id, name, "ABCD1234")
    private val alpha = peer("a", "Alpha")
    private val bravo = peer("b", "Bravo")
    private val charlie = peer("c", "charlie")
    private fun names(vararg ps: PbPeer) = ps.associate { it.id to it.name }

    @Test fun the_share_dialog_offers_change_pc_only_with_two_pcs() {
        assertFalse(shareDialogModel(emptyList(), null, emptyMap()).canChangePc)
        val one = shareDialogModel(listOf(alpha), "a", names(alpha))
        assertFalse(one.canChangePc)
        assertEquals("Send to Alpha?", one.title)
        assertTrue(shareDialogModel(listOf(alpha, bravo), "a", names(alpha, bravo)).canChangePc)
    }

    @Test fun a_removed_pc_falls_back_to_the_default() {
        val m = shareDialogModel(listOf(alpha, bravo), "gone", names(alpha, bravo), defaultId = "b")
        assertEquals("Send to Bravo?", m.title)
        assertEquals("b", m.targetId)
        assertFalse(m.rows.any { it.id == "gone" })
    }

    @Test fun no_pc_known_yet_asks_about_your_pc() {
        val m = shareDialogModel(emptyList(), "a", emptyMap())
        assertEquals("Send to your PC?", m.title)
        assertNull(m.targetId)
        assertTrue(m.rows.isEmpty())
    }

    @Test fun the_title_uses_the_nickname() {
        val m = shareDialogModel(listOf(alpha, bravo), "b", mapOf("a" to "Alpha", "b" to "Desk"))
        assertEquals("Send to Desk?", m.title)
        assertEquals("Desk", m.rows.first().label)
    }

    @Test fun the_rows_follow_the_send_order_and_mark_the_saved_default() {
        // As devices.sendTarget orders them: the chosen PC first, then by name ignoring case.
        val m = shareDialogModel(listOf(charlie, alpha, bravo), "b", names(alpha, bravo, charlie), defaultId = "a")
        assertEquals(listOf("b", "a", "c"), m.rows.map { it.id })
        assertEquals(listOf("a"), m.rows.filter { it.isDefault }.map { it.id })
    }

    @Test fun a_row_says_connected_or_when_it_was_last_seen() {
        val m = shareDialogModel(
            listOf(alpha, bravo, charlie), "a", names(alpha, bravo, charlie),
            live = setOf("a"), lastSeen = mapOf("b" to 0L, "c" to 1_000L), nowMs = 1_000L + 5 * 60_000L,
        )
        assertEquals(listOf("Connected", "Not seen yet", "Last seen 5 min ago"), m.rows.map { it.status })
    }
}
