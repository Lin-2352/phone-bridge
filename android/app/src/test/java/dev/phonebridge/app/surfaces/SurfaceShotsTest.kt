package dev.phonebridge.app.surfaces

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.res.Configuration
import android.view.View
import android.view.View.MeasureSpec
import android.widget.FrameLayout
import android.widget.RemoteViews
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.glance.appwidget.ExperimentalGlanceRemoteViewsApi
import androidx.glance.appwidget.GlanceRemoteViews
import androidx.test.core.app.ApplicationProvider
import com.github.takahirom.roborazzi.captureRoboImage
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.CH_CONTROL
import dev.phonebridge.app.CH_EVENTS
import dev.phonebridge.app.CH_PROGRESS
import dev.phonebridge.app.EventNotes
import dev.phonebridge.app.notifyCamera
import dev.phonebridge.app.notifySharing
import dev.phonebridge.app.widget.RelayWidget
import kotlinx.coroutines.runBlocking
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode

/** The widget as the launcher would inflate it, at [size], in light or dark and at [font] scale. */
@OptIn(ExperimentalGlanceRemoteViewsApi::class)
internal fun widgetView(size: DpSize, dark: Boolean = false, font: Float = 1f): View {
    val base = ApplicationProvider.getApplicationContext<Context>()
    val config = Configuration(base.resources.configuration).apply {
        uiMode = (uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
            if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        fontScale = font
    }
    val ctx = base.createConfigurationContext(config)
    val views = runBlocking { GlanceRemoteViews().compose(ctx, size) { RelayWidget().Face(ctx) }.remoteViews }
    return laidOut(ctx, views, size.width.value, size.height.value)
}

/** [views] inflated and measured at [widthDp] by [heightDp] (null: as tall as it wants). */
internal fun laidOut(ctx: Context, views: RemoteViews, widthDp: Float, heightDp: Float?): View {
    val d = ctx.resources.displayMetrics.density
    val host = FrameLayout(ctx)
    host.addView(views.apply(ctx, host))
    val w = MeasureSpec.makeMeasureSpec((widthDp * d).toInt(), MeasureSpec.EXACTLY)
    val h = if (heightDp == null) MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED) else MeasureSpec.makeMeasureSpec((heightDp * d).toInt(), MeasureSpec.EXACTLY)
    host.measure(w, h)
    host.layout(0, 0, host.measuredWidth, host.measuredHeight)
    return host
}

private fun View.shot(path: String) {
    val b = android.graphics.Bitmap.createBitmap(width, height, android.graphics.Bitmap.Config.ARGB_8888)
    // The shade and the home screen behind are not ours: white or black stands in for them.
    val night = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    val c = android.graphics.Canvas(b)
    c.drawColor(if (night) android.graphics.Color.BLACK else android.graphics.Color.WHITE)
    draw(c)
    b.captureRoboImage(path)
}

/**
 * Review pictures of what Relay shows outside its own window, with invented data, written only when `RELAY_SHOTS`
 * names a folder.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class SurfaceShotsTest {
    private val ctx get() = ApplicationProvider.getApplicationContext<android.app.Application>()

    /** The list is the process's: what is left in it would be another test's rows. */
    @org.junit.After fun forget() = dev.phonebridge.app.ui.Transfers.items.clear()

    @Test
    fun widget() {
        val dir = System.getenv("RELAY_SHOTS")
        assumeTrue(dir != null)
        Bridge.running.value = true
        for ((name, size) in listOf("small" to DpSize(110.dp, 64.dp), "large" to DpSize(160.dp, 84.dp), "narrow-large" to DpSize(110.dp, 84.dp))) {
            for (dark in listOf(false, true)) widgetView(size, dark).shot("$dir/widget-$name-${if (dark) "dark" else "light"}.png")
        }
        widgetView(DpSize(160.dp, 84.dp), font = 2f).shot("$dir/widget-large-font200.png")
        // The widget list's preview (res/drawable-nodpi/widget_preview.png): a connected PC, invented.
        Bridge.nodeReady.value = true
        Bridge.linked.value = "Desk PC"
        Bridge.pcs.value = dev.phonebridge.app.Pcs(names = mapOf("a" to "Desk PC"), defaultId = "a")
        Bridge.links.value = mapOf("a" to dev.phonebridge.app.PcLink(dev.phonebridge.app.LinkState.Connected))
        widgetView(DpSize(240.dp, 84.dp)).shot("$dir/widget-preview.png")
        Bridge.links.value = emptyMap()
        Bridge.pcs.value = dev.phonebridge.app.Pcs()
        Bridge.linked.value = null
        Bridge.nodeReady.value = false
        Bridge.node = object : uniffi.pb_ffi.PbNode(uniffi.pb_ffi.NoHandle) {
            override fun peers() = listOf(uniffi.pb_ffi.PbPeer("a", "Desk PC", "f1"), uniffi.pb_ffi.PbPeer("b", "Galaxy", "f2"))
            override fun discoveryActive() = true
        }
        widgetView(DpSize(160.dp, 84.dp)).shot("$dir/widget-two-pcs.png")
        Bridge.node = null
        Bridge.running.value = false
    }

    @Test
    fun shortcut_icons() {
        val dir = System.getenv("RELAY_SHOTS")
        assumeTrue(dir != null)
        val row = android.widget.LinearLayout(ctx)
        for (n in listOf("clipboard", "file", "touchpad", "pair")) {
            val id = ctx.resources.getIdentifier("ic_shortcut_$n", "drawable", ctx.packageName)
            row.addView(android.widget.ImageView(ctx).apply { setImageDrawable(ctx.getDrawable(id)) }, 144, 144)
        }
        row.measure(MeasureSpec.makeMeasureSpec(576, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(144, MeasureSpec.EXACTLY))
        row.layout(0, 0, 576, 144)
        row.shot("$dir/shortcuts.png")
    }

    @Test
    fun notifications_light() = notifications("light")

    @Test
    @Config(qualifiers = "w412dp-h900dp-night-xhdpi")
    fun notifications_dark() = notifications("dark")

    private fun notifications(mode: String) {
        val dir = System.getenv("RELAY_SHOTS")
        assumeTrue(dir != null)
        val nm = ctx.getSystemService(NotificationManager::class.java)
        for (ch in listOf(CH_EVENTS, CH_CONTROL, CH_PROGRESS)) nm.createNotificationChannel(NotificationChannel(ch, ch, NotificationManager.IMPORTANCE_DEFAULT))
        val notes = EventNotes(ctx)
        val uri = android.net.Uri.parse("content://invented/1")
        notes.file("Desk PC", "Quarterly planning notes with a rather long name, second draft.pdf", 2_400_000u, uri, "application/pdf", "Downloads/Relay")
        notes.link("Desk PC", "https://example.com/a/rather/long/path/that/goes/on/and/on?q=relay")
        notes.clip("Desk PC", "Meet at the north door at half past six", false)
        notes.simple("A file from Desk PC did not arrive", "The link dropped. Send it again from the PC")
        notifyCamera(ctx, "Desk PC")
        notifySharing(ctx, "Desk PC")
        repeat(8) { notes.file("Galaxy", "picture $it.jpg", 2_400_000u, uri, "image/jpeg", "Downloads/Relay") }
        val svc = org.robolectric.Robolectric.buildService(dev.phonebridge.app.PbService::class.java).get()
        val asks = dev.phonebridge.app.PcAsks(svc, notes)
        asks.offer(uniffi.pb_ffi.PbEvent.IncomingOffer(1u, "Desk PC", "a", "Holiday plan.pdf", 2_400_000u))
        asks.control(uniffi.pb_ffi.PbEvent.ControlRequest(2u, "Desk PC", "a"))
        dev.phonebridge.app.ui.Transfers.feed(dev.phonebridge.app.ui.TransferSignal.Progress(1, "a", "Desk PC", "Holiday plan.pdf", 500, 1000, true, android.os.SystemClock.elapsedRealtime()))
        dev.phonebridge.app.TransferNotes.show(ctx, incoming = true)
        nm.activeNotifications.sortedBy { it.id }.forEachIndexed { i, posted -> picture(posted.notification, "$dir/note-$i-$mode") }
    }

    private fun picture(n: Notification, path: String) {
        val b = Notification.Builder.recoverBuilder(ctx, n)
        laidOut(ctx, b.createContentView(), 380f, null).shot("$path.png")
        b.createBigContentView()?.let { laidOut(ctx, it, 380f, null).shot("$path-open.png") }
    }
}
