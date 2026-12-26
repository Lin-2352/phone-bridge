package dev.phonebridge.app

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import kotlin.coroutines.CoroutineContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

private const val TAG = "PhoneBridge"

/** Sends [text] to [peer] and records it. False, with a notification saying why, if it did not leave. */
suspend fun deliverText(app: Context, node: PbNode, peer: PbPeer, text: String, isLink: Boolean, onProblem: (String) -> Unit = {}): Boolean {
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
        onProblem(p.text)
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

    /** Sends the draft for [peerId] and empties the box; the message stands in the [Outbox] meanwhile. */
    fun send(ctx: Context, peerId: String) {
        val text = of[peerId]?.trimEnd().orEmpty()
        if (text.isBlank()) return
        val app = ctx.applicationContext
        // Stored as unsent before the draft goes: a process killed in between keeps the text twice, never not at all.
        Outbox.send(app, peerId, text, Timeline.historyOn.value, deliver = deliverTo(app, peerId, text))
        set(app, peerId, "")
    }
}

/** [deliverText] as the [Outbox] wants it: null when the message left, else why it did not. */
fun deliverTo(app: Context, peerId: String, text: String): suspend () -> String? = {
    val to = OutgoingShare.target(app, peerId)
    var why: String? = null
    if (to == null || !deliverText(app, to.first, to.second, text, isLink = false) { why = it }) why ?: "Not connected" else null
}

/** A typed message on its way. [problem] says why it did not leave. */
data class Outgoing(val id: Long, val peerId: String, val text: String, val sent: Boolean = false, val problem: String? = null) {
    val line: String get() = problem ?: if (sent) "Sent" else "Sending…"
}

/**
 * The messages the conversation shows before History has them. What has not left is also written to its own store, so a
 * stopped process loses nothing. Never logged. Changed on the main thread only.
 */
object Outbox {
    val items = mutableStateListOf<Outgoing>()
    private var nextId = 0L

    private fun store(ctx: Context) = ctx.getSharedPreferences("unsent", Context.MODE_PRIVATE)

    private fun save(ctx: Context) {
        val e = store(ctx).edit().clear()
        for (m in items) if (!m.sent) e.putString("${m.id}/${m.peerId}", m.text)
        e.apply()
    }

    /** What an earlier run could not send, for the PCs still paired. */
    fun load(ctx: Context) {
        val paired = (Bridge.node?.peers() ?: Prefs(ctx).knownPcs).map { it.id }.toSet()
        val kept = store(ctx).all.entries
            .map { Outgoing(it.key.substringBefore('/').toLong(), it.key.substringAfter('/'), it.value as String, problem = "Not sent. $APP_NAME stopped") }
            .filter { m -> m.peerId in paired && items.none { it.id == m.id } }
            .sortedBy { it.id }
        items.addAll(kept)
        nextId = maxOf(nextId, items.maxOfOrNull { it.id + 1 } ?: 0L)
        save(ctx)
    }

    /** Lists [text] at once, then sends it with [deliver]. */
    fun send(
        ctx: Context,
        peerId: String,
        text: String,
        historyOn: Boolean,
        scope: CoroutineScope = Bridge.scope,
        on: CoroutineContext = Dispatchers.Main,
        deliver: suspend () -> String?,
    ): Job {
        val m = Outgoing(nextId++, peerId, text)
        items.add(m)
        save(ctx)
        return scope.launch {
            val why = deliver()
            withContext(on) {
                // Gone meanwhile: its PC was removed, or the person took it back.
                val i = items.indexOfFirst { it.id == m.id }
                if (i < 0) return@withContext
                // With history on, the entry History just got stands for a sent one.
                if (why == null && historyOn) items.removeAt(i) else items[i] = m.copy(sent = why == null, problem = why)
                save(ctx)
            }
        }
    }

    fun retry(
        ctx: Context,
        m: Outgoing,
        historyOn: Boolean,
        scope: CoroutineScope = Bridge.scope,
        on: CoroutineContext = Dispatchers.Main,
        deliver: suspend () -> String?,
    ): Job {
        remove(ctx, m)
        return send(ctx, m.peerId, m.text, historyOn, scope, on, deliver)
    }

    fun remove(ctx: Context, m: Outgoing) {
        items.removeAll { it.id == m.id }
        save(ctx)
    }

    /** A PC was removed: its messages leave the screen and the store. */
    fun keepOnly(ctx: Context, peerIds: List<String>) {
        // A removal made on the PC is heard on the events thread.
        val drop = { items.removeAll { it.peerId !in peerIds }; Unit }
        if (Looper.myLooper() == Looper.getMainLooper()) drop() else Handler(Looper.getMainLooper()).post(drop)
        // By key, not from [items]: what was never loaded into memory must stay.
        val e = store(ctx).edit()
        store(ctx).all.keys.filter { it.substringAfter('/') !in peerIds }.forEach { e.remove(it) }
        e.apply()
    }

    fun forgetAll(ctx: Context) {
        items.clear()
        store(ctx).edit().clear().apply()
    }
}
