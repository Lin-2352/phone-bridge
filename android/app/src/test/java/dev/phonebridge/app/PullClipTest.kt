package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PullClipTest {
    /** Bug 18: a copy the first PC took was "nothing new" for the second. */
    @Test
    fun a_copy_one_pc_took_is_still_new_to_the_other() {
        val m = CopyMarks()
        m.mark("a", 1_000)
        assertEquals(AutoVerdict.UNCHANGED, autoPullVerdict(1_000, 1_500, m.last("a", forAll = 0), 0))
        assertEquals(AutoVerdict.SEND, autoPullVerdict(1_000, 1_500, m.last("b", forAll = 0), 0))
        assertEquals(false, m.allHave(listOf("a", "b"), 1_000))
        m.mark("b", 1_000)
        assertTrue(m.allHave(listOf("a", "b"), 1_000))
    }

    @Test
    fun a_failed_send_leaves_the_copy_new_to_that_pc_only() {
        val m = CopyMarks()
        m.mark("a", 1_000)
        m.mark("b", 1_000)
        m.undo("a", 1_000)
        assertEquals(0, m.last("a", forAll = 0))
        assertEquals(1_000, m.last("b", forAll = 0))
        // A newer copy marked meanwhile stays.
        m.mark("b", 2_000)
        m.undo("b", 1_000)
        assertEquals(2_000, m.last("b", forAll = 0))
    }

    @Test
    fun a_pull_is_answered_only_when_the_phone_can_open_a_window_and_read() {
        assertNull(pullRefusal(interactive = true, locked = false, overlay = true))
        assertEquals("The phone's screen is off. Wake it and try again", pullRefusal(false, false, true))
        assertEquals("The phone is locked. Unlock it and try again", pullRefusal(true, true, true))
        assertEquals(
            "Allow Display over other apps for Relay on the phone so a PC can ask for its clipboard",
            pullRefusal(true, false, overlay = false),
        )
    }

    @Test
    fun text_goes_out_and_a_picture_goes_out_when_asked_for_and_allowed() {
        assertEquals(PullAction.SendText, pullAction(hasText = true, hasImage = false, wantImage = false, imagesOn = false, sensitive = false, sendSensitive = false))
        assertEquals(PullAction.SendImage, pullAction(hasText = false, hasImage = true, wantImage = true, imagesOn = true, sensitive = false, sendSensitive = false))
    }

    @Test
    fun an_image_the_pc_did_not_ask_for_or_the_phone_does_not_share_is_not_sent() {
        assertEquals(
            PullAction.Refuse("A picture is copied, but picture sharing is off"),
            pullAction(hasText = false, hasImage = true, wantImage = false, imagesOn = true, sensitive = false, sendSensitive = false),
        )
        assertEquals(
            PullAction.Refuse("A picture is copied, but picture sharing is off"),
            pullAction(hasText = false, hasImage = true, wantImage = true, imagesOn = false, sensitive = false, sendSensitive = false),
        )
    }

    @Test
    fun private_text_stays_on_the_phone_unless_passwords_and_codes_is_on() {
        assertEquals(
            PullAction.Refuse("That text is marked private; turn on Passwords and codes to send it"),
            pullAction(hasText = true, hasImage = false, wantImage = true, imagesOn = true, sensitive = true, sendSensitive = false),
        )
        assertEquals(PullAction.SendText, pullAction(true, false, true, true, sensitive = true, sendSensitive = true))
    }

    @Test
    fun nothing_copied_says_so() {
        assertEquals(PullAction.Refuse("Nothing is copied on the phone"), pullAction(false, false, true, true, false, false))
    }

    /** The touch-pause push as PullClip.pushIfNew runs it: how many times one copied picture is sent over [pauses]. */
    private fun sendsOfOnePicture(failure: PictureFailure, pauses: Int = 10): Int {
        val ts = 1_000L
        val tries = PictureTries()
        var lastSent = 0L
        var sends = 0
        repeat(pauses) {
            if (autoPullVerdict(ts, ts + 500, lastSent, 0) != AutoVerdict.SEND) return@repeat
            val before = lastSent
            lastSent = ts
            sends++
            if (retryPicture(failure, tries.next(ts))) lastSent = before
        }
        return sends
    }

    @Test
    fun a_text_that_keeps_failing_waits_for_a_pc_to_connect() {
        var open = 0
        repeat(10) { PullClip.textFailed(77_000L) { open++ } }
        assertEquals("a few touch pauses try it again, not every one", PICTURE_TRIES - 1, open)
        PullClip.connected()
        assertEquals("a PC connected: one more try", PICTURE_TRIES, open)
        PullClip.connected()
        assertEquals("nothing waits any more", PICTURE_TRIES, open)
    }

    @Test
    fun a_picture_refused_for_its_size_is_not_sent_again() {
        assertEquals(1, sendsOfOnePicture(PictureFailure.TooLarge))
        assertEquals(1, sendsOfOnePicture(PictureFailure.Refused))
        assertEquals(1, sendsOfOnePicture(PictureFailure.Off))
        assertEquals(1, sendsOfOnePicture(PictureFailure.NotAPicture))
        assertEquals(PictureFailure.TooLarge, pictureFailure("picture too large"))
        assertEquals(PictureFailure.Refused, pictureFailure("the PC declined"))
    }

    @Test
    fun a_picture_that_failed_on_a_lost_link_is_retried_a_few_times_only() {
        assertEquals(PICTURE_TRIES, sendsOfOnePicture(PictureFailure.NoLink))
        // Anything not recognised counts as a lost link: retried, but never without end.
        assertEquals(PictureFailure.NoLink, pictureFailure("connection reset"))
        assertEquals(PictureFailure.NoLink, pictureFailure(null))
        // A new copy starts counting again.
        val tries = PictureTries()
        assertEquals(1, tries.next(1))
        assertEquals(2, tries.next(1))
        assertEquals(1, tries.next(2))
    }

    @Test
    fun a_retry_sends_the_picture_only_to_the_pcs_that_missed_it() {
        val tries = PictureTries()
        val pcs = listOf("desk", "laptop")
        // First push: both PCs; the desk gets it, the laptop is away.
        assertEquals(1, tries.next(5))
        assertEquals(pcs, tries.missing(5, pcs))
        tries.delivered(5, "desk")
        // The retry goes to the laptop only: the desk never gets the same picture twice.
        assertEquals(2, tries.next(5))
        assertEquals(listOf("laptop"), tries.missing(5, pcs))
        tries.delivered(5, "laptop")
        assertEquals(emptyList<String>(), tries.missing(5, pcs))
        // A new copy goes to every PC again.
        assertEquals(1, tries.next(6))
        assertEquals(pcs, tries.missing(6, pcs))
        // A late report for an older copy changes nothing.
        tries.delivered(5, "desk")
        assertEquals(pcs, tries.missing(6, pcs))
    }

    @Test
    fun an_undo_never_brings_back_an_older_mark_over_a_pcs_picture() {
        // Nothing changed meanwhile: the mark goes back, so a lost-link send is tried again.
        assertEquals(100L, pullMarkAfterUndo(current = 500, marked = 500, before = 100))
        // A picture from the PC raised the mark meanwhile: it stays, so the PC's own picture is never sent back.
        assertEquals(2_000L, pullMarkAfterUndo(current = 2_000, marked = 500, before = 100))
    }

    /** A copied picture can be 40 MB: its bytes are read only in ClipImages.readPicture, which runs on the IO threads. */
    @Test
    fun the_picture_is_never_read_on_the_main_thread() {
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val sources = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        val call = Regex("(?<![A-Za-z0-9_])readCapped\\(")
        val calls = sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                val code = line.substringBefore("//")
                if (call.containsMatchIn(code) && "fun java.io.InputStream.readCapped(" !in code) f to i else null
            }
        }
        assertTrue("no readCapped( call found under $root", calls.isNotEmpty())
        val images = sources.first { it.name == "ClipImages.kt" }.readLines()
        val start = images.indexOfFirst { "suspend fun readPicture(" in it }
        assertTrue("ClipImages.readPicture is missing", start >= 0)
        val end = (start + 1 until images.size).first { images[it] == "    }" }
        assertTrue("readPicture switches to the IO threads", images.subList(start, end).any { "withContext(Dispatchers.IO)" in it })
        val outside = calls.filterNot { (f, i) -> f.name == "ClipImages.kt" && i in start..end }.map { (f, i) -> "${f.name}:${i + 1}" }
        assertEquals("picture read outside ClipImages.readPicture", emptyList<String>(), outside)
    }
}
