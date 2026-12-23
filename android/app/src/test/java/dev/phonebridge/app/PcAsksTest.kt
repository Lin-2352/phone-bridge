package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** What a PC gets when it asks for something, and what the person sees, through the service's one way in. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class PcAsksTest {
    private val app get() = ApplicationProvider.getApplicationContext<android.app.Application>()
    private val notes get() = shadowOf(app.getSystemService(NotificationManager::class.java))
    private val answers = mutableListOf<String>()
    private lateinit var service: PbService

    @Before
    fun a_phone_paired_with_two_pcs() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer(PC, "Studio", "f1"), PbPeer(OTHER, "Laptop", "f2"))
            override fun answerScreen(id: ULong, accept: uniffi.pb_ffi.PbScreenAccept?): uniffi.pb_ffi.PbScreen? {
                answers += "screen $id ${accept != null}"
                return null
            }
            override fun answerCamera(id: ULong, accept: uniffi.pb_ffi.PbCameraAccept?): uniffi.pb_ffi.PbScreen? {
                answers += "camera $id ${accept != null}"
                return null
            }
            override fun answerOffer(id: ULong, accept: Boolean) { answers += "offer $id $accept" }
            override fun answerAudioRefuse(id: ULong, reason: UByte) { answers += "audio $id refused $reason" }
        }
        service = Robolectric.buildService(PbService::class.java).get()
    }

    @After
    fun forget() { Bridge.node = null }

    private fun ask(kind: ConsentKind, id: ULong, pc: String = PC): PbEvent = when (kind) {
        ConsentKind.Screen -> PbEvent.ScreenRequest(id, "Studio", pc, 1920u, true, false, byteArrayOf(2, 3), false)
        ConsentKind.Camera -> PbEvent.CameraRequest(id, "Studio", pc, 1u, 1280u, 720u, byteArrayOf(3), false)
        ConsentKind.Control -> PbEvent.ControlRequest(id, "Studio", pc)
        ConsentKind.Audio -> PbEvent.AudioRequest(id, "Studio", pc, 1u, 48_000u, 2u, false)
    }

    private fun question(kind: ConsentKind, id: ULong): Notification? = notes.getNotification(askNoteId(kind, id))
    private fun Notification.title() = extras.getString(Notification.EXTRA_TITLE)
    private fun titles() = notes.allNotifications.map { it.title() }

    @Test
    fun each_question_is_a_notification_and_a_window_that_know_who_asks() {
        val expected = mapOf(
            ConsentKind.Screen to ("Studio wants to share your screen" to ScreenConsentActivity::class.java),
            ConsentKind.Camera to ("Studio wants to use your camera" to CameraConsentActivity::class.java),
            ConsentKind.Audio to ("Studio wants to hear your microphone" to AudioConsentActivity::class.java),
            ConsentKind.Control to ("Studio wants to control this phone" to ControlRequestActivity::class.java),
        )
        for ((kind, what) in expected) {
            service.handle(ask(kind, 7u), 0)
            val n = question(kind, 7u)!!
            assertEquals(what.first, n.title())
            assertEquals("$kind goes when the PC gives up", 30_000L, n.timeoutAfter)
            val window = shadowOf(app).nextStartedActivity
            assertEquals(what.second.name, window.component?.className)
            assertEquals(7L, window.getLongExtra("id", -1))
            assertEquals(PC, window.getStringExtra("peerId"))
            assertTrue(window.filterEquals(shadowOf(n.contentIntent).savedIntent))
        }
        assertEquals("nothing is answered for the person", emptyList<String>(), answers)
    }

    @Test
    fun the_windows_get_what_the_pc_asked_for() {
        service.handle(ask(ConsentKind.Screen, 1u), 0)
        shadowOf(app).nextStartedActivity.run {
            assertEquals(1920, getIntExtra("maxLong", 0))
            assertEquals(listOf(true, false), listOf(getBooleanExtra("sharp", false), getBooleanExtra("dim", true)))
            assertEquals(listOf(2, 3), getIntArrayExtra("codecs")!!.toList())
        }
        service.handle(ask(ConsentKind.Camera, 2u), 0)
        shadowOf(app).nextStartedActivity.run {
            assertEquals(listOf(1, 1280, 720), listOf("lens", "width", "height").map { getIntExtra(it, 0) })
            assertEquals(listOf(3), getIntArrayExtra("codecs")!!.toList())
        }
        service.handle(ask(ConsentKind.Audio, 3u), 0)
        shadowOf(app).nextStartedActivity.run {
            assertEquals(listOf(1, 48_000, 2), listOf("source", "rate", "channels").map { getIntExtra(it, 0) })
        }
    }

    @Test
    fun a_pc_set_to_never_is_refused_unasked_and_the_person_hears_it_once_a_minute() {
        for (kind in ConsentKind.entries) Prefs(app).setPcAllow(PC, kind, Allow.Never)
        for (kind in ConsentKind.entries) repeat(2) { service.handle(ask(kind, (10 + it).toULong()), 0) }
        assertEquals("one note for each kind", 4, titles().count { it == "Request blocked" })
        assertEquals(4, notes.size())
        assertNull("no window opened", shadowOf(app).nextStartedActivity)
        val refused = listOf("screen %d false", "camera %d false", "offer %d false", "audio %d refused 1")
        assertEquals(refused.flatMap { listOf(it.format(10), it.format(11)) }.sorted(), answers.sorted())
        service.handle(ask(ConsentKind.Screen, 12u, OTHER), 0)
        assertTrue(question(ConsentKind.Screen, 12u) != null)
    }

    @Test
    fun a_pc_that_always_may_control_starts_without_a_question() {
        Prefs(app).setPcAllow(PC, ConsentKind.Control, Allow.Always)
        service.handle(ask(ConsentKind.Control, 5u), 0)
        assertEquals(listOf("offer 5 true"), answers)
        assertEquals(0, notes.size())
        // An id nobody paired with gets no standing answer.
        service.handle(ask(ConsentKind.Control, 6u, "ffff"), 0)
        assertEquals(1, answers.size)
        assertEquals("", shadowOf(app).nextStartedActivity.getStringExtra("peerId"))
    }

    @Test
    fun a_locked_phone_asks_even_a_pc_that_always_may_and_still_refuses_never() {
        shadowOf(app.getSystemService(android.app.KeyguardManager::class.java)).setKeyguardLocked(true)
        Prefs(app).setPcAllow(PC, ConsentKind.Control, Allow.Always)
        service.handle(ask(ConsentKind.Control, 1u), 0)
        assertEquals(emptyList<String>(), answers)
        assertTrue(question(ConsentKind.Control, 1u) != null)
        service.handle(ask(ConsentKind.Screen, 2u), 0)
        assertEquals("Unlock to share your screen for Studio", question(ConsentKind.Screen, 2u)!!.title())
        Prefs(app).setPcAllow(PC, ConsentKind.Camera, Allow.Never)
        service.handle(ask(ConsentKind.Camera, 3u), 0)
        assertEquals(listOf("camera 3 false"), answers)
    }

    @Test
    fun never_is_checked_before_a_share_is_resumed() {
        for (kind in listOf(ConsentKind.Screen, ConsentKind.Camera)) Prefs(app).setPcAllow(PC, kind, Allow.Never)
        service.handle((ask(ConsentKind.Screen, 1u) as PbEvent.ScreenRequest).copy(resume = true), 0)
        service.handle((ask(ConsentKind.Camera, 2u) as PbEvent.CameraRequest).copy(resume = true), 0)
        assertEquals(listOf("screen 1 false", "camera 2 false"), answers)
    }

    @Test
    fun allow_once_on_the_notification_never_skips_the_unlock() {
        fun allowOnce(id: ULong): Notification.Action {
            service.handle(ask(ConsentKind.Control, id), 0)
            return question(ConsentKind.Control, id)!!.actions.single { it.title == "Allow once" }
        }
        Prefs(app).unlockGate = false
        val answers = allowOnce(1u)
        assertTrue("answers by itself, behind Android's unlock", shadowOf(answers.actionIntent).isBroadcastIntent && answers.isAuthenticationRequired)
        Prefs(app).unlockGate = true
        assertTrue("opens the question, behind Relay's own gate", shadowOf(allowOnce(2u).actionIntent).isActivityIntent)
    }

    @Test
    fun a_stopping_relay_refuses_at_once_and_shows_nothing() {
        PbService::class.java.getDeclaredField("destroyed").apply { isAccessible = true }.setBoolean(service, true)
        for (kind in ConsentKind.entries) service.handle(ask(kind, 9u), 0)
        assertEquals(listOf("audio 9 refused 1", "camera 9 false", "offer 9 false", "screen 9 false"), answers.sorted())
        assertEquals(0, notes.size())
        assertNull(shadowOf(app).nextStartedActivity)
    }

    @Test
    fun a_question_the_pc_gave_up_on_takes_only_its_own_notification() {
        service.handle(ask(ConsentKind.Screen, 1u), 0)
        service.handle(ask(ConsentKind.Screen, 2u, OTHER), 0)
        service.handle(PbEvent.IncomingOffer(3u, "Studio", PC, "a.txt", 9u), 0)
        service.handle(PbEvent.AskEnded(1u), 0)
        assertNull(question(ConsentKind.Screen, 1u))
        assertTrue(question(ConsentKind.Screen, 2u) != null)
        assertTrue("Studio wants to send a.txt" in titles())
        service.handle(PbEvent.AskEnded(3u), 0)
        assertEquals(1, notes.size())
        // Answered on the phone: a late end must not touch a notification that took the id since.
        service.askAnswered(2u)
        service.handle(PbEvent.AskEnded(2u), 0)
        assertTrue(question(ConsentKind.Screen, 2u) != null)
    }

    @Test
    fun a_file_offer_has_a_no_and_a_yes_and_goes_after_two_minutes() {
        service.handle(PbEvent.IncomingOffer(3u, "Studio", PC, "a.txt", 9u), 0)
        val n = notes.allNotifications.single()
        assertEquals(listOf("Decline", "Accept"), n.actions.map { it.title })
        assertEquals(listOf(false, true), n.actions.map { shadowOf(it.actionIntent).savedIntent.getBooleanExtra("accept", false) })
        assertEquals(120_000L, n.timeoutAfter)
    }

    @Test
    fun text_from_a_pc_waits_for_copy_and_a_sensitive_one_stays_hidden() {
        service.handle(PbEvent.Clipboard("Studio", PC, "hello", false), 0)
        service.handle(PbEvent.Clipboard("Studio", PC, "hunter2", true), 0)
        val (plain, secret) = notes.allNotifications
        assertEquals("hello", plain.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals("Sensitive text (hidden)", secret.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(Notification.VISIBILITY_SECRET, secret.visibility)
        app.sendBroadcast(shadowOf(plain.contentIntent).savedIntent)
        shadowOf(android.os.Looper.getMainLooper()).idle()
        assertEquals("hello", app.getSystemService(android.content.ClipboardManager::class.java).primaryClip?.getItemAt(0)?.text.toString())
    }

    @Test
    fun progress_is_one_quiet_line_for_each_direction_and_ends_with_the_file() {
        fun at(done: ULong, incoming: Boolean) = PbEvent.TransferProgress(if (incoming) 1u else 2u, "Studio", PC, "a.zip", done, 100u, incoming)
        dev.phonebridge.app.ui.Transfers.items.clear()
        dev.phonebridge.app.ui.Transfers.feed(dev.phonebridge.app.ui.TransferSignal.Queued(PC, "Studio", listOf(dev.phonebridge.app.ui.QueuedFile(2, "a.zip", 100))))
        service.handle(at(10u, true), 0)
        service.handle(at(50u, true), 0)
        service.handle(at(20u, false), 0)
        assertEquals(setOf("Receiving a.zip", "Sending a.zip"), titles().toSet())
        assertEquals(50, notes.allNotifications.first { it.title() == "Receiving a.zip" }.extras.getInt(Notification.EXTRA_PROGRESS))
        service.handle(at(100u, true), 0)
        assertEquals("the last byte is not the end yet", 2, titles().size)
        service.handle(PbEvent.TransferEnded(1u, null), 0)
        assertEquals(listOf("Sending a.zip"), titles())
        dev.phonebridge.app.ui.Transfers.items.clear()
    }

    @Test
    fun a_file_that_cannot_be_saved_is_kept_and_said_once() {
        val received = java.io.File(app.filesDir, "a.txt").apply { writeText("x") }
        shadowOf(app.contentResolver).registerOutputStreamSupplier(android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI) { null }
        org.robolectric.shadows.ShadowContentResolver.registerProviderInternal("media", null)
        val e = PbEvent.FileReceived("Studio", PC, received.path, "a.txt", 1u)
        service.handle(e, 0)
        assertTrue("the only copy stays", received.exists())
        val said = titles()
        service.handle(e, 0)
        assertEquals("offered again at a later start: no second note", said, titles())
    }

    private companion object {
        const val PC = "aa11"
        const val OTHER = "bb22"
    }
}
