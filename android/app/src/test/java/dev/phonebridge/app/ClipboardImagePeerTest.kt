package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ClipboardImagePeerTest {
    @Test
    fun a_requested_picture_targets_the_pc_that_asked_not_the_saved_default() {
        assertEquals("requesting-pc", clipboardImagePeerId("requesting-pc", "default-pc"))
    }

    @Test
    fun a_manual_picture_still_uses_the_default_pc() {
        assertEquals("default-pc", clipboardImagePeerId(null, "default-pc"))
        assertNull(clipboardImagePeerId(null, null))
    }

    @Test
    fun an_explicit_request_without_a_default_still_targets_its_requester() {
        assertEquals("requesting-pc", clipboardImagePeerId("requesting-pc", null))
    }

    @Test
    fun a_picture_never_goes_to_a_pc_whose_clipboard_is_off() {
        // [allowed] is the list copied text goes to (each PC's own Share clipboard switch).
        assertEquals(listOf("desk"), pictureTargets(listOf("default-pc", "desk", "laptop"), allowed = listOf("desk")))
        assertEquals(listOf("desk", "laptop"), pictureTargets(listOf("default-pc", "desk", "laptop"), allowed = listOf("laptop", "desk")))
        assertEquals(emptyList<String>(), pictureTargets(listOf("default-pc"), allowed = emptyList()))
        // A PC that was away is the reason to try again; otherwise the first reason stands.
        val away = PictureSendFailure("Couldn't reach your PC to send the picture", PictureFailure.NoLink)
        val refused = PictureSendFailure("Your PC didn't take the picture", PictureFailure.Refused)
        assertEquals(away, pushFailure(listOf(refused, away)))
        assertEquals(refused, pushFailure(listOf(refused)))
        assertNull(pushFailure(emptyList()))
    }
}
