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
