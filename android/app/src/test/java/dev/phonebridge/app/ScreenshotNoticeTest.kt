package dev.phonebridge.app

import android.Manifest
import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** A gallery with the rows a test sets; its files cannot be opened. */
class FakeGallery : ContentProvider() {
    companion object {
        var rows = listOf<Array<Any?>>()
        val selections = mutableListOf<String?>()
    }
    override fun onCreate() = true
    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, args: Array<out String>?, sort: String?): Cursor {
        selections += selection
        return MatrixCursor(projection!!).also { c -> rows.forEach { c.addRow(it) } }
    }
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor = throw java.io.FileNotFoundException("not here")
    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, args: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?) = 0
}

/** A screenshot that was not sent is said so, with a way to try again, and the gallery is read only for what is new. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ScreenshotNoticeTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    @Before
    fun a_gallery() {
        shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        Robolectric.buildContentProvider(FakeGallery::class.java).create(MediaStore.AUTHORITY)
        FakeGallery.rows = emptyList()
        FakeGallery.selections.clear()
    }

    private fun shot(id: Long, size: Long) {
        FakeGallery.rows = listOf(arrayOf<Any?>(id, "Pictures/Screenshots/", "Screenshot_$id.png", System.currentTimeMillis() / 1000, 0, size))
    }

    private fun title(n: Notification) = n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()

    private fun notice(): Notification {
        repeat(80) {
            shadowOf(Looper.getMainLooper()).idle()
            shadowOf(app.getSystemService(NotificationManager::class.java)).allNotifications
                .firstOrNull { title(it) == "Screenshot not sent" }?.let { return it }
            Thread.sleep(25)
        }
        throw AssertionError("no notice")
    }

    @Test
    fun one_that_could_not_be_sent_offers_to_try_again() {
        shot(11, 100)
        ScreenshotWatcher.check(app)
        assertEquals(listOf("Retry"), notice().actions.orEmpty().map { it.title.toString() })
    }

    @Test
    fun one_too_large_to_send_says_so_and_offers_nothing() {
        shot(12, MAX_IMAGE_BYTES + 1)
        ScreenshotWatcher.check(app)
        val n = notice()
        assertEquals(imageSendNotice("too large"), n.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString())
        assertTrue(n.actions.orEmpty().isEmpty())
    }

    @Test
    fun only_new_pictures_are_read() {
        ScreenshotWatcher.check(app)
        val selection = FakeGallery.selections.single().orEmpty()
        assertTrue(selection, MediaStore.Images.Media.DATE_ADDED in selection && ">=" in selection)
    }
}
