package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent

/**
 * Share notices and questions with no service behind them are stale: nothing is shared and nothing can answer. Run by a
 * new service, a service that stops or was refused the foreground, and recovery when no service is coming.
 */
fun clearStaleSharing(ctx: Context) {
    val nm = ctx.getSystemService(NotificationManager::class.java)
    SHARE_NOTICE_IDS.forEach { nm.cancel(it) }
    // Questions of the old process can no longer be answered (each has its own id now, e7).
    runCatching { nm.activeNotifications.filter { isAskNoteId(it.id) || it.notification.extras.getBoolean(OFFER_EXTRA) }.forEach { nm.cancel(it.id) } }
}

/** A tap on a share's notice shows Relay, where the share has its row and its Stop. */
fun openRelay(ctx: Context): PendingIntent = PendingIntent.getActivity(
    ctx, 48, Intent(ctx, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE,
)

/** A sentence that is cut on one line opens to show all of it. [expanded] adds what the title may cut. */
fun Notification.Builder.expanding(text: CharSequence, expanded: CharSequence = text): Notification.Builder =
    setContentText(text).setStyle(Notification.BigTextStyle().bigText(expanded))

/** Shown while a PC uses this camera. */
fun notifyCamera(ctx: Context, peer: String?, reconnecting: Boolean = false) {
    val nm = ctx.getSystemService(NotificationManager::class.java)
    if (peer == null) {
        nm.cancel(CAMERA_SHARE_ID)
        return
    }
    fun action(what: String, code: Int) = PendingIntent.getBroadcast(
        ctx, code, Intent(ctx, CameraReceiver::class.java).putExtra("do", what),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    val n = Notification.Builder(ctx, askChannel(nm))
        .setSmallIcon(R.drawable.ic_stat_bridge)
        .setContentTitle(cameraShareTitle(peer, reconnecting))
        .expanding(if (reconnecting) "The link dropped. Nothing is being sent" else "Your camera is a webcam on that PC")
        .setOngoing(true)
        .addAction(Notification.Action.Builder(null, "Stop", action("stop", 52)).build())
        .addAction(Notification.Action.Builder(null, "Switch lens", action("lens", 53)).build())
        .setContentIntent(openRelay(ctx))
        .build()
    nm.notify(CAMERA_SHARE_ID, n)
}

/** The camera notice's title. */
fun cameraShareTitle(peer: String, reconnecting: Boolean): String =
    if (reconnecting) "Reconnecting the camera to $peer" else "Camera in use by $peer"

/** Shown while a PC sees this screen. */
fun notifySharing(ctx: Context, peer: String?) {
    val nm = ctx.getSystemService(NotificationManager::class.java)
    if (peer == null) {
        nm.cancel(SCREEN_SHARE_ID)
        return
    }
    fun action(what: String, code: Int) = PendingIntent.getBroadcast(
        ctx, code, Intent(ctx, ScreenReceiver::class.java).putExtra("do", what),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )
    val n = Notification.Builder(ctx, askChannel(nm))
        .setSmallIcon(R.drawable.ic_stat_bridge)
        // During the grace after a dropped link nothing is sent: it says "Reconnecting", not "Sharing" (e8).
        .setContentTitle(screenShareTitle(peer, reconnecting = ScreenShare.waiting.value))
        .expanding(screenShareText(ScreenShare.touchUsable(), ScreenShare.inputWasIgnored()))
        .setOngoing(true)
        .addAction(Notification.Action.Builder(null, "Stop", action("stop", 50)).build())
        .addAction(Notification.Action.Builder(null, "Restore brightness", action("bright", 51)).build())
        .setContentIntent(openRelay(ctx))
        .build()
    nm.notify(SCREEN_SHARE_ID, n)
}
