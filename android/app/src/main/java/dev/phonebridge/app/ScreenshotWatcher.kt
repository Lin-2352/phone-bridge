package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.database.ContentObserver
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.provider.MediaStore
import android.util.Log
import kotlinx.coroutines.launch

private const val TAG = "PhoneBridge"

/** The notice of a screenshot that did not go, one per screenshot. */
private const val NOTE_TAG = "screenshot"

/** Nothing is watched while Relay is off: opening the app or a settings row must not start it again. */
fun screenshotWatchWanted(enabled: Boolean, switchOn: Boolean, access: Boolean): Boolean = enabled && switchOn && access

/**
 * Sends each new screenshot to the PC. Started by the service while Relay is on, the user's
 * switch is on, Android's picture access is granted and the node runs; it watches
 * the gallery index and only acts on rows [isScreenshot] accepts.
 */
object ScreenshotWatcher {
    private var thread: HandlerThread? = null
    private var observer: ContentObserver? = null
    private var seen = emptyList<Long>()

    /** Start or stop to match [Prefs.enabled], [Prefs.shareScreenshots] and the access Android has granted. */
    @Synchronized
    fun sync(ctx: Context) {
        val app = ctx.applicationContext
        val prefs = Prefs(app)
        val want = screenshotWatchWanted(prefs.enabled, prefs.shareScreenshots, ClipImages.hasImageAccess(app))
        if (want && observer == null) start(app)
        if (!want && observer != null) stop(app)
    }

    @Synchronized
    fun stop(ctx: Context) {
        observer?.let { ctx.applicationContext.contentResolver.unregisterContentObserver(it) }
        observer = null
        thread?.quitSafely()
        thread = null
    }

    private fun start(app: Context) {
        val t = HandlerThread("screenshots").apply { start() }
        val obs = object : ContentObserver(Handler(t.looper)) {
            override fun onChange(selfChange: Boolean) = check(app)
        }
        app.contentResolver.registerContentObserver(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, true, obs)
        thread = t
        observer = obs
        Log.i(TAG, "SCREENSHOTS watching")
    }

    @Synchronized
    internal fun check(app: Context) {
        val cols = arrayOf(
            MediaStore.Images.Media._ID,
            MediaStore.Images.Media.RELATIVE_PATH,
            MediaStore.Images.Media.DISPLAY_NAME,
            MediaStore.Images.Media.DATE_ADDED,
            MediaStore.Images.Media.IS_PENDING,
            MediaStore.Images.Media.SIZE,
        )
        val rows = mutableListOf<MediaRow>()
        val now = System.currentTimeMillis() / 1000
        // Only what was added just now: the gallery changes often and can hold tens of thousands of pictures.
        val recent = "${MediaStore.Images.Media.DATE_ADDED} >= ?"
        val since = arrayOf((now - RECENT_SECONDS).toString())
        runCatching {
            app.contentResolver.query(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, cols, recent, since, "${MediaStore.Images.Media.DATE_ADDED} DESC")?.use { c ->
                while (c.moveToNext() && rows.size < 5) {
                    rows += MediaRow(c.getLong(0), c.getString(1), c.getString(2), c.getLong(3), c.getInt(4) != 0, c.getLong(5))
                }
            }
        }.onFailure { Log.e(TAG, "SCREENSHOTS query failed: $it") }
        for (row in rows) {
            val handled = seen.toSet()
            if (isScreenshot(row, now, handled)) {
                seen = rememberSeen(seen, row.id)
                send(app, Uri.withAppendedPath(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, row.id.toString()), row.id)
            } else if (isOversizeScreenshot(row, now, handled)) {
                seen = rememberSeen(seen, row.id)
                notice(app, row.id, imageSendNotice("too large"), retry = null)
            }
        }
    }

    /** Sends the screenshot at [uri]; when it did not go, a notice says so, with a way to try again. */
    fun send(app: Context, uri: Uri, id: Long) {
        Bridge.scope.launch {
            val problem = ClipImages.send(app, uri)
            Log.i(TAG, "SCREENSHOTS ${problem ?: "sent"}")
            if (problem == null) app.getSystemService(NotificationManager::class.java).cancel(NOTE_TAG, id.toInt())
            else notice(app, id, problem, retry = uri)
        }
    }

    private fun notice(app: Context, id: Long, text: String, retry: Uri?) {
        val action = retry?.let {
            val again = Intent(app, TransferReceiver::class.java).setData(it).putExtra("do", "screenshot").putExtra("shot", id)
            val tap = PendingIntent.getBroadcast(app, id.toInt(), again, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            Notification.Action.Builder(null, "Retry", tap).build()
        }
        notifyInfo(app, "Screenshot not sent", text, NOTE_TAG, id.toInt(), action)
    }
}
