package dev.phonebridge.app.surfaces

import android.app.Notification
import android.app.NotificationManager
import android.os.SystemClock
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.ColorUtils
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.TransferNotes
import dev.phonebridge.app.ui.Look
import dev.phonebridge.app.ui.TransferSignal
import dev.phonebridge.app.ui.TransferState
import dev.phonebridge.app.ui.Transfers
import dev.phonebridge.app.ui.widgetScheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class SurfaceBasicsTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    /** The list is the process's: what is left in it would be another test's rows. */
    @org.junit.After fun forget() = dev.phonebridge.app.ui.Transfers.items.clear()

    @Test
    fun ten_files_on_their_way_share_one_progress_notice_with_cancel() {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        for (i in 1L..10L) {
            Transfers.feed(TransferSignal.Progress(i, "a", "Desk PC", "picture $i.jpg", 500, 1000, true, SystemClock.elapsedRealtime()))
            TransferNotes.show(ctx, incoming = true)
        }
        val n = nm.activeNotifications.single().notification
        assertEquals("Receiving 10 files", n.extras.getString(Notification.EXTRA_TITLE))
        assertEquals("From Desk PC \u00b7 50%", n.extras.getString(Notification.EXTRA_TEXT)?.substringBeforeLast("%")?.plus("%"))
        assertEquals(listOf("Cancel"), n.actions.map { it.title.toString() })
        for (i in 1L..10L) Transfers.feed(TransferSignal.Ended(i, incoming = true, TransferState.Done))
        TransferNotes.show(ctx, incoming = true)
        assertEquals(0, nm.activeNotifications.size)
    }

    /** Widgets get light and dark from the system, and no high-contrast signal: both must read well as they are. */
    @Test
    fun widget_colours_read_in_light_and_dark() {
        for (look in Look.entries) {
            for (dark in listOf(false, true)) {
                val s = widgetScheme(look, dark)
                for ((ink, ground) in listOf(s.onSurface to s.surface, s.primary to s.surface, s.onPrimaryContainer to s.primaryContainer)) {
                    val ratio = ColorUtils.calculateContrast(ink.toArgb(), ground.toArgb())
                    assertTrue("$look dark=$dark: $ratio", ratio >= 4.5)
                }
            }
        }
    }
}
