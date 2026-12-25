package dev.phonebridge.app

import android.app.Activity
import android.app.PendingIntent
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.util.Log
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import dev.phonebridge.app.ui.DevicePickerSheet
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.pickerRows
import kotlinx.coroutines.launch

private const val TAG = "PhoneBridge"

/**
 * Quick Settings tile "Send clipboard": sends what is copied on the phone (a picture or text) to the PC.
 * Android lets only a focused app read the clipboard, so the tap opens [SendClipboardActivity].
 */
class SendClipTileService : TileService() {
    override fun onStartListening() {
        qsTile?.apply {
            state = Tile.STATE_INACTIVE
            if (Build.VERSION.SDK_INT >= 29) subtitle = dev.phonebridge.app.devices.tileSubtitle(Bridge.defaultLabel(this@SendClipTileService))
            updateTile()
        }
    }

    override fun onClick() {
        val i = Intent(this, SendClipboardActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 1, i, PendingIntent.FLAG_IMMUTABLE))
        } else {
            collapseAndStartLegacy(i)
        }
    }
}

/** The only form API 29..33 has; the PendingIntent one is API 34+. */
@android.annotation.SuppressLint("StartActivityAndCollapseDeprecated")
@Suppress("DEPRECATION")
private fun TileService.collapseAndStartLegacy(i: Intent) = startActivityAndCollapse(i)

/**
 * Lets the person pick which paired PC sends go to; the choice is the default everywhere (tile, widget, share).
 * Relay's own PC list, in the chosen look; dismissing it changes nothing.
 */
class ChoosePcActivity : FragmentActivity() {
    /** A PC was picked: the sheet stays until finish() lands, and a second tap must not pick again. */
    private var picked = false

    /** A tap that went through another app's overlay never picks. */
    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: android.os.Bundle?) {
        super.onCreate(savedInstanceState)
        wakeForTap(this)?.let {
            Toast.makeText(this, it, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        if (Bridge.node == null) {
            SecureWindow.apply(this)
            showStarting { finish() }
        }
        lifecycleScope.launch {
            val node = Bridge.awaitNode()
            if (isFinishing) return@launch
            if (node == null) Toast.makeText(this@ChoosePcActivity, "$APP_NAME couldn't start. Try again", Toast.LENGTH_LONG).show()
            show(node?.peers().orEmpty())
        }
    }

    private fun show(peers: List<uniffi.pb_ffi.PbPeer>) {
        if (peers.size < 2) {
            finish()
            return
        }
        val prefs = Prefs(this)
        // Covered taps are dropped, so other apps' overlays are hidden first (Android 12+), as on the consent screens.
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(prefs)
        val names = dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
        setContent {
            RelayTheme {
                val rows = pickerRows(
                    peers,
                    live = Bridge.links.value.filterValues { it.state == LinkState.Connected }.keys,
                    defaultId = Bridge.defaultPeer(this)?.id,
                    names = names,
                )
                DevicePickerSheet(
                    rows,
                    onPick = { id ->
                        if (!picked) {
                            picked = true
                            prefs.defaultPc = id
                            Bridge.pcsChanged(this)
                            PbService.refresh()
                            finish()
                        }
                    },
                    onDismiss = { finish() },
                    title = "PC to send to by default",
                )
            }
        }
    }
}

/** Why the tile does not send what is copied (null: it may). Private content stays unless the person shares it. */
fun clipTileRefusal(sensitive: Boolean, sendSensitive: Boolean): String? =
    if (sensitive && !sendSensitive) "Not sent: Passwords and codes is off" else null

/** Reads the clipboard once it has focus, sends it to the PC and disappears. */
class SendClipboardActivity : Activity() {
    private var done = false

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || done) return
        done = true
        val app = applicationContext
        val clip = getSystemService(ClipboardManager::class.java).primaryClip
        val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        val uri = item?.uri
        val isImage = clip?.description?.hasMimeType("image/*") == true && uri != null
        val text = if (isImage) null else item?.text?.toString()
        val sensitive = clip?.description?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true
        val refusal = clipTileRefusal(sensitive, Prefs(this).sendSensitive)
        val off = wakeForTap(this)
        when {
            off != null -> Toast.makeText(this, off, Toast.LENGTH_LONG).show()
            !isImage && text.isNullOrEmpty() ->
                Toast.makeText(this, "Nothing copied to send", Toast.LENGTH_SHORT).show()
            refusal != null -> Toast.makeText(this, refusal, Toast.LENGTH_LONG).show()
            else -> {
                Toast.makeText(this, if (isImage) "Sending picture to your PC" else "Sending to your PC", Toast.LENGTH_SHORT).show()
                // The clipboard's picture grant ends with this activity: open it now, read it off the main thread.
                val stream = if (isImage) runCatching { contentResolver.openInputStream(uri!!) }.getOrNull() else null
                Bridge.scope.launch {
                    val bytes = stream?.let { ClipImages.readPicture(it) }
                    val problem = when {
                        isImage && bytes == null -> imageSendNotice(null)
                        isImage -> ClipImages.sendBytes(app, bytes!!)
                        else -> sendClipText(app, text!!, sensitive)
                    }
                    if (problem != null) notifyInfo(app, "Couldn't send the clipboard", problem)
                }
            }
        }
        finish()
    }
}

/** A PC that does not share its clipboard with this phone refuses the copy; no way of sending one calls that sent. */
const val CLIP_REFUSED = "Your PC didn't take the copy. Turn on Share clipboard for this phone on the PC"

/** The failure's words for a refusal (pb-transport `Error::Declined`, pinned by a test there). */
fun refusedByPc(t: Throwable): Boolean = t.message?.contains("the other device declined") == true

/** Sends text to the default PC as a clipboard update; null when it went, else what to tell the user. */
suspend fun sendClipText(app: Context, text: String, sensitive: Boolean): String? {
    if (clipTooLong(text)) return CLIP_TOO_LONG
    val node = Bridge.awaitNode() ?: return "$APP_NAME is not running"
    val peer = Bridge.defaultPeer(app) ?: return "No PC paired. Pair a PC in $APP_NAME first"
    val name = Bridge.shownName(peer.id, peer.name)
    return try {
        node.sendClipboard(peer.id, text, sensitive)
        Log.i(TAG, "SENDCLIP text to ${peer.name}")
        Bridge.attemptDone(app, reached = true)
        Timeline.add(clipTextEntry(name, text, sensitive = sensitive).copy(said = text.takeUnless { sensitive }))
        null
    } catch (t: Throwable) {
        Log.e(TAG, "SENDCLIP failed: $t")
        // A refusal is an answer: the PC was reached.
        Bridge.attemptDone(app, reached = refusedByPc(t))
        if (refusedByPc(t)) CLIP_REFUSED else outdatedText(t.message, name) ?: "$name did not receive it"
    }
}

