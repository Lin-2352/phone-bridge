package dev.phonebridge.app

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.os.Looper
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowLog

/** What the buttons and taps on Relay's notifications really do, on Android's own classes (Robolectric). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
// Conscrypt's native library does not load on this Windows setup, and nothing here touches TLS.
@org.robolectric.annotation.ConscryptMode(org.robolectric.annotation.ConscryptMode.Mode.OFF)
class NotificationActionsTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    /** The unlock check must run once the window is on screen: asked in onCreate it refused at once. */
    @Test
    fun accept_on_the_notification_reaches_the_answer() {
        val intent = Intent(ctx, OfferAcceptActivity::class.java).putExtra("offer", 7L).putExtra("name", "a.txt")
        Robolectric.buildActivity(OfferAcceptActivity::class.java, intent).setup()
        shadowOf(Looper.getMainLooper()).idle()
        // No screen lock in this test, so the gate lets it through without a prompt.
        assertTrue(ShadowLog.getLogs().any { it.msg == "OFFER 7 answered accept=true after the unlock" })
    }

    /** "Tap to open" is the only way to finish what the PC asked for: it waits for the tap. */
    @Test
    fun tap_to_open_never_removes_itself() {
        Prefs(ctx).noteTimeoutOn = true
        val open = PendingIntent.getActivity(ctx, 1, Intent(ctx, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        ActionSend.postTap(ctx, open, "example.com")
        val posted = shadowOf(ctx.getSystemService(NotificationManager::class.java)).allNotifications
        assertEquals(1, posted.size)
        assertEquals(0L, posted[0].timeoutAfter)
    }

    private fun titles() = ctx.getSystemService(NotificationManager::class.java).activeNotifications
        .map { it.notification.extras.getString(android.app.Notification.EXTRA_TITLE) }

    /** F9: screen sharing says why it ended; the camera must too. */
    @Test
    fun a_camera_share_that_ends_by_itself_says_so() {
        CameraShare.javaClass.getDeclaredField("appContext").apply { isAccessible = true }.set(CameraShare, ctx)
        CameraShare.usedBy.value = "Desk PC"
        CameraShare.cameraFailed()
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("${titles()}", "Camera sharing stopped" in titles())
    }

    @Test
    fun a_camera_share_lost_with_the_link_says_so() {
        CameraShare.javaClass.getDeclaredField("appContext").apply { isAccessible = true }.set(CameraShare, ctx)
        CameraShare.usedBy.value = "Desk PC"
        val end = CameraShare.javaClass.getDeclaredField("graceEnd").apply { isAccessible = true }.get(CameraShare) as Runnable
        end.run()
        assertTrue("${titles()}", "Camera sharing stopped" in titles())
    }

    /** Q4: a yes that cannot be carried out must not end in silence. */
    @Test
    fun a_camera_that_cannot_start_after_your_yes_says_so() {
        shadowOf(ctx).grantPermissions(android.Manifest.permission.CAMERA, "android.permission.HIDE_OVERLAY_WINDOWS")
        Prefs(ctx).setPcAllow("pc1", dev.phonebridge.app.devices.ConsentKind.Camera, dev.phonebridge.app.devices.Allow.Always)
        Robolectric.buildActivity(CameraConsentActivity::class.java, Intent(ctx, CameraConsentActivity::class.java).putExtra("peerId", "pc1")).setup()
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue("${titles()}", "The camera did not start" in titles())
    }

    @Test
    fun a_screen_share_that_cannot_start_after_your_yes_says_so() {
        shadowOf(ctx).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        Prefs(ctx).setPcAllow("pc1", dev.phonebridge.app.devices.ConsentKind.Screen, dev.phonebridge.app.devices.Allow.Always)
        val activity = Robolectric.buildActivity(ScreenConsentActivity::class.java, Intent(ctx, ScreenConsentActivity::class.java).putExtra("peerId", "pc1")).setup().get()
        shadowOf(Looper.getMainLooper()).idle()
        val asked = shadowOf(activity).nextStartedActivityForResult
        shadowOf(activity).receiveResult(asked.intent, android.app.Activity.RESULT_OK, Intent())
        assertTrue("${titles()}", "Screen sharing did not start" in titles())
    }

    /** P15: the Keystore is slow; the window that reads the clipboard must not wait for it. */
    @Test
    fun an_automatic_copy_asks_the_keystore_off_the_main_thread() {
        val asked = java.util.concurrent.CountDownLatch(1)
        var onMain = false
        val real = PullClip.unchangedCheck
        PullClip.unchangedCheck = { _, _, _ ->
            onMain = Looper.myLooper() == Looper.getMainLooper()
            asked.countDown()
            true
        }
        try {
            Prefs(ctx).setPcFlag("pc1", "clipboard_sync", true)
            ctx.getSystemService(android.content.ClipboardManager::class.java)
                .setPrimaryClip(android.content.ClipData.newPlainText("", "invented words"))
            PullClip.answer(ctx, "pc1", wantImage = false, auto = true)
            assertTrue(asked.await(10, java.util.concurrent.TimeUnit.SECONDS))
            assertFalse("asked on the main thread", onMain)
        } finally {
            PullClip.unchangedCheck = real
        }
    }

    /** Q5: with "Control requests" turned off, a PC's question must still reach the person. */
    @Test
    fun a_question_is_not_lost_when_its_channel_is_off() {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(android.app.NotificationChannel(CH_CONTROL, "Control requests", NotificationManager.IMPORTANCE_HIGH))
        assertEquals(CH_CONTROL, askChannel(nm))
        // What the person does in Android's settings.
        nm.getNotificationChannel(CH_CONTROL).importance = NotificationManager.IMPORTANCE_NONE
        assertEquals(CH_EVENTS, askChannel(nm))
    }

    /** Q6: the recovery job retries every 15 minutes. */
    @Test
    fun two_failed_starts_leave_one_notice() {
        notifyStartFailed(ctx)
        notifyStartFailed(ctx)
        assertEquals(1, ctx.getSystemService(NotificationManager::class.java).activeNotifications.size)
    }

    /** A question's body opens the window that answers it. */
    @Test
    fun tapping_a_question_opens_its_window() {
        val svc = Robolectric.buildService(PbService::class.java).get()
        PcAsks(svc, EventNotes(svc)).camera(uniffi.pb_ffi.PbEvent.CameraRequest(3uL, "Desk PC", "pc1", 0u, 1280u, 720u, byteArrayOf(2), false))
        val note = ctx.getSystemService(NotificationManager::class.java).activeNotifications.single().notification
        assertEquals(CameraConsentActivity::class.java.name, shadowOf(note.contentIntent).savedIntent.component?.className)
    }

    /** No new process can answer an old question. */
    @Test
    fun a_question_does_not_outlive_its_process() {
        val svc = Robolectric.buildService(PbService::class.java).get()
        PcAsks(svc, EventNotes(svc)).camera(uniffi.pb_ffi.PbEvent.CameraRequest(3uL, "Desk PC", "pc1", 0u, 1280u, 720u, byteArrayOf(2), false))
        clearStaleSharing(ctx)
        assertEquals(0, ctx.getSystemService(NotificationManager::class.java).activeNotifications.size)
    }

    @Test
    fun copy_on_a_clipboard_note_puts_the_text_on_the_clipboard() {
        synchronized(Bridge.pendingClips) { Bridge.pendingClips[43] = "invented words" to false }
        CopyReceiver().onReceive(ctx, Intent().putExtra("id", 43))
        val clip = ctx.getSystemService(android.content.ClipboardManager::class.java).primaryClip
        assertEquals("invented words", clip?.getItemAt(0)?.text?.toString())
    }

    /** After a restart the text is gone: Copy takes the note away instead of pretending. */
    @Test
    fun a_clipboard_note_from_before_a_restart_leaves_when_tapped() {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        EventNotes(ctx).clip("Desk PC", "invented words", sensitive = false)
        val id = nm.activeNotifications.single().id
        synchronized(Bridge.pendingClips) { Bridge.pendingClips.clear() }
        CopyReceiver().onReceive(ctx, Intent().putExtra("id", id))
        assertEquals(0, nm.activeNotifications.size)
    }

    /** Only the newest ten texts are kept: an older note must not stay with a Copy that does nothing. */
    @Test
    fun a_clipboard_note_leaves_with_its_text() {
        synchronized(Bridge.pendingClips) { Bridge.pendingClips.clear() }
        val notes = EventNotes(ctx)
        repeat(11) { notes.clip("Desk PC", "text $it", sensitive = false) }
        val shown = ctx.getSystemService(NotificationManager::class.java).activeNotifications.map { it.id }
        assertEquals(synchronized(Bridge.pendingClips) { Bridge.pendingClips.keys.toSet() }, shown.toSet())
    }

    /** A clipboard note that is swiped away or times out takes its text with it. */
    @Test
    fun a_dismissed_clipboard_note_forgets_its_text() {
        synchronized(Bridge.pendingClips) { Bridge.pendingClips[42] = "secret" to true }
        ClipDropReceiver().onReceive(ctx, Intent().putExtra("id", 42))
        assertFalse(synchronized(Bridge.pendingClips) { Bridge.pendingClips.containsKey(42) })
    }
}
