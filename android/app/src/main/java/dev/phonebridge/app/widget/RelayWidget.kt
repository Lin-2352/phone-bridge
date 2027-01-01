package dev.phonebridge.app.widget

import dev.phonebridge.app.Spacing
import android.content.Context
import android.content.Intent
import android.util.Log
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.ColorFilter
import androidx.glance.GlanceModifier
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.semantics.contentDescription
import androidx.glance.semantics.semantics
import androidx.glance.layout.fillMaxHeight
import androidx.glance.layout.size
import androidx.glance.text.TextAlign
import androidx.glance.GlanceTheme
import androidx.glance.LocalSize
import androidx.glance.action.Action
import androidx.glance.action.ActionParameters
import androidx.glance.action.clickable
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.SizeMode
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.width
import androidx.glance.material3.ColorProviders
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.StarterActivity
import dev.phonebridge.app.setBridgeEnabled
import dev.phonebridge.app.MainActivity
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.R
import dev.phonebridge.app.SendClipboardActivity
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.lookOf
import dev.phonebridge.app.ui.widgetScheme
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "PhoneBridge"

/** "Turn off", the tile's own way; a broadcast is enough to stop the service. */
class TurnOff : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) = setBridgeEnabled(context, false)
}

/**
 * The 2 x 1 home-screen widget: the connection state (tap opens the app) over "Send clipboard",
 * "Send file" and "Turn off"; while Relay is off, over "Turn on" alone. State is read from [Bridge] at render time (never the node), so a process without the
 * service renders "Relay is off".
 */
class RelayWidget : GlanceAppWidget() {
    // Each size says whether there is room for words; the buttons take the height the status line leaves.
    override val sizeMode = SizeMode.Responsive((WIDTHS * HEIGHTS))

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        // The same rule as update(): this one runs only when a session starts, so it must not undo what update() armed.
        scheduleStale(context, widgetStaleAlarm(Bridge.running.value))
        // A process started for the widget has not loaded the look yet.
        ThemeChoice.look.intValue = Prefs(context).themeLook
        provideContent { Face(context) }
    }

    /** The themed widget, as the home screen and the review pictures draw it. */
    @Composable
    internal fun Face(ctx: Context) {
        // Observable, so a live session recolours when the look changes; light or dark follows the system.
        val look = lookOf(ThemeChoice.look.intValue)
        GlanceTheme(colors = ColorProviders(light = widgetScheme(look, false), dark = widgetScheme(look, true))) { Content(ctx) }
    }

    @Composable
    private fun Content(ctx: Context) {
        // The same answer as the status notification, tile and Home (relayStatus): "Starting" until the node is up.
        // The text names the default PC: the colour follows that PC's own link only (M8), never another PC's session.
        val connected = widgetHighlighted(Bridge.running.value, Bridge.defaultLink())
        val now = System.currentTimeMillis()
        val label = widgetLine(ctx)
        // "As of": a Connected drawn by a process that was killed later cannot be told from a live one otherwise.
        val asOf = if (Bridge.defaultLink() == dev.phonebridge.app.LinkState.Connected) java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(now)) else null
        val small = LocalSize.current.height < LARGE
        val font = ctx.resources.configuration.fontScale
        // Words need about 160 dp for two buttons at the usual text size; narrower than that they are glyphs.
        // Glance has no long-press, so with several PCs paired a small button opens the list, and takes its width.
        val several = Bridge.node?.peers().orEmpty().size > 1
        val chooser = chooserIsButton(LocalSize.current.width.value, several)
        val running = Bridge.running.value
        val off = offIsButton(LocalSize.current.width.value, several)
        val words = LocalSize.current.width >= (WORDS_DP * font).dp + (if (chooser) SIDE else 0.dp) + (if (off) SIDE else 0.dp)
        // The line grows with large text up to 1.3 times: past that it would leave the buttons nothing.
        val line = (if (small) 11f else 13f) * minOf(font, 1.3f) / font
        val pad = if (small) 0.dp else Spacing.xs
        Column(
            GlanceModifier.fillMaxSize().background(GlanceTheme.colors.surface).cornerRadius(16.dp)
                .clickable(actionStartActivity(Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)))
                .padding(horizontal = Spacing.xs, vertical = Spacing.xs),
        ) {
            Text(
                if (asOf != null && !small) "$label \u00b7 $asOf" else label,
                GlanceModifier.fillMaxWidth().padding(horizontal = Spacing.xs),
                style = TextStyle(
                    color = if (connected) GlanceTheme.colors.primary else GlanceTheme.colors.onSurface,
                    fontSize = line.sp,
                    fontWeight = FontWeight.Medium,
                ),
                maxLines = 1,
            )
            Spacer(GlanceModifier.height(pad))
            Row(GlanceModifier.fillMaxWidth().defaultWeight()) {
                if (!running) {
                    // The tile's own way in: a start from an activity, which also opens Relay if its keys are lost.
                    WidgetButton(
                        "Turn on", null, true,
                        actionStartActivity(Intent(ctx, StarterActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)),
                        GlanceModifier.defaultWeight(), "Turn on $APP_NAME",
                    )
                } else {
                    // Started exactly as the Quick Settings tile does: the activity reads the clipboard once focused.
                    WidgetButton(
                        "Send clipboard", R.drawable.ic_glyph_clipboard, words,
                        actionStartActivity(Intent(ctx, SendClipboardActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)),
                        GlanceModifier.defaultWeight(),
                    )
                    Spacer(GlanceModifier.width(Spacing.xs))
                    WidgetButton(
                        "Send file", R.drawable.ic_glyph_file, words,
                        actionStartActivity(Intent(ctx, PickFileActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)),
                        GlanceModifier.defaultWeight(),
                    )
                    if (chooser) {
                        Spacer(GlanceModifier.width(Spacing.xs))
                        Box(
                            GlanceModifier.width(48.dp).fillMaxHeight().background(GlanceTheme.colors.primaryContainer).cornerRadius(CAPSULE)
                                .semantics { contentDescription = "Choose PC" }
                                .clickable(actionStartActivity(Intent(ctx, dev.phonebridge.app.ChoosePcActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text("PC \u25be", style = TextStyle(color = GlanceTheme.colors.onPrimaryContainer, fontSize = 12.sp, fontWeight = FontWeight.Medium), maxLines = 1)
                        }
                    }
                    if (off) {
                        Spacer(GlanceModifier.width(Spacing.xs))
                        WidgetButton("Turn off", R.drawable.ic_glyph_power, false, actionRunCallback<TurnOff>(), GlanceModifier.width(48.dp), "Turn off $APP_NAME")
                    }
                }
            }
        }
    }

    @Composable
    private fun WidgetButton(label: String, glyph: Int?, words: Boolean, action: Action, modifier: GlanceModifier, said: String = label) {
        Box(
            modifier.fillMaxHeight().background(GlanceTheme.colors.primaryContainer).cornerRadius(CAPSULE)
                .semantics { contentDescription = said }
                .clickable(action),
            contentAlignment = Alignment.Center,
        ) {
            if (words) {
                Text(
                    label,
                    style = TextStyle(color = GlanceTheme.colors.onPrimaryContainer, fontSize = 12.sp, fontWeight = FontWeight.Medium, textAlign = TextAlign.Center),
                    maxLines = 2,
                )
            } else if (glyph != null) {
                Image(ImageProvider(glyph), contentDescription = null, modifier = GlanceModifier.size(24.dp), colorFilter = ColorFilter.tint(GlanceTheme.colors.onPrimaryContainer))
            }
        }
    }

    companion object {
        private val LARGE = 84.dp
        private val HEIGHTS = listOf(64.dp, LARGE)
        private val WIDTHS = listOf(110.dp, 160.dp, 240.dp)
        private const val WORDS_DP = 160
        /** A 48 dp button and its gap. */
        private val SIDE = 52.dp

        /** More than half of any height: the ends are round. */
        private val CAPSULE = 100.dp

        private operator fun List<androidx.compose.ui.unit.Dp>.times(heights: List<androidx.compose.ui.unit.Dp>) =
            flatMap { w -> heights.map { DpSize(w, it) } }.toSet()
        private val pending = AtomicBoolean(false)

        /** Broadcast to [RelayWidgetReceiver] by the staleness alarm. */
        const val ACTION_STALE = "dev.phonebridge.app.WIDGET_STALE"
        private const val STALE_MS = 3 * 60_000L

        /**
         * While the widget shows a running Relay ([widgetStaleAlarm]), an inexact alarm redraws it every few
         * minutes: a live process repaints the same thing, a killed one comes back as "Relay is off". Cancelled
         * otherwise, and when no widget is placed (a dead process is not started for nothing).
         */
        private fun scheduleStale(ctx: Context, wanted: Boolean) = runCatching {
            val am = ctx.getSystemService(android.app.AlarmManager::class.java)
            val pi = android.app.PendingIntent.getBroadcast(
                ctx, 0, Intent(ctx, RelayWidgetReceiver::class.java).setAction(ACTION_STALE),
                android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val placed = runCatching {
                android.appwidget.AppWidgetManager.getInstance(ctx)
                    .getAppWidgetIds(android.content.ComponentName(ctx, RelayWidgetReceiver::class.java)).isNotEmpty()
            }.getOrDefault(true)
            if (wanted && placed) am.set(android.app.AlarmManager.RTC, System.currentTimeMillis() + STALE_MS, pi) else am.cancel(pi)
        }.onFailure { Log.e(TAG, "WIDGET stale alarm failed: $it") }

        /**
         * Redraws every placed widget after a connection state change. A burst (a start sets running,
         * the node and the PC name) coalesces into one redraw, off the main thread, on the process-wide
         * scope so the "off" redraw from the service's onDestroy still runs.
         */
        fun update(ctx: Context) {
            val app = ctx.applicationContext
            if (!pending.compareAndSet(false, true)) return
            Bridge.scope.launch {
                delay(300)
                // Cleared before the redraw reads the state: a change from now on schedules another one.
                pending.set(false)
                redraw(app)
            }
        }

        /** One redraw of every placed widget from this process's state. */
        suspend fun redraw(app: Context) {
            // Here, not only in provideGlance: updateAll on a live Glance session recomposes without calling it,
            // so what is drawn now could otherwise outlive a killed process with no alarm to correct it.
            scheduleStale(app, widgetStaleAlarm(Bridge.running.value))
            runCatching { RelayWidget().updateAll(app) }.onFailure { Log.e(TAG, "WIDGET update failed: $it") }
        }
    }
}
