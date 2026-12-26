package dev.phonebridge.app

import android.app.NotificationManager
import android.os.Looper
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** "Ring my phone": only for a PC that was allowed, until Stop, and never past a minute. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class RingTest {
    private val app = RuntimeEnvironment.getApplication()
    private val nm = app.getSystemService(NotificationManager::class.java)
    private val pc = "a".repeat(64)
    private var sounding = 0
    private val realSound = Ring.sound

    @Before fun a_silent_speaker() {
        Ring.sound = { sounding++; { sounding-- } }
    }

    @After fun off() {
        Ring.stop(app)
        Ring.sound = realSound
    }

    private fun after(ms: Long) = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))

    @Test fun ring_needs_its_switch_and_stops_by_itself() {
        val ring = Ring.listener(app)
        assertFalse("off until allowed", ring.onRing(pc, "Studio", true))
        assertEquals(0, sounding)
        assertEquals(0, nm.activeNotifications.size)

        Prefs(app).setPcFlag(pc, "ring", true)
        assertTrue(ring.onRing(pc, "Studio", true))
        assertTrue("asked again while ringing", ring.onRing(pc, "Studio", true))
        assertEquals("one sound", 1, sounding)
        val note = nm.activeNotifications.single().notification
        assertEquals("Stop", note.actions.single().title)

        after(59_000)
        assertEquals(1, sounding)
        after(2_000)
        assertEquals("stopped by itself", 0, sounding)
        assertEquals(0, nm.activeNotifications.size)
    }

    @Test fun the_pc_and_the_stop_button_end_it() {
        Prefs(app).setPcFlag(pc, "ring", true)
        val ring = Ring.listener(app)
        ring.onRing(pc, "Studio", true)
        assertTrue(ring.onRing(pc, "Studio", false))
        assertEquals(0, sounding)
        ring.onRing(pc, "Studio", true)
        val stop = nm.activeNotifications.single().notification.actions.single().actionIntent
        TransferReceiver().onReceive(app, shadowOf(stop).savedIntent)
        assertEquals(0, sounding)
        // A stop of the earlier ring must not cut the next one short.
        after(30_000)
        ring.onRing(pc, "Studio", true)
        after(40_000)
        assertEquals(1, sounding)
    }
}
