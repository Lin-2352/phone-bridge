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

    private fun filter(flags: Int) = ObscuredTouchFilter(original, flagsOf = { flags })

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

    /** A covered gesture, its events' actions in order, on an Android 10-11 phone, starting on a [kind] button. */
    private fun coveredGesture(kind: TapKind, sdk: Int, vararg actions: Int): List<Boolean> {
        val queue = ArrayDeque(actions.toList())
        var action = 0
        val f = ObscuredTouchFilter(
            original,
            flagsOf = { MotionEvent.FLAG_WINDOW_IS_OBSCURED },
            sdk = sdk,
            kindAt = { kind },
            actionOf = { action },
        )
        return actions.map { action = queue.removeFirst(); f.dispatchTouchEvent(null) }
    }

    @Test fun a_covered_tap_on_a_safe_button_reaches_it_before_android_12() {
        coveredGesture(TapKind.Safe, 30, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE, MotionEvent.ACTION_UP)
        assertEquals(List(3) { "dispatchTouchEvent" }, calls)
    }

    @Test fun a_covered_tap_on_a_grant_button_reaches_nothing_before_android_12() {
        coveredGesture(TapKind.Grant, 30, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)
        assertEquals(emptyList<String>(), calls)
    }

    @Test fun a_covered_tap_on_a_safe_button_reaches_nothing_from_android_12() {
        coveredGesture(TapKind.Safe, 31, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)
        assertEquals(emptyList<String>(), calls)
    }

    /** One finger on Cancel, a second on Send: from the second finger on, nothing covered goes through. */
    @Test fun a_second_finger_ends_the_covered_pass() {
        coveredGesture(TapKind.Safe, 30, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP)
        assertEquals(listOf("dispatchTouchEvent"), calls)
    }

    @Test fun keys_and_everything_else_pass_through_unchanged() {
        filter(MotionEvent.FLAG_WINDOW_IS_PARTIALLY_OBSCURED).dispatchKeyEvent(null)
        assertEquals(listOf("dispatchKeyEvent"), calls)
    }
}
