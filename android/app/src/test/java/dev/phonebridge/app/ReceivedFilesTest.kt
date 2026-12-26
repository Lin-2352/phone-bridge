package dev.phonebridge.app

import android.app.NotificationManager
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.MediaStore
import java.io.File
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
import org.robolectric.shadows.ShadowContentResolver
import uniffi.pb_ffi.PbEvent

private const val AUTHORITY = "test.folders"

/** Folders a PC sends stay folders: under the chosen folder, else under Downloads/Relay. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ReceivedFilesTest {
    private val app = RuntimeEnvironment.getApplication()
    private val nm = app.getSystemService(NotificationManager::class.java)
    private val root = File(app.cacheDir, "chosen")
    private val downloads = ArrayList<String>()

    /** A folder tree on disk behind the calls DocumentsContract makes; a document's id is its path under [root]. */
    private inner class Tree : ContentProvider() {
        override fun onCreate() = true
        private fun at(uri: Uri) = File(root, uri.pathSegments[3].removePrefix("root"))
        private fun id(f: File) = "root" + f.path.removePrefix(root.path).replace(File.separatorChar, '/')

        override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor {
            val dir = at(uri)
            check(dir.isDirectory) { "no such folder" }
            val c = MatrixCursor(arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE))
            dir.listFiles().orEmpty().forEach { c.addRow(arrayOf(id(it), it.name, if (it.isDirectory) Document.MIME_TYPE_DIR else "text/plain")) }
            return c
        }

        override fun call(method: String, arg: String?, extras: Bundle?): Bundle? {
            if (method != "android:createDocument") return null
            @Suppress("DEPRECATION")
            val parent = extras!!.getParcelable<Uri>("uri")!!
            val dir = at(parent)
            check(dir.isDirectory) { "no such folder" }
            val made = File(dir, extras.getString(Document.COLUMN_DISPLAY_NAME)!!)
            if (extras.getString(Document.COLUMN_MIME_TYPE) == Document.MIME_TYPE_DIR) made.mkdir() else made.createNewFile()
            return Bundle().apply { putParcelable("uri", DocumentsContract.buildDocumentUriUsingTree(parent, id(made))) }
        }

        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor =
            ParcelFileDescriptor.open(at(uri), ParcelFileDescriptor.MODE_READ_WRITE)

        override fun getType(uri: Uri): String? = null
        override fun insert(uri: Uri, values: ContentValues?): Uri? = null
        override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
        override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 0
    }

    private inner class Downloads : ContentProvider() {
        override fun onCreate() = true
        override fun insert(uri: Uri, values: ContentValues?): Uri {
            downloads += values!!.getAsString(MediaStore.Downloads.RELATIVE_PATH) + "|" + values.getAsString(MediaStore.Downloads.DISPLAY_NAME)
            return Uri.withAppendedPath(uri, "1")
        }
        override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor? = null
        override fun getType(uri: Uri): String? = null
        override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
        override fun update(uri: Uri, v: ContentValues?, s: String?, a: Array<out String>?) = 1
    }

    @Before fun a_chosen_folder() {
        root.deleteRecursively()
        root.mkdirs()
        ShadowContentResolver.registerProviderInternal(AUTHORITY, Tree().apply { attachInfo(app, android.content.pm.ProviderInfo().apply { authority = AUTHORITY }) })
        ShadowContentResolver.registerProviderInternal(MediaStore.AUTHORITY, Downloads())
        shadowOf(app.contentResolver).registerOutputStreamSupplier(Uri.withAppendedPath(MediaStore.Downloads.EXTERNAL_CONTENT_URI, "1")) {
            java.io.ByteArrayOutputStream()
        }
        val tree = DocumentsContract.buildTreeDocumentUri(AUTHORITY, "root")
        app.contentResolver.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        Prefs(app).saveTree = tree
    }

    private fun received(name: String, folder: String, under: String = folder): PbEvent.FileReceived {
        val f = File(app.filesDir, "incoming/$under/$name").apply { parentFile!!.mkdirs(); writeText(name) }
        return PbEvent.FileReceived("Studio", "pc", f.path, name, name.length.toULong(), folder)
    }

    private fun save(e: PbEvent.FileReceived) = ReceivedFiles(app, EventNotes(app)).save(e)

    @Test fun files_of_a_batch_keep_their_folders_under_the_chosen_folder() {
        val first = received("a.txt", "Trip/Day 1")
        save(first)
        save(received("b.txt", "Trip"))
        save(received("c.txt", "Trip/Day 1"))
        assertEquals("a.txt", File(root, "Trip/Day 1/a.txt").readText())
        assertEquals("b.txt", File(root, "Trip/b.txt").readText())
        assertEquals("c.txt", File(root, "Trip/Day 1/c.txt").readText())
        assertEquals(listOf("Trip"), root.list()!!.toList())
        assertFalse(File(first.path).exists())
        assertTrue(downloads.isEmpty())
    }

    @Test fun a_folder_deleted_in_between_is_made_again() {
        save(received("a.txt", "Trip/Day 1"))
        File(root, "Trip").deleteRecursively()
        save(received("b.txt", "Trip/Day 1"))
        assertEquals("b.txt", File(root, "Trip/Day 1/b.txt").readText())
        assertTrue(downloads.isEmpty())
    }

    @Test fun with_the_chosen_folder_deleted_the_folders_are_kept_under_downloads() {
        save(received("a.txt", "Trip"))
        root.deleteRecursively()
        val e = received("b.txt", "Trip")
        save(e)
        assertEquals(listOf("Download/Relay/Trip|b.txt"), downloads)
        assertFalse(File(e.path).exists())
    }

    @Test fun a_save_tried_again_finds_the_folder_from_where_the_file_lies() {
        save(received("a.txt", folder = "", under = "Trip"))
        assertEquals("a.txt", File(root, "Trip/a.txt").readText())
    }

    @Test fun the_question_about_a_batch_shows_how_many_files_and_how_large() {
        EventNotes(app).offer(PbEvent.IncomingOffer(1u, "Studio", "pc", "a.txt", 5u, 12u, 48_000_000u, "Trip"))
        val x = nm.activeNotifications.single().notification.extras
        assertEquals("Studio wants to send 12 files", x.getCharSequence("android.title").toString())
        assertEquals("${sizeText(48_000_000)}. Swipe down for Accept or Decline", x.getCharSequence("android.text").toString())
    }

    @Test fun a_folder_to_send_is_walked_with_its_subfolders() {
        File(root, "Trip/Day 1").mkdirs()
        File(root, "Trip/a.txt").writeText("a")
        File(root, "Trip/Day 1/b.txt").writeText("b")
        val tree = Prefs(app).saveTree!!
        val found = filesUnder(app.contentResolver, tree, max = 10, top = "Chosen")
        assertEquals(listOf("Chosen/Trip", "Chosen/Trip/Day 1"), found.map { it.second }.sorted())
        assertEquals("no more than asked for", 1, filesUnder(app.contentResolver, tree, max = 1, top = "Chosen").size)
    }

    @Test fun a_folder_that_differs_only_in_capitals_is_the_same_one() {
        File(root, "Trip").mkdirs()
        save(received("a.txt", "trip"))
        assertEquals(listOf("Trip"), root.list()!!.toList())
        assertTrue(File(root, "Trip/a.txt").exists())
    }
}
