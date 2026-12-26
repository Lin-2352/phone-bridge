package dev.phonebridge.app.surfaces

import android.app.NotificationChannel
import android.app.NotificationManager
import dev.phonebridge.app.AUDIO_PLAY_ID
import dev.phonebridge.app.AUDIO_SHARE_ID
import dev.phonebridge.app.AudioShare
import dev.phonebridge.app.audio.AudioDirection
import dev.phonebridge.app.audio.AudioSource
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.CH_CONTROL
import dev.phonebridge.app.CH_EVENTS
import dev.phonebridge.app.notifyCamera
import dev.phonebridge.app.notifySharing
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class ShareNoticeChannelTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    /** A blocked channel drops its notices: "in use" must not be among them when "Control requests" is off. */
    @Test
    fun in_use_notices_show_with_control_requests_off() {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_EVENTS, "Files and clipboard", NotificationManager.IMPORTANCE_DEFAULT))
        nm.createNotificationChannel(NotificationChannel(CH_CONTROL, "Control requests", NotificationManager.IMPORTANCE_NONE))
        notifyCamera(ctx, "Desk PC")
        notifySharing(ctx, "Desk PC")
        assertEquals(listOf(CH_EVENTS, CH_EVENTS), nm.activeNotifications.map { it.notification.channelId })
    }

    @Test
    fun audio_notices_show_with_control_requests_off() {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_EVENTS, "Files and clipboard", NotificationManager.IMPORTANCE_DEFAULT))
        nm.createNotificationChannel(NotificationChannel(CH_CONTROL, "Control requests", NotificationManager.IMPORTANCE_NONE))
        AudioShare.notifySession(ctx, AudioDirection.PC_TO_PHONE, AudioSource.PLAYBACK, "Desk PC")
        AudioShare.holdNotice(ctx)
        val posted = nm.activeNotifications.associate { it.id to it.notification.channelId }
        assertEquals(mapOf(AUDIO_PLAY_ID to CH_EVENTS, AUDIO_SHARE_ID to CH_EVENTS), posted)
    }
}
