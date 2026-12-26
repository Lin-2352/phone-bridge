package dev.phonebridge.app.surfaces

import android.app.Notification
import android.app.NotificationManager
import dev.phonebridge.app.EventNotes
import dev.phonebridge.app.PbService
import dev.phonebridge.app.PcAsks
import dev.phonebridge.app.notifyCamera
import dev.phonebridge.app.notifySharing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.PbEvent

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class NoticeTextTest {
    /** A long name or sentence is cut on one line: every notice opens to show all of it, and its buttons are words. */
    @Test
    fun every_notice_expands_to_its_full_text_and_names_its_buttons() {
        val svc = Robolectric.buildService(PbService::class.java).get()
        val notes = EventNotes(svc)
        val asks = PcAsks(svc, notes)
        val long = "Quarterly planning notes with a rather long name, second draft.pdf"
        asks.offer(PbEvent.IncomingOffer(1u, "Desk PC", "a", long, 2_400_000u))
        asks.control(PbEvent.ControlRequest(2u, "Desk PC", "a"))
        asks.controlIsOff("Desk PC")
        notifyCamera(svc, "Desk PC")
        notifySharing(svc, "Desk PC")
        val posted = svc.getSystemService(NotificationManager::class.java).activeNotifications.map { it.notification }
        assertEquals(5, posted.size)
        for (n in posted) {
            val title = n.extras.getCharSequence(Notification.EXTRA_TITLE).toString()
            val expanded = n.extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()
            assertTrue(title, expanded != null && expanded.contains(n.extras.getCharSequence(Notification.EXTRA_TEXT).toString()))
            assertTrue(title, n.actions.orEmpty().all { it.title.isNotBlank() })
        }
        val offer = posted.single { it.extras.getCharSequence(Notification.EXTRA_TITLE).toString().contains("wants to send") }
        assertTrue(offer.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString().contains(long))
    }
}
