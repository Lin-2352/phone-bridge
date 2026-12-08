package dev.phonebridge.app.widget

import android.content.Context
import android.content.Intent
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import dev.phonebridge.app.Bridge
import kotlinx.coroutines.launch

/** The home-screen widget's entry point for the launcher. */
class RelayWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = RelayWidget()

    override fun onReceive(context: Context, intent: Intent) {
        // The staleness alarm (RelayWidget.scheduleStale): redraw from this process's real state.
        if (intent.action != RelayWidget.ACTION_STALE) return super.onReceive(context, intent)
        // Held open until drawn: a process the alarm woke is otherwise empty and may be killed first.
        val result = goAsync()
        val app = context.applicationContext
        Bridge.scope.launch {
            try {
                RelayWidget.redraw(app)
            } finally {
                result.finish()
            }
        }
    }
}
