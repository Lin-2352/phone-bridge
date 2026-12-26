package dev.phonebridge.app

import dev.phonebridge.app.ui.shareDialogModel
import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.pb_ffi.PbPeer

class ShareSheetTest {
    private val pcs = listOf(PbPeer("a", "Desk PC", "f1"), PbPeer("b", "Laptop", "f2"))

    @Test fun a_pc_that_cannot_be_reached_says_so_in_the_sheet_and_in_the_list() {
        val away = shareDialogModel(pcs, "a", emptyMap(), live = setOf("b"))
        assertEquals("Not connected", away.note)
        assertEquals(mapOf("a" to "Not connected", "b" to "Connected"), away.rows.associate { it.id to it.status })
        assertEquals(null, shareDialogModel(pcs, "b", emptyMap(), live = setOf("b")).note)
    }

    @Test fun the_sheet_shows_a_few_small_pictures() {
        val shared = listOf("1" to "image/png", "2" to "text/plain", "3" to "video/mp4", "4" to "image/jpeg", "5" to "image/jpeg", "6" to "image/jpeg")
        assertEquals(listOf("1", "3", "4", "5"), sharePictures(shared))
    }
}
