package dev.phonebridge.app

import android.content.Context
import android.util.Log
import androidx.compose.runtime.mutableStateMapOf
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

private const val TAG = "PhoneBridge"

/** Sends [text] to [peer] and records it. False, with a notification saying why, if it did not leave. */
suspend fun deliverText(app: Context, node: PbNode, peer: PbPeer, text: String, isLink: Boolean): Boolean {
    val pc = Bridge.pcs.value.name(peer.id) ?: peer.name
    return try {
        node.sendText(peer.id, text, isLink)
        Log.i(TAG, "SHARE sent ${if (isLink) "link" else "text"} to ${peer.name}")
        Bridge.attemptDone(app, reached = true)
        AppLog.event("events", "share_sent", "kind" to if (isLink) "link" else "text", "chars" to text.length)
        Timeline.add((if (isLink) linkEntry(pc, text) else clipTextEntry(pc, text)).copy(said = text))
        true
    } catch (t: Throwable) {
        Log.e(TAG, "SHARE text failed: $t")
        val p = sendProblem(t.message.orEmpty(), pc, if (isLink) "the link" else "the text", LanRoute.fact)
        if (!p.reached) Bridge.attemptDone(app, reached = false)
        AppLog.event("events", "share_failed", "kind" to if (isLink) "link" else "text", "type" to t.javaClass.simpleName)
        notifyInfo(app, if (isLink) "Couldn't send the link" else "Couldn't send the text", p.text)
        false
    }
}

/** What is being typed to each PC (by its id); it outlives the screen. */
object Drafts {
    val of = mutableStateMapOf<String, String>()

    /** Sends the draft for [peerId] and empties the box; one that could not leave comes back. */
    fun send(ctx: Context, peerId: String) {
        val text = of[peerId]?.trimEnd().orEmpty()
        if (text.isBlank()) return
        of.remove(peerId)
        val app = ctx.applicationContext
        Bridge.scope.launch {
            val to = OutgoingShare.target(app, peerId)
            val sent = to != null && deliverText(app, to.first, to.second, text, isLink = false)
            if (!sent && of[peerId].isNullOrEmpty()) of[peerId] = text
        }
    }
}
