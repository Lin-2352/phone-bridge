package dev.phonebridge.app

import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import android.net.Uri
import android.os.ParcelFileDescriptor
import dev.phonebridge.app.ui.TransferState
import dev.phonebridge.app.ui.Transfers
import dev.phonebridge.app.ui.transferRow
import java.io.File
import kotlinx.coroutines.runBlocking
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
import uniffi.pb_ffi.FileOpener
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbBatch
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** A batch of files to a PC that takes, declines or never answers: what the list and the one notification say. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class OutgoingShareTest {
    private val app = RuntimeEnvironment.getApplication() as Application
    private val nm = shadowOf(app.getSystemService(NotificationManager::class.java))
    private val pc = PbPeer("pc", "Studio", "f1")
    private val asked = ArrayList<String>()
    private val tokens = ArrayList<List<Byte>>()

    /** Whether the node can cancel the file yet, what it cancelled, and what happens just before it can. */
    private var known = false
    private val stopped = ArrayList<Long>()
    private var beforeKnown: () -> Unit = {}

    /** What the PC does with a file, by name; null: it arrives. */
    private var answer: (String) -> String? = { null }

    /** The place in a batch each file was offered with, and whether the PC knows batches. */
    private val batches = ArrayList<PbBatch?>()
    private var knowsBatches = false

    private val node = object : PbNode(NoHandle) {
        override fun peers() = listOf(pc)
        override fun peerSupports(peerId: String, capability: String) = knowsBatches
        override suspend fun sendFileInBatch(transfer: ULong, peerId: String, opener: FileOpener, name: String, size: ULong, mime: String, token: ByteArray, batch: PbBatch?, modified: Long) {
            batches += batch
            sendFileResumable(transfer, peerId, opener, name, size, mime, token)
        }
        override fun cancelTransfer(transfer: ULong, incoming: Boolean) { if (known) stopped += transfer.toLong() }
        override fun cancelTransfers(incoming: Boolean) {}
        override fun pauseTransfer(transfer: ULong) { if (known) stopped += transfer.toLong() }
        override suspend fun sendFileResumable(transfer: ULong, peerId: String, opener: FileOpener, name: String, size: ULong, mime: String, token: ByteArray) {
            asked += name
            tokens += token.toList()
            stopped -= transfer.toLong()
            beforeKnown()
            known = true
            opener.open()
            // Raw descriptors do not exist on the desktop: opening the file again is checked on the phone.
            val why = answer(name)
            known = false
            if (transfer.toLong() in stopped) throw PbException.Failed("transfer cancelled")
            why?.let { throw PbException.Failed(it) }
        }
    }

    @Before fun a_running_relay() {
        Transfers.items.clear()
        Bridge.node = node
        Prefs(app).enabled = true
    }

    @After fun off() {
        OutgoingShare.forgetAll()
        File(app.noBackupFilesDir, "paused").deleteRecursively()
        Bridge.node = null
        Transfers.items.clear()
    }

    private fun file(name: String) =
        File(app.cacheDir, name).apply { writeText("x") }.let { OutgoingShare.Out(name, 1, "", ParcelFileDescriptor.open(it, ParcelFileDescriptor.MODE_READ_ONLY)) }

    private fun send(vararg names: String) = names.map(::file).also { runBlocking { OutgoingShare.send(app, node, pc, it) } }
    private fun states() = Transfers.items.toList().map { it.state }
    private fun note() = nm.allNotifications.singleOrNull()
    private fun Notification.said() = extras.getCharSequence(Notification.EXTRA_TITLE).toString() to extras.getCharSequence(Notification.EXTRA_TEXT).toString()

    @Test fun a_batch_that_arrives_says_nothing_more() {
        send("a", "b")
        assertEquals(listOf(TransferState.Done, TransferState.Done), states())
        assertEquals(null, note())
    }

    @Test fun one_message_for_the_whole_batch_and_its_retry_sends_every_failed_file() {
        answer = { if (it == "b") null else "the other device declined" }
        send("a", "b", "c", "d", "e", "f", "g")
        assertEquals("Couldn't send 6 of 7 files" to "Studio declined it", note()!!.said())
        answer = { null }
        asked.clear()
        val first = tokens.toList()
        tokens.clear()
        val retry = shadowOf(note()!!.actions.single().actionIntent).savedIntent
        TransferReceiver().onReceive(app, retry)
        waitFor { states().all { it == TransferState.Done } }
        assertEquals(listOf("a", "c", "d", "e", "f", "g"), asked)
        assertEquals("the PC knows each file again and takes only the rest", first.filterIndexed { i, _ -> i != 1 }, tokens)
        assertEquals("each goes on in its own row", 7, Transfers.items.size)
        assertEquals(null, note())
    }

    @Test fun a_pc_that_is_away_is_not_asked_for_every_file() {
        answer = { "could not be reached" }
        send("a", "b", "c")
        assertEquals(listOf("a"), asked)
        assertEquals(List(3) { TransferState.Failed }, states())
        assertTrue(Bridge.attemptFailed.value)
    }

    @Test fun a_declined_file_is_no_reason_to_call_the_pc_away() {
        Bridge.attemptFailed.value = false
        answer = { "the other device declined" }
        send("a")
        assertFalse(Bridge.attemptFailed.value)
        assertEquals("Studio declined it", transferRow(Transfers.items.single(), 0).status)
    }

    @Test fun a_file_cancelled_on_its_row_before_its_turn_is_never_offered() {
        val files = listOf("a", "b").map(::file)
        answer = {
            if (it == "a") {
                OutgoingShare.cancel(files[1].id)
                assertEquals("its row says so at once", TransferState.Cancelled, Transfers.items[1].state)
            }
            null
        }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals(listOf("a"), asked)
        assertEquals(listOf(TransferState.Done, TransferState.Cancelled), states())
        assertTrue(Transfers.items[1].retry)
        assertEquals("the row says it already", null, note())
    }

    @Test fun a_waiting_file_that_was_cancelled_can_go_again_while_the_batch_runs() {
        val files = listOf("a", "b").map(::file)
        answer = {
            if (it == "a") {
                OutgoingShare.cancel(files[1].id)
                OutgoingShare.retry(app, longArrayOf(files[1].id))
                waitFor { states()[1] == TransferState.Done }
            }
            null
        }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals("sent once", listOf("a", "b"), asked)
        assertEquals(List(2) { TransferState.Done }, states())
        assertEquals(null, note())
    }

    @Test fun a_cancel_in_the_moment_a_file_starts_still_stops_it() {
        val f = file("a")
        beforeKnown = { OutgoingShare.cancel(f.id) }
        runBlocking { OutgoingShare.send(app, node, pc, listOf(f)) }
        assertEquals(listOf(TransferState.Cancelled), states())
    }

    @Test fun retry_and_save_again_keep_their_own_jobs() {
        answer = { "the other device declined" }
        send("a")
        val retry = note()!!.actions.single().actionIntent
        // Enough of the other kind to meet every number a failed send can have.
        repeat(40) { EventNotes(app).unsaved(uniffi.pb_ffi.PbEvent.FileReceived("Studio", "pc", "/x", "x", 1uL), "Couldn't save x", "") }
        assertEquals("retry", shadowOf(retry).savedIntent.getStringExtra("do"))
    }

    @Test fun cancel_on_a_notice_nobody_stands_behind_takes_it_away() {
        nm.let { app.getSystemService(NotificationManager::class.java).notify(PROGRESS_OUT_ID, Notification.Builder(app, "x").build()) }
        TransferReceiver().onReceive(app, Intent().putExtra("do", "cancel"))
        assertEquals(null, note())
    }

    @Test fun cancel_on_the_notification_ends_the_batch_and_offers_it_again() {
        answer = { OutgoingShare.cancelAll(); "transfer cancelled" }
        send("a", "b", "c")
        assertEquals(listOf("a"), asked)
        assertEquals("Sending cancelled" to "3 of 3 files were not sent to Studio", note()!!.said())
    }

    @Test fun a_retry_with_relay_off_keeps_the_file() {
        answer = { "could not be reached" }
        val id = send("a").single().id
        Prefs(app).enabled = false
        OutgoingShare.retry(app, longArrayOf(id))
        Prefs(app).enabled = true
        answer = { null }
        OutgoingShare.retry(app, longArrayOf(id))
        waitFor { states() == listOf(TransferState.Done) }
    }

    @Test fun a_stream_without_a_length_becomes_a_file_with_its_real_size() {
        val source = File(app.filesDir, "made-on-the-fly").apply { writeBytes(ByteArray(70_000)) }
        val whole = wholeCopy(ParcelFileDescriptor.open(source, ParcelFileDescriptor.MODE_READ_ONLY), app.cacheDir)
        assertEquals(70_000L, whole.statSize)
        whole.close()
        fun copy(max: Long = 1L shl 30, wanted: () -> Boolean = { true }) =
            runCatching { wholeCopy(ParcelFileDescriptor.open(source, ParcelFileDescriptor.MODE_READ_ONLY), app.cacheDir, max, wanted) }
        val before = app.cacheDir.list()!!.size
        assertTrue("one that never ends", copy(max = 69_999).isFailure)
        assertTrue("one nobody waits for", copy { false }.isFailure)
        assertEquals("nothing stays behind", before, app.cacheDir.list()!!.size)
    }

    @Test fun only_relays_own_picker_may_send_from_the_save_folder() {
        val tree = "content://com.android.externalstorage.documents/tree/primary%3ADownload%2FRelay"
        val inside = Uri.parse("content://com.android.externalstorage.documents/document/primary%3ADownload%2FRelay%2Fa.jpg")
        assertFalse(mayShare(inside, own = false, "dev.phonebridge.app", listOf(tree)))
        assertTrue(mayShare(inside, own = true, "dev.phonebridge.app", listOf(tree)))
        assertFalse(mayShare(Uri.parse("content://dev.phonebridge.app.files/x"), own = true, "dev.phonebridge.app", emptyList()))
        assertFalse(mayShare(Uri.parse("file:///data/x"), own = true, "dev.phonebridge.app", emptyList()))
        val screen = org.robolectric.Robolectric.buildActivity(android.app.Activity::class.java).get()
        dev.phonebridge.app.widget.sendPickedFiles(screen, listOf(inside))
        val sent: Intent = shadowOf(screen).nextStartedActivity
        assertEquals(ownPick, sent.getStringExtra(OWN_PICK))
    }

    @Test fun a_new_default_pc_outranks_an_old_pick_in_the_share_sheet() {
        val prefs = Prefs(app)
        prefs.defaultPc = "a"
        prefs.lastSharePc = "b"
        prefs.defaultPc = "a"
        assertEquals("the same default again changes nothing", "b", prefs.lastSharePc)
        prefs.defaultPc = "c"
        assertEquals(null, prefs.lastSharePc)
    }

    private fun waitFor(done: () -> Boolean) {
        val end = System.currentTimeMillis() + 5_000
        while (!done()) {
            assertTrue("in time", System.currentTimeMillis() < end)
            Thread.sleep(10)
        }
        Thread.sleep(50)
    }

    @Test fun several_files_go_as_one_batch() {
        send("a", "b", "c")
        assertEquals(1, batches.map { it!!.id }.toSet().size)
        assertEquals(listOf(0u, 1u, 2u), batches.map { it!!.index })
        assertEquals(listOf(3u, 3u, 3u), batches.map { it!!.count })
        assertEquals(listOf(3uL, 3uL, 3uL), batches.map { it!!.total })
    }

    @Test fun a_declined_batch_is_not_asked_about_again_and_its_retry_is_a_new_one() {
        knowsBatches = true
        answer = { "the other device declined" }
        val files = send("a", "b", "c")
        assertEquals(listOf("a"), asked)
        assertEquals(List(3) { TransferState.Failed }, states())
        val first = batches.single()!!.id
        answer = { null }
        asked.clear()
        batches.clear()
        OutgoingShare.retry(app, files.map { it.id }.toLongArray())
        waitFor { asked.size == 3 && states().none { it == TransferState.Waiting } }
        assertTrue(batches.all { it!!.id != first })
        assertEquals(listOf(0u, 1u, 2u), batches.map { it!!.index })
    }

    @Test fun a_retry_after_a_lost_link_keeps_its_place_in_the_batch() {
        knowsBatches = true
        answer = { if (it == "b") "transport error: lost" else null }
        val files = send("a", "b")
        val was = batches[1]!!
        answer = { null }
        batches.clear()
        asked.clear()
        OutgoingShare.retry(app, longArrayOf(files[1].id))
        waitFor { asked.size == 1 && states().none { it == TransferState.Waiting } }
        assertEquals(was, batches.single())
    }

    @Test fun a_pc_with_no_room_is_not_sent_the_rest() {
        knowsBatches = true
        answer = { "there is no room for the file" }
        send("a", "b", "c")
        assertEquals(listOf("a"), asked)
        assertTrue(Transfers.items.toList().none { it.retry })
    }

    @Test fun after_a_cancel_on_either_side_the_retry_is_a_new_batch() {
        knowsBatches = true
        for (reason in listOf("the other device cancelled the transfer", null)) {
            Transfers.items.clear()
            batches.clear()
            asked.clear()
            // null: Cancel on this phone's notification while the first file goes.
            answer = { name -> reason?.takeIf { name == "a" } ?: if (reason == null) { OutgoingShare.cancelAll(); "transfer cancelled" } else null }
            val files = send("a", "b")
            val first = batches.first()!!.id
            answer = { null }
            batches.clear()
            asked.clear()
            OutgoingShare.retry(app, longArrayOf(files[0].id))
            waitFor { asked.size == 1 && states().none { it == TransferState.Waiting } }
            assertTrue("$reason", batches.singleOrNull()?.id != first)
        }
    }

    @Test fun pause_stops_that_file_alone_and_resume_sends_it_with_the_same_token_and_batch() {
        knowsBatches = true
        val files = listOf("a", "b").map(::file)
        answer = { if (it == "a") OutgoingShare.pause(app, files[0].id); null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals("the rest goes on", listOf(TransferState.Paused, TransferState.Done), states())
        assertEquals("a pause is not a failure", null, note())
        val token = tokens[0]
        val was = batches[0]!!
        answer = { null }
        asked.clear(); tokens.clear(); batches.clear()
        OutgoingShare.resume(app, longArrayOf(files[0].id))
        waitFor { states().all { it == TransferState.Done } }
        assertEquals(listOf("a"), asked)
        assertEquals(token, tokens.single())
        assertEquals(was, batches.single())
    }

    @Test fun a_paused_waiting_file_is_not_offered() {
        val files = listOf("a", "b").map(::file)
        answer = { if (it == "a") OutgoingShare.pause(app, files[1].id); null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals(listOf("a"), asked)
        assertEquals(listOf(TransferState.Done, TransferState.Paused), states())
        assertEquals(null, note())
    }

    @Test fun a_removed_file_never_starts_again() {
        val files = listOf("a").map(::file)
        answer = { OutgoingShare.pause(app, files[0].id); null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        asked.clear()
        OutgoingShare.remove(app, files[0].id)
        assertEquals(emptyList<TransferState>(), states())
        OutgoingShare.resume(app, longArrayOf(files[0].id))
        OutgoingShare.retry(app, longArrayOf(files[0].id))
        Thread.sleep(200)
        assertEquals(emptyList<String>(), asked)
    }

    @Test fun a_cancel_right_after_resume_is_not_lost() {
        val files = listOf("a").map(::file)
        answer = { OutgoingShare.pause(app, files[0].id); null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        answer = { null }
        asked.clear()
        // The PC takes a one-byte file at once: held here, so the send cannot be over before the tap. The tap reaches a
        // node that does not know the file yet, the moment a Cancel used to be lost.
        val tapped = java.util.concurrent.CountDownLatch(1)
        beforeKnown = { tapped.await(5, java.util.concurrent.TimeUnit.SECONDS) }
        OutgoingShare.resume(app, longArrayOf(files[0].id))
        OutgoingShare.cancel(files[0].id)
        tapped.countDown()
        waitFor { states() == listOf(TransferState.Cancelled) }
    }

    @Test fun pausing_every_file_of_a_long_list_keeps_every_row() {
        val files = List(60) { file("f$it") }
        answer = { files.asReversed().forEach { OutgoingShare.pause(app, it.id) }; null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals(List(60) { TransferState.Paused }, states())
        assertEquals(listOf("f0"), asked)
    }

    /** As the node reports it: bytes of [name] have moved. */
    private fun moving(name: String) = Transfers.items.first { it.name == name }.let {
        Transfers.feed(dev.phonebridge.app.ui.TransferSignal.Progress(it.transfer, "pc", "Studio", name, 1, 2, incoming = false, at = 1))
    }

    @Test fun a_link_that_drops_mid_file_is_tried_once_more_by_itself() {
        knowsBatches = true
        answer = { moving(it); if (asked.size == 1) "transport error: lost" else null }
        send("a", "b")
        assertEquals(listOf("a", "a", "b"), asked)
        assertEquals(tokens[0], tokens[1])
        assertEquals(batches[0], batches[1])
        assertEquals(List(2) { TransferState.Done }, states())
        asked.clear()
        Transfers.items.clear()
        answer = { moving(it); "transport error: lost" }
        send("c")
        assertEquals("once only", listOf("c", "c"), asked)
        assertEquals(listOf(TransferState.Failed), states())
    }

    @Test fun a_pause_while_the_retry_waits_holds() {
        val f = file("a")
        answer = {
            moving(it)
            Thread { Thread.sleep(500); OutgoingShare.pause(app, f.id) }.start()
            "transport error: lost"
        }
        runBlocking { OutgoingShare.send(app, node, pc, listOf(f)) }
        assertEquals(listOf("a"), asked)
        assertEquals(listOf(TransferState.Paused), states())
    }

    @Test fun pause_all_holds_every_file_and_resume_all_sends_them() {
        val files = listOf("a", "b", "c").map(::file)
        answer = { if (asked.size == 1) OutgoingShare.pauseAll(app); null }
        runBlocking { OutgoingShare.send(app, node, pc, files) }
        assertEquals(listOf("a"), asked)
        assertEquals(List(3) { TransferState.Paused }, states())
        asked.clear()
        answer = { null }
        OutgoingShare.resumeAll(app)
        waitFor { states().all { it == TransferState.Done } }
        assertEquals(listOf("a", "b", "c"), asked)
    }

    private fun onDisk() = File(app.noBackupFilesDir, "paused").list().orEmpty().size

    /** Sends [names] and pauses them all before they arrive, then forgets everything a process keeps in memory. */
    private fun pausedThenRestarted(vararg names: String) {
        answer = { if (asked.size == 1) OutgoingShare.pauseAll(app); null }
        send(*names)
        waitFor { onDisk() == names.size * 2 }
        OutgoingShare.forgetAll()
        Transfers.items.clear()
        asked.clear()
        answer = { null }
    }

    @Test fun a_resumed_file_that_never_reaches_the_pc_is_paused_again_with_its_copy() {
        pausedThenRestarted("a", "b")
        runBlocking { OutgoingShare.restore(app).join() }
        answer = { "could not be reached" }
        OutgoingShare.resumeAll(app)
        waitFor { asked.isNotEmpty() && states() == List(2) { TransferState.Paused } }
        assertEquals("a PC that is away is not asked for every file", listOf("a"), asked)
        Thread.sleep(200) // the disk's queue
        assertEquals(4, onDisk())
        assertTrue(Bridge.attemptFailed.value)
        answer = { null }
        OutgoingShare.resumeAll(app)
        waitFor { states().all { it == TransferState.Done } }
    }

    @Test fun a_paused_queue_survives_a_restart() {
        knowsBatches = true
        pausedThenRestarted("a", "b")
        val token = tokens[0]
        val batch = batches[0]
        tokens.clear(); batches.clear()
        runBlocking { OutgoingShare.restore(app).join() }
        assertEquals(List(2) { TransferState.Paused }, states())
        assertEquals(listOf("a", "b"), Transfers.items.map { it.name })
        assertEquals("nothing goes by itself", emptyList<String>(), asked)
        OutgoingShare.resumeAll(app)
        waitFor { states().all { it == TransferState.Done } }
        assertEquals(listOf("a", "b"), asked)
        assertEquals(token, tokens[0])
        assertEquals(batch, batches[0])
        // The notes, not the copies: Windows keeps a file that is still open, Android unlinks it.
        waitFor { File(app.noBackupFilesDir, "paused").list().orEmpty().none { it.endsWith(".json") } }
    }

    @Test fun removing_a_pc_deletes_its_paused_files_too() {
        pausedThenRestarted("a")
        OutgoingShare.keepOnly(app, emptyList())
        waitFor { onDisk() == 0 }
    }

    @Test fun a_pc_that_stays_paired_keeps_its_paused_files() {
        pausedThenRestarted("a")
        runBlocking { OutgoingShare.keepOnly(app, listOf(pc.id)).join() }
        assertEquals(2, onDisk())
    }

    @Test fun a_removed_file_does_not_come_back_after_a_restart() {
        pausedThenRestarted("a")
        runBlocking { OutgoingShare.restore(app).join() }
        OutgoingShare.remove(app, Transfers.items.single().transfer)
        try { waitFor { onDisk() == 0 } } catch (e: AssertionError) { throw AssertionError(File(app.noBackupFilesDir, "paused").list().orEmpty().toList().toString()) }
        OutgoingShare.forgetAll()
        runBlocking { OutgoingShare.restore(app).join() }
        assertEquals(emptyList<TransferState>(), states())
    }

    @Test fun one_file_keeps_its_folder() {
        val f = File(app.cacheDir, "a").apply { writeText("x") }
        val out = OutgoingShare.Out("a", 1, "", ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY), folder = "Trip")
        runBlocking { OutgoingShare.send(app, node, pc, listOf(out)) }
        assertEquals("Trip" to 1u, batches.single()!!.let { it.folder to it.count })
    }

    @Test fun every_file_of_a_large_folder_that_failed_can_be_retried() {
        answer = { "the other device declined" }
        val files = send(*Array(250) { "f$it" })
        answer = { null }
        asked.clear()
        OutgoingShare.retry(app, files.map { it.id }.toLongArray())
        waitFor { asked.size == 250 }
    }
}
