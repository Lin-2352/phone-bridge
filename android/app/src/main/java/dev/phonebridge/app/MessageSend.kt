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

/** What is being typed to each PC (by its id); it outlives the screen and the process. Never logged. */
object Drafts {
    val of = mutableStateMapOf<String, String>()

    fun set(ctx: Context, peerId: String, text: String) {
        if (text.isEmpty()) of.remove(peerId) else of[peerId] = text
        Prefs(ctx).setDraft(peerId, text)
    }

    /** What an earlier run left typed. */
    fun load(ctx: Context) {
        for ((id, text) in Prefs(ctx).drafts()) of.getOrPut(id) { text }
    }

    /** [text] could not leave: it goes back in front of whatever was typed meanwhile. */
    fun failed(ctx: Context, peerId: String, text: String) {
        // The PC may have been removed while the send ran: nothing is written for it again.
        if ((Bridge.node?.peers() ?: Prefs(ctx).knownPcs).none { it.id == peerId }) return
        val typed = of[peerId].orEmpty()
        set(ctx, peerId, if (typed.isEmpty()) text else "$text\n$typed")
    }

    /** Sends the draft for [peerId] and empties the box; one that could not leave comes back. */
    fun send(ctx: Context, peerId: String) {
        val text = of[peerId]?.trimEnd().orEmpty()
        if (text.isBlank()) return
        val app = ctx.applicationContext
        set(app, peerId, "")
        Bridge.scope.launch {
            val to = OutgoingShare.target(app, peerId)
            val sent = to != null && deliverText(app, to.first, to.second, text, isLink = false)
            // On the main thread, where typing happens: the two never overwrite each other.
            if (!sent) kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main) { failed(app, peerId, text) }
        }
    }
}
