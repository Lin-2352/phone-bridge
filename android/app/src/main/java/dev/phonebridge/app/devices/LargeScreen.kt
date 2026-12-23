package dev.phonebridge.app.devices

import android.app.Activity
import android.net.Uri
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.ui.draganddrop.DragAndDropEvent
import androidx.compose.ui.draganddrop.DragAndDropTarget
import androidx.compose.ui.draganddrop.toAndroidDragEvent
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.OutgoingShare
import dev.phonebridge.app.openForSending
import dev.phonebridge.app.isOwnAuthority
import dev.phonebridge.app.isUnderTree
import kotlinx.coroutines.launch

/** A window this wide (in dp) or wider takes dropped files: tablets, foldables, desktop mode, split screen at full width. */
const val LARGE_SCREEN_DP = 600

fun isLargeScreen(widthDp: Int): Boolean = widthDp >= LARGE_SCREEN_DP

/**
 * Whether a dropped item may be sent. Only content from another app: never a raw path or web address, never this app's
 * own files, and never the save folder we hold access to (a drop must not send a received file back).
 */
fun dropAllowed(uri: String, pkg: String, saveTrees: List<String>): Boolean {
    if (!uri.startsWith("content://", ignoreCase = true)) return false
    val authority = uri.substring("content://".length).substringBefore('/')
    if (isOwnAuthority(authority, pkg)) return false
    return saveTrees.none { isUnderTree(uri, it) }
}

/** The dropped items that may be sent, in the order they were dropped. */
fun allowedDrops(uris: List<String>, pkg: String, saveTrees: List<String>): List<String> =
    uris.filter { dropAllowed(it, pkg, saveTrees) }

/** Receives files dragged in from another window on a large screen and sends them to the default PC. */
@OptIn(ExperimentalFoundationApi::class)
class DropReceiver(private val activity: Activity) : DragAndDropTarget {
    override fun onDrop(event: DragAndDropEvent): Boolean {
        val ev = event.toAndroidDragEvent()
        val clip = ev.clipData ?: return false
        val uris = (0 until clip.itemCount).mapNotNull { clip.getItemAt(it).uri?.toString() }
        val trees = activity.contentResolver.persistedUriPermissions.map { it.uri.toString() }
        val ok = allowedDrops(uris, activity.packageName, trees)
        if (ok.isEmpty()) return false
        val permissions = activity.requestDragAndDropPermissions(ev)
        val app = activity.applicationContext
        Bridge.scope.launch {
            // Off the main thread; the drop's permission is let go only once every file is open.
            val opened = try {
                ok.mapNotNull { openForSending(app.contentResolver, Uri.parse(it), app.cacheDir) }
            } finally {
                permissions?.release()
            }
            if (opened.isEmpty()) return@launch OutgoingShare.toast(app, "Couldn't read the dropped files")
            val to = OutgoingShare.target(app, null)
            if (to == null) opened.forEach { it.close() } else OutgoingShare.send(app, to.first, to.second, opened)
        }
        return true
    }
}
