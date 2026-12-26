package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.net.Uri
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.ui.TransferState
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowSystemClock

/** Many files from one PC are one notice, counted up, not one each. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
// The counts live for the process, which these tests share: each test names its own PC.
class FileNoticesTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.app.Application>()
    private val nm get() = ctx.getSystemService(NotificationManager::class.java)
    private fun titles() = nm.activeNotifications.map { it.notification.extras.getCharSequence(Notification.EXTRA_TITLE).toString() }.sorted()
    private fun send(notes: EventNotes, from: String, i: Int, mime: String = "image/jpeg") =
        notes.file(from, "picture $i.jpg", 1000u, Uri.parse("content://invented/$i"), mime, "Downloads/Relay")

    @Test
    fun ten_files_make_one_notice() {
        val notes = EventNotes(ctx)
        send(notes, "Office PC", 0)
        assertEquals(listOf("Office PC sent picture 0.jpg"), titles())
        for (i in 1..7) send(notes, "Office PC", i)
        assertEquals(listOf("8 photos from Office PC"), titles())
        assertEquals(listOf("Open"), nm.activeNotifications.single().notification.actions.map { it.title.toString() })
        // "Save again" posts through an EventNotes of its own: the count is the phone's, not the object's.
        for (i in 8..9) send(EventNotes(ctx), "Office PC", i, "application/pdf")
        assertEquals(listOf("10 files from Office PC"), titles())
    }

    @Test
    fun each_pc_has_its_own_count_and_a_dismissed_notice_starts_over() {
        val notes = EventNotes(ctx)
        send(notes, "Desk PC", 0)
        send(notes, "Galaxy", 1)
        send(notes, "Desk PC", 2)
        assertEquals(listOf("2 photos from Desk PC", "Galaxy sent picture 1.jpg"), titles())
        nm.cancelAll()
        ShadowSystemClock.advanceBy(Duration.ofSeconds(5))
        send(notes, "Desk PC", 3)
        assertEquals(listOf("Desk PC sent picture 3.jpg"), titles())
    }

    /** An action button does not take its notice away by itself, as a tap on the notice does. */
    @Test
    fun open_takes_the_many_files_notice_away() {
        nm.cancelAll()
        val notes = EventNotes(ctx)
        send(notes, "Pixel 8", 1)
        send(notes, "Pixel 8", 2)
        val open = nm.activeNotifications.single().notification.actions.single().actionIntent
        cancelFilesNote(ctx, org.robolectric.Shadows.shadowOf(open).savedIntent)
        assertEquals(emptyList<String>(), titles())
    }
}
