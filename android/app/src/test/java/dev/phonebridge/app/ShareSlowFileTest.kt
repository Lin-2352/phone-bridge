package dev.phonebridge.app

import android.app.Application
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.time.Duration
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.shadows.ShadowToast
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** A provider that hands the file over only when the test says so, like a picture that is still being fetched. */
class SlowFiles : ContentProvider() {
    companion object {
        @Volatile var gate = CountDownLatch(1)
    }

    override fun onCreate() = true
    override fun getType(uri: Uri) = "image/jpeg"
    override fun query(uri: Uri, p: Array<out String>?, s: String?, a: Array<out String>?, o: String?): Cursor =
        MatrixCursor(arrayOf(OpenableColumns.DISPLAY_NAME)).apply { addRow(arrayOf("photo.jpg")) }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        gate.await(20, TimeUnit.SECONDS)
        val file = File.createTempFile("slow", ".jpg", context!!.cacheDir).apply { writeText("x") }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, s: String?, a: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, s: String?, a: Array<out String>?) = 0
}

/** A shared file that takes long to open: the sheet says so, Cancel works, and leaving never loses it in silence. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ShareSlowFileTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val waiting = "Sending when the file is open"

    @Before
    fun paired_with_a_slow_provider() {
        SlowFiles.gate = CountDownLatch(1)
        Robolectric.setupContentProvider(SlowFiles::class.java, "slow.files")
        shadowOf(app).grantPermissions(android.Manifest.permission.HIDE_OVERLAY_WINDOWS)
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("aa".repeat(32), "Studio PC", "4f2a 91c0"))
            override fun peerChanged(peerId: String) = false
        }
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        Bridge.pcsChanged(app)
        ShadowToast.reset()
    }

    @After
    fun forget() {
        SlowFiles.gate.countDown()
        Bridge.node = null
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.pcsChanged(app)
    }

    private fun share() = Robolectric.buildActivity(
        ShareActivity::class.java,
        Intent(app, ShareActivity::class.java).setAction(Intent.ACTION_SEND).setType("image/jpeg")
            .putExtra(Intent.EXTRA_STREAM, Uri.parse("content://slow.files/1")),
    ).setup()

    private fun settle(ms: Long = 100) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))
        compose.mainClock.advanceTimeBy(ms)
        shadowOf(Looper.getMainLooper()).idle()
    }

    // Nothing has set a window's content yet: not there, not an error.
    private fun shows(text: String) = runCatching { compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)

    private fun await(what: String, there: () -> Boolean) {
        repeat(80) { if (there()) return; Thread.sleep(25); settle() }
        throw AssertionError("never happened: $what")
    }

    @Test
    fun after_send_the_sheet_says_it_waits_for_the_file_and_cancel_still_works() {
        val sheet = share()
        await("the question") { shows("Send") }
        compose.onNodeWithText("Send").performClick()
        await("the waiting line") { shows(waiting) }
        assertFalse("no second Send while it waits", shows("Send"))
        compose.onNodeWithText("Cancel").performClick()
        await("closing") { sheet.get().isFinishing }
        SlowFiles.gate.countDown()
        Thread.sleep(200)
        settle()
        assertFalse(ShadowToast.getTextOfLatestToast()?.startsWith("Sending to") == true)
    }

    @Test
    fun without_the_question_the_sheet_still_shows_while_the_file_opens() {
        Prefs(app).sendWithoutConfirm = true
        val sheet = share()
        await("the waiting line") { shows(waiting) }
        compose.onNodeWithText("Cancel").performClick()
        await("closing") { sheet.get().isFinishing }
    }

    @Test
    fun leaving_before_the_file_is_open_says_it_was_not_sent() {
        val sheet = share()
        await("the question") { shows("Send") }
        compose.onNodeWithText("Send").performClick()
        settle()
        // What a window with noHistory gets when the person goes elsewhere.
        sheet.pause().stop().destroy()
        settle()
        assertTrue(
            "no word about the unsent file: ${ShadowToast.getTextOfLatestToast()}",
            ShadowToast.getTextOfLatestToast()?.startsWith("Not sent") == true,
        )
    }

    /** P2: a share that has to start Relay first says so at once, and can be called off. */
    @Test
    fun while_relay_starts_the_sheet_says_so_and_cancel_closes() {
        Bridge.node = null
        val sheet = share()
        await("the starting sheet") { shows("Starting Relay…") }
        compose.onNodeWithText("Cancel").performClick()
        await("closing") { sheet.get().isFinishing }
    }

    /** P2: the PC list's own window too, and it does not close without a word when Relay never comes up. */
    @Test
    fun the_pc_choice_says_relay_is_starting_and_why_it_gave_up() {
        Bridge.node = null
        val sheet = Robolectric.buildActivity(ChoosePcActivity::class.java).setup()
        await("the starting sheet") { shows("Starting Relay…") }
        repeat(110) { settle() }
        assertTrue(sheet.get().isFinishing)
        assertEquals("Relay couldn't start. Try again", ShadowToast.getTextOfLatestToast())
    }
}
