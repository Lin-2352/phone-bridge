package dev.phonebridge.app

import android.app.NotificationManager
import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.provider.MediaStore
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowContentResolver
import uniffi.pb_ffi.PbEvent

/** A file that arrived but could not be saved offers its save again; an old process's questions go. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ReceivedAgainTest {
    private val app = RuntimeEnvironment.getApplication()
    private val nm = app.getSystemService(NotificationManager::class.java)

    /** Storage that takes nothing. */
    private class NoStorage : ContentProvider() {
        override fun onCreate() = true
        override fun insert(uri: Uri, values: ContentValues?): Uri? = null
        override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor? = null
        override fun getType(uri: Uri): String? = null
        override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
        override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 0
    }

    private fun received(): PbEvent.FileReceived {
        val f = File(app.filesDir, "report.pdf").apply { writeText("hello") }
        return PbEvent.FileReceived("Studio", "pc", f.path, f.name, 5uL)
    }

    @Test fun a_failed_save_can_be_tried_again() {
        val e = received()
        ShadowContentResolver.registerProviderInternal(MediaStore.AUTHORITY, NoStorage())
        ReceivedFiles(app, EventNotes(app)).save(e)
        assertTrue("never lost", File(e.path).exists())
        val n = nm.activeNotifications.single().notification
        assertEquals("Save again", n.actions.single().title)
        nm.cancelAll()
        shadowOf(n.actions.single().actionIntent).savedIntent.let { TransferReceiver().onReceive(app, it) }
        val end = System.currentTimeMillis() + 5_000
        while (nm.activeNotifications.isEmpty() && System.currentTimeMillis() < end) Thread.sleep(20)
        assertEquals("failed again: it says so again", "Save again", nm.activeNotifications.single().notification.actions.single().title)
        assertTrue(File(e.path).exists())
    }

    /** Storage that works. */
    private class Storage : ContentProvider() {
        override fun onCreate() = true
        override fun insert(uri: Uri, values: ContentValues?): Uri = Uri.withAppendedPath(uri, "1")
        override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor? = null
        override fun getType(uri: Uri): String? = null
        override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
        override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 1
    }

    @Test fun an_unsaved_file_has_one_notice_and_it_goes_once_the_file_is_saved() {
        val e = received()
        val files = ReceivedFiles(app, EventNotes(app))
        ShadowContentResolver.registerProviderInternal(MediaStore.AUTHORITY, NoStorage())
        files.saveAgain(e)
        files.saveAgain(e)
        assertEquals("one notice for one file", 1, nm.activeNotifications.size)
        ShadowContentResolver.registerProviderInternal(MediaStore.AUTHORITY, Storage())
        shadowOf(app.contentResolver).registerOutputStreamSupplier(Uri.withAppendedPath(MediaStore.Downloads.EXTERNAL_CONTENT_URI, "1")) {
            java.io.ByteArrayOutputStream()
        }
        files.saveAgain(e)
        assertFalse("saved", File(e.path).exists())
        assertFalse(
            "no notice still says it could not be saved",
            nm.activeNotifications.any { it.notification.actions?.any { a -> a.title == "Save again" } == true },
        )
    }

    @Test fun the_way_to_an_unsaved_file_outlives_the_timer_of_plain_messages() {
        Prefs(app).noteTimeoutOn = true
        EventNotes(app).simple("Paired with Studio", "Ready")
        assertTrue(nm.activeNotifications.single().notification.timeoutAfter > 0)
        nm.cancelAll()
        EventNotes(app).unsaved(received(), "Couldn't save report.pdf", "")
        assertEquals(0L, nm.activeNotifications.single().notification.timeoutAfter)
    }

    @Test fun a_file_another_save_took_is_not_reported_lost() {
        val e = received()
        File(e.path).delete()
        ReceivedFiles(app, EventNotes(app)).save(e)
        assertEquals(0, nm.activeNotifications.size)
    }

    @Test fun a_new_service_drops_offers_nobody_can_answer_and_keeps_the_rest() {
        val notes = EventNotes(app)
        notes.offer(PbEvent.IncomingOffer(7uL, "Studio", "pc", "report.pdf", 5uL))
        notes.simple("Paired with Studio", "Ready")
        // A new process counts from the start again: it must not write over what is still shown.
        EventNotes(app).simple("Clipboard", "Sent")
        assertEquals(3, nm.activeNotifications.size)
        clearStaleSharing(app)
        assertFalse(nm.activeNotifications.any { it.notification.actions?.any { a -> a.title == "Accept" } == true })
        assertEquals(2, nm.activeNotifications.size)
    }
}
