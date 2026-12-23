package dev.phonebridge.app

import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.shareDialogModel
import kotlinx.coroutines.launch

/** The text to send from a selection, whole; null when there is nothing to send. */
fun selectedTextToSend(selected: CharSequence?): String? = selected?.toString()?.takeIf { it.isNotBlank() }

/**
 * "Send to PC" in the text-selection menu of any app (ACTION_PROCESS_TEXT). Android lets only the focused app read
 * the clipboard, so a copy in another app cannot reach the PC by itself; this sends the selected text directly.
 * Any app can start it with any text, so it asks first, as a share does ([shareNeedsConfirm]).
 */
class ProcessTextActivity : FragmentActivity() {
    /** Send or Cancel was tapped: a second tap must not send again. */
    private var decided = false

    /** A tap that went through another app's overlay is not a decision. */
    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean =
        if (isObscured(ev.flags)) true else super.dispatchTouchEvent(ev)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = selectedTextToSend(intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT))
        val prefs = Prefs(this)
        val why = if (text == null) "Nothing selected to send" else wakeForTap(this)
        if (text == null || why != null) {
            Toast.makeText(this, why, Toast.LENGTH_LONG).show()
            finish()
            return
        }
        lifecycleScope.launch {
            // Right after Android stopped Relay the PC list is not there yet: without it the question names no PC
            // and "Send without confirming" is ignored.
            Bridge.awaitNode()
            ask(text, prefs, fresh = savedInstanceState == null)
        }
    }

    private fun ask(text: String, prefs: Prefs, fresh: Boolean) {
        // A recreated window (rotation) shows the question again rather than sending twice.
        if (fresh && !shareNeedsConfirm(prefs.sendWithoutConfirm, phoneLocked(this), Bridge.defaultPeer(this) != null)) {
            send(text)
            return
        }
        SecureWindow.apply(this)
        ThemeChoice.loadFrom(prefs)
        setContent {
            RelayTheme {
                val peers = Bridge.node?.peers().orEmpty()
                val names = dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
                RelayDialog(
                    title = shareDialogModel(peers, null, names, defaultId = Bridge.defaultPeer(this)?.id).title,
                    onDismissRequest = { decided = true; finish() },
                    confirmText = "Send",
                    onConfirm = { send(text) },
                    dismissText = "Cancel",
                ) {
                    IgnoreObscuredTouches()
                    Text(sharePreview(text, emptyList()), style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }

    private fun send(text: String) {
        if (decided) return
        decided = true
        val app = applicationContext
        Toast.makeText(this, "Sending to your PC", Toast.LENGTH_SHORT).show()
        Bridge.scope.launch {
            val problem = sendClipText(app, text, sensitive = false)
            if (problem != null) notifyInfo(app, "Couldn't send the text", problem)
        }
        finish()
    }
}
