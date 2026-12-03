package dev.phonebridge.app

import android.view.MotionEvent
import android.view.Window
import java.lang.reflect.Proxy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * A Relay dialog or sheet draws in a popup window of its own, so the activity's touch filter never sees its taps:
 * [ObscuredTouchFilter] wraps that window's callback and applies the consent rule ([isObscured]) there.
 */
class ObscuredTouchFilterTest {
    private val calls = mutableListOf<String>()

    /** The window's original callback: records what reaches it and answers false (not handled). */
    private val original = Proxy.newProxyInstance(javaClass.classLoader, arrayOf(Window.Callback::class.java)) { _, m, _ ->
        calls += m.name
        if (m.returnType == Boolean::class.javaPrimitiveType) false else null
    } as Window.Callback

    private fun filter(flags: Int) = ObscuredTouchFilter(original) { flags }

    @Test fun a_partially_obscured_tap_reaches_nothing() {
        assertTrue(filter(MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED).dispatchTouchEvent(null))
        assertEquals(emptyList<String>(), calls)
    }

    @Test fun a_fully_obscured_tap_reaches_nothing() {
        assertTrue(filter(MotionEvent.FLAG_WINDOW_IS_OBSCURED).dispatchTouchEvent(null))
        assertEquals(emptyList<String>(), calls)
    }

    @Test fun a_clean_tap_reaches_the_original_callback() {
        org.junit.Assert.assertFalse("a clean tap is not swallowed", filter(0).dispatchTouchEvent(null))
        assertEquals(listOf("dispatchTouchEvent"), calls)
    }

    @Test fun keys_and_everything_else_pass_through_unchanged() {
        filter(MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED).dispatchKeyEvent(null)
        assertEquals(listOf("dispatchKeyEvent"), calls)
    }
}
