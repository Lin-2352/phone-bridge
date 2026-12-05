package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A see-through avatar became a black square on the PC: JPEG has no alpha, so it must not be fed one. */
class PictureAlphaTest {
    private val opaqueRed = 0xFFFF0000.toInt()
    private val clear = 0x00000000

    @Test fun an_opaque_picture_has_no_transparency() {
        assertFalse(hasTransparency(intArrayOf(opaqueRed, 0xFF00FF00.toInt())))
        assertFalse(hasTransparency(intArrayOf()))
    }

    @Test fun one_see_through_pixel_is_enough() {
        assertTrue(hasTransparency(intArrayOf(opaqueRed, clear)))
        assertTrue(hasTransparency(intArrayOf(0xFEFF0000.toInt())))
    }

    @Test fun a_clear_pixel_becomes_the_backdrop_not_black() {
        assertEquals(PICTURE_BACKDROP, flattenOver(clear))
        assertEquals(0xFF102030.toInt(), flattenOver(clear, 0xFF102030.toInt()))
    }

    @Test fun an_opaque_pixel_is_unchanged() {
        assertEquals(opaqueRed, flattenOver(opaqueRed))
    }

    @Test fun a_half_clear_pixel_is_halfway_to_the_backdrop() {
        // 50% black over white is mid grey; every result is opaque.
        val got = flattenOver(0x80000000.toInt(), 0xFFFFFFFF.toInt())
        assertEquals(0xFF, got ushr 24)
        val r = (got shr 16) and 0xFF
        assertTrue("r=$r", r in 126..129)
        assertEquals(r, (got shr 8) and 0xFF)
        assertEquals(r, got and 0xFF)
    }
}
