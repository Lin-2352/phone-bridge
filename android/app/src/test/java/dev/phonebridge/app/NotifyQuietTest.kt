package dev.phonebridge.app

import android.app.Application
import android.app.Notification
import android.os.Process
import android.service.notification.StatusBarNotification
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** A player's or a download's ongoing notification is never mirrored, so no setting is read for it on the main thread. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class NotifyQuietTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    @After
    fun off() { Bridge.node = null }

    @Test
    fun an_ongoing_notification_asks_nothing_of_the_settings() {
        var asked = 0
        val listener = Robolectric.buildService(NotifyListener::class.java).create().get()
        Prefs(app)
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers(): List<PbPeer> { asked++; return listOf(PbPeer("pc", "Studio", "f1")) }
        }
        val n = Notification.Builder(app, "c").setSmallIcon(android.R.drawable.ic_dialog_info).setOngoing(true).build()
        @Suppress("DEPRECATION")
        val sbn = StatusBarNotification("com.example.player", "com.example.player", 5, null, 10_005, 0, 0, n, Process.myUserHandle(), System.currentTimeMillis())
        listener.onNotificationPosted(sbn, null)
        assertEquals("the settings are read through the PC list", 0, asked)
    }
}
