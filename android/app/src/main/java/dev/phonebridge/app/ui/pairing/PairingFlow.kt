package dev.phonebridge.app.ui.pairing

import android.content.Context
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.AppLog
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.PbService
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.setBridgeEnabled
import dev.phonebridge.app.startsOnOpen
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.pb_ffi.PbException

private const val TAG = "PhoneBridge"

/**
 * Where pairing is, for the UI: nothing, contacting the PC (with a start time), waiting for the answer on the PC after
 * the user's own yes, or a failure to explain.
 */
sealed interface PairPhase {
    data object Idle : PairPhase
    data class Joining(val startedAt: Long) : PairPhase
    data object Confirming : PairPhase
    data class Failed(val text: String) : PairPhase
}

/**
 * Pairing, both steps, over the [Bridge] node: [start] joins with the scanned code and shows the code check
 * ([Bridge.sas]); [confirm] sends the user's answer. Unlike a bare call it can be cancelled, gives up after
 * [JOIN_LIMIT_MS] (longer than the transport's own dial and handshake waits, so the real error shows first),
 * ignores a second scan while one is running, and reports failures as sentences with a next step.
 */
object PairingFlow {
    /** Dial (15 s) plus the handshake (20 s) in pb-transport, and a little. */
    const val JOIN_LIMIT_MS = 40_000L

    val phase = mutableStateOf<PairPhase>(PairPhase.Idle)
    /** The PC just paired, until the person has said what to share with it: nothing is shared before that. */
    val added = mutableStateOf<String?>(null)
    @Volatile private var job: Job? = null
    private val lock = Any()
    /** Bumped by every start and cancel: an attempt whose number is out of date has been given up. */
    private var gen = 0
    @Volatile private var appCtx: Context? = null
    private fun vpnNow() = dev.phonebridge.app.LanRoute.fact

    /** Join with a scanned or typed [code]; the progress shows at once. A second call while joining is ignored. */
    fun start(ctx: Context, code: String) {
        synchronized(lock) {
            if (phase.value is PairPhase.Joining || phase.value is PairPhase.Confirming) return
            appCtx = ctx.applicationContext
            phase.value = PairPhase.Joining(SystemClock.elapsedRealtime())
            val g = ++gen
            // Pairing needs Relay on, and whoever scans a code wants to pair: it is turned on here, not refused after the scan.
            if (!Bridge.shownOn() && startsOnOpen(true, Prefs(ctx).identityLost)) setBridgeEnabled(ctx, true)
            job = Bridge.scope.launch { join(code, g) }
        }
    }

    /** The user gave up waiting: the attempt is dropped, and a code check that arrives later is refused. */
    fun cancel() {
        synchronized(lock) {
            if (phase.value is PairPhase.Confirming) {
                // The waiting [confirm] ends by itself and, seeing this, says nothing.
                phase.value = PairPhase.Idle
                AppLog.event("events", "pair_step", "step" to "wait_cancelled")
                runCatching { Bridge.node?.cancelPairing() }
                return
            }
            if (phase.value !is PairPhase.Joining) return
            gen++
            job?.cancel()
            job = null
            phase.value = PairPhase.Idle
        }
        AppLog.event("events", "pair_step", "step" to "join_cancelled")
        // joinPairing may have finished just before the cancel: clear Rust's pending pairing and tell the PC no.
        Bridge.scope.launch { runCatching { Bridge.node?.confirmPairing(false) } }
    }

    fun dismiss() {
        phase.value = PairPhase.Idle
    }

    private suspend fun join(code: String, g: Int) {
        try {
            val node = Bridge.awaitNode()
            if (node == null) {
                fail("$APP_NAME is off. Turn it on, then scan again.")
                return
            }
            val sas = withTimeoutOrNull(JOIN_LIMIT_MS) { node.joinPairing(code.trim()) }
            synchronized(lock) {
                if (gen != g) {
                    // Cancelled while the call was finishing: refuse it so nothing stays half-paired.
                    if (sas != null) Bridge.scope.launch { runCatching { node.confirmPairing(false) } }
                    return
                }
            }
            if (sas == null) {
                AppLog.event("events", "pair_step", "step" to "join_failed", "type" to "Timeout")
                fail(joinErrorText("timed out", vpnNow()))
                return
            }
            Log.i(TAG, "SAS shown")
            AppLog.event("events", "pair_step", "step" to "code_shown")
            Bridge.sas.value = sas
            phase.value = PairPhase.Idle
            // A No on the PC, or a lost link, ends the question here at once.
            Bridge.scope.launch {
                val why = runCatching { node.pairingEnded() }.getOrDefault("connection closed")
                val open = synchronized(lock) { (gen == g && Bridge.sas.value == sas).also { if (it) Bridge.sas.value = null } }
                if (open) {
                    runCatching { node.confirmPairing(false) }
                    fail(confirmErrorText(true, why))
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            val reason = (e as? PbException.Failed)?.reason ?: e.message
            Log.i(TAG, "Pairing failed: ${e.javaClass.simpleName}")
            AppLog.event("events", "pair_step", "step" to "join_failed", "type" to e.javaClass.simpleName)
            if (synchronized(lock) { gen == g }) fail(joinErrorText(reason, vpnNow()))
        }
    }

    private fun fail(text: String) {
        phase.value = PairPhase.Failed(text)
    }

    /** The person's answer to the code check. It outlives the window: turning the phone meanwhile must not leave the PC waiting. */
    fun answer(ctx: Context, accept: Boolean) {
        val app = ctx.applicationContext
        Bridge.scope.launch { confirm(app, accept) }
    }

    /** Step 2: the user compared the codes. */
    suspend fun confirm(ctx: Context, accept: Boolean) {
        // The first answer counts: a second tap would ask the node again and read as a failure.
        if (synchronized(lock) { (Bridge.sas.value == null).also { Bridge.sas.value = null } }) return
        AppLog.event("events", "pair_step", "step" to if (accept) "confirmed" else "rejected")
        val n = Bridge.node ?: run { fail("Relay stopped. Turn it on and scan again."); return }
        if (accept) phase.value = PairPhase.Confirming
        try {
            // Taken before the answer: the PC this pairing adds is the one not in this list.
            val pairedBefore = n.peers().map { it.id }
            val name = n.confirmPairing(accept)
            phase.value = PairPhase.Idle
            Log.i(TAG, "PAIRED with $name")
            AppLog.event("events", "pair_step", "step" to "paired", "paired_now" to n.peers().size)
            val pairedAfter = n.peers().map { it.id }
            val prefs = Prefs(ctx)
            // The new PC starts at "Ask each time" (ruling P12; moved here from the unused Bridge.confirm, M9).
            prefs.applyNewPcs(pairedBefore, pairedAfter)
            Bridge.allowControl.value = prefs.allowControl
            // The node and the touch window follow the new list (each PC's own clipboard, notification and accept switches).
            Bridge.applyPeerSwitches(ctx, n)
            // The default PC's name (a second pairing does not change which PC the surfaces describe).
            Bridge.pcsChanged(ctx)
            added.value = pairedAfter.firstOrNull { it !in pairedBefore }
            dev.phonebridge.app.publishShareTargets(ctx)
            // Pairing is contact too: Home says "Last seen just now", not "Not seen yet".
            Bridge.stampSeen(ctx)
            // The new PC gets its link now (audit d3: only the existing PCs had one).
            dev.phonebridge.app.syncLink(ctx)
            PbService.refresh()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            val reason = (e as? PbException.Failed)?.reason ?: e.message
            Log.i(TAG, "Pairing not completed: ${e.javaClass.simpleName}")
            AppLog.event("events", "pair_step", "step" to "not_completed", "type" to e.javaClass.simpleName)
            // Saying No is not a failure: the dialog already went away, so no second one.
            if (accept && phase.value is PairPhase.Confirming) fail(confirmErrorText(true, reason))
        }
    }
}
