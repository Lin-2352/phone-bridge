package dev.phonebridge.app

import android.app.Notification
import android.content.Context
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.phonebridge.app.widget.RelayWidget
import dev.phonebridge.app.widget.inContact
import dev.phonebridge.app.widget.widgetConnected
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.first
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

private const val TAG = "PhoneBridge"

/** How long a requested start reads as "Starting" before the service is up ([Bridge.shownOn]). */
const val STARTING_SHOWN_MS = 10_000L

/** The paired PCs as the screens show them, with the one that sends go to when none is chosen. */
data class Pcs(val peers: List<PbPeer> = emptyList(), private val names: Map<String, String> = emptyMap(), val defaultId: String? = null) {
    /** What to call PC [id]: its nickname, with a suffix when two share a name. Null when it is not paired. */
    fun name(id: String?): String? = names[id]
}

/** Process-wide handle to the running node, shared by the service and the UI. */
object Bridge {
    @Volatile var node: PbNode? = null
    val listeners = CopyOnWriteArrayList<(PbEvent) -> Unit>()
    /** Compose-observable state for the Home screen. */
    val linked = mutableStateOf<String?>(null)
    /** True while the service (and node) runs. */
    val running = mutableStateOf(false)
    /** When a start was requested (uptime ms), 0 if none is pending. The
     *  service starts asynchronously; until it is up, the UI shows "starting". */
    var startingSince by mutableLongStateOf(0L)

    /** A start was just asked for: screens and tiles read "Starting" until the service is up, [STARTING_SHOWN_MS] at most. */
    fun noteStarting() {
        if (running.value) return
        val at = android.os.SystemClock.uptimeMillis()
        startingSince = at
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({ if (startingSince == at) startingSince = 0L }, STARTING_SHOWN_MS)
    }

    /** What the UI should show: running, or a start requested in the last 10 s. */
    fun shownOn(): Boolean =
        running.value || (startingSince != 0L && android.os.SystemClock.uptimeMillis() - startingSince < STARTING_SHOWN_MS)
    /** Long-lived scope for sends started from share/tile entry points. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    /** Clips waiting for "Copy", oldest first (notification ids wrap, so order is by insertion). */
    val pendingClips = java.util.LinkedHashMap<Int, Pair<String, Boolean>>()
    /** Pairing code check in progress (survives screen rotation). */
    val sas = mutableStateOf<String?>(null)
    /** The node is up (until then the UI says "Starting", not "Not paired"). */
    val nodeReady = mutableStateOf(false)
    /** Name of the PC controlling this phone right now, or null. */
    val controlledBy = mutableStateOf<String?>(null)
    /** Mirrors [Prefs.allowControl] for the UI. */
    val allowControl = mutableStateOf(false)

    /** Counts changes to the stored per-PC answers, so Settings rows that read them (audio, screen) redraw. */
    val answersChanged = mutableIntStateOf(0)
    /** Sessions from the PC open right now (Connected minus Disconnected events); 0 when the node stops. */
    val liveSessions = mutableIntStateOf(0)
    /** Relay's own screen is visible (started activities, counted by MainActivity). */
    val uiVisible = java.util.concurrent.atomic.AtomicInteger(0)
    /** A PC session is open or Relay is on screen: log sampling runs only then. */
    val activity = kotlinx.coroutines.flow.MutableStateFlow(false)
    /** The screen is on (from SCREEN_ON / SCREEN_OFF): status redraws run only then. */
    val screenOn = kotlinx.coroutines.flow.MutableStateFlow(true)

    fun refreshActivity() {
        activity.value = liveSessions.intValue > 0 || uiVisible.get() > 0
    }

    /** Every paired PC's link, from the node's `Links` events (never saved: a new process starts empty). */
    val links = mutableStateOf<Map<String, PcLink>>(emptyMap())

    /** The paired PCs, kept for the screens: asking the node while drawing costs a frame. [pcsChanged] refreshes it. */
    val pcs = mutableStateOf(Pcs())
    private val pcsLock = Any()

    /** The list of PCs, a name or the default changed. The node is read inside the lock, so the newest list stays. */
    fun pcsChanged(ctx: Context) = synchronized(pcsLock) {
        val prefs = Prefs(ctx)
        val live = node?.peers()
        // With Relay off its PCs are still paired: the last list, so their settings stay within reach.
        val peers = live ?: prefs.knownPcs
        if (live != null && live != prefs.knownPcs) prefs.knownPcs = live
        val now = Pcs(peers, dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) }), defaultOf(peers, prefs)?.id)
        pcs.value = now
        linked.value = if (live == null) null else now.name(now.defaultId)
    }

    /** This phone's networks, for the name after "Connected". */
    val netView = mutableStateOf(NetView())

    /** Reads the networks again; true when they changed. Not for the main thread. */
    fun netsChanged(ctx: Context): Boolean {
        val now = readNetView(ctx)
        if (now == netView.value) return false
        netView.value = now
        return true
    }

    /** The name of the network the link to PC [id] runs over, or null. */
    fun via(id: String?): String? {
        val link = links.value[id]?.takeIf { it.state == LinkState.Connected } ?: return null
        val v = netView.value
        return networkLabel(link.address, v.nets, v.wifiIface, v.wifiGateway, link.network)
    }

    /** The link to PC [id] in one line, for a place that already names the PC. */
    fun linkLine(id: String): String = linkStatus(links.value[id]?.state, via = via(id)).substringBefore('\n')

    /** The default PC's link (what the notification, tile and widget describe). */
    fun defaultLink(): LinkState? = links.value.stateOf(pcs.value.defaultId)

    /** Which node's `Links` events count: the one started last, until it stops (see [NodeGeneration]). */
    val nodeGen = NodeGeneration()
    /** The generation check, the map and the saved last-seen times change together. */
    private val linksLock = Any()

    /** A `Links` event of the node started as generation [gen]: keep it, save each PC's last contact, redraw every surface. */
    fun linksChanged(ctx: Context, all: List<uniffi.pb_ffi.PbLink>, gen: Long) {
        // Android reports no change for this phone's own hotspot: a link change is when to look again.
        netsChanged(ctx)
        val (before, after) = synchronized(linksLock) {
            // A node that stopped or was replaced may still have events queued: its "Connected" must not come back.
            if (!nodeGen.isCurrent(gen)) {
                Log.i(TAG, "LINK event from a stopped node dropped")
                return
            }
            val before = links.value
            val after = all.associate {
                it.peerId to PcLink(linkStateOf(it.state), it.lastContactMs.toLong(), it.network, it.addr, it.battery?.toInt(), it.charging)
            }
            // Saved before the map is published: Home reads both when it redraws.
            saveLastSeen(ctx, before, after, after.keys)
            links.value = after
            BatteryWatch.sync(ctx, after.values.any { it.state == LinkState.Connected })
            before to after
        }
        // One line per change (no names): the gap from Connecting to Connected is the real dial time.
        for ((id, l) in after) {
            if (before[id]?.state != l.state) Log.i(TAG, "LINK ${id.take(8)} ${l.state}")
        }
        // The event names every paired PC, so a list that changed without [pcsChanged] is caught here.
        if (node != null && after.keys != pcs.value.peers.mapTo(HashSet()) { it.id }) pcsChanged(ctx)
        val svc = PbService.instance
        if (svc != null) svc.updateStatus() else { refreshTile(ctx); RelayWidget.update(ctx) }
    }

    /**
     * A node starts ([begin]: returns the generation its events carry) or stops: the links of any earlier node go, and
     * so do its late events. A PC that was Connected was seen until now.
     */
    fun resetLinks(ctx: Context, begin: Boolean): Long = synchronized(linksLock) {
        val before = links.value
        saveLastSeen(ctx, before, emptyMap(), before.keys)
        links.value = emptyMap()
        BatteryWatch.sync(ctx, false)
        if (begin) nodeGen.begin() else { nodeGen.end(); 0L }
    }

    /** Each PC's "last seen" after a links change (see [lastSeenAfter]). */
    private fun saveLastSeen(ctx: Context, before: Map<String, PcLink>, after: Map<String, PcLink>, ids: Set<String>) {
        if (ids.isEmpty()) return
        val prefs = Prefs(ctx)
        val now = System.currentTimeMillis()
        for (id in ids) {
            val saved = prefs.pcLastSeenMs(id)
            val seen = lastSeenAfter(before[id]?.state, after[id]?.state, after[id]?.lastContactMs ?: 0L, now, saved)
            if (seen > saved) prefs.setPcLastSeenMs(id, seen)
        }
    }

    /** When the PC was last in contact (wall-clock ms), 0 if never; persisted as [Prefs.lastSeenMs]. */
    val lastSeen = mutableLongStateOf(0L)
    /** The last thing this phone tried to send to the PC failed; cleared by any later contact or a network change. */
    val attemptFailed = mutableStateOf(false)

    /** A send started on this phone finished: success is contact, failure is the one thing that means "not reachable". */
    fun attemptDone(ctx: Context, reached: Boolean) {
        if (reached) stampSeen(ctx)
        attemptFailed.value = !reached
        PbService.refresh()
    }

    /** The PC opened or closed a session: count it and stamp the contact time. */
    fun pcContact(ctx: Context, opened: Boolean) {
        liveSessions.intValue = if (opened) liveSessions.intValue + 1 else (liveSessions.intValue - 1).coerceAtLeast(0)
        refreshActivity()
        attemptFailed.value = false
        stampSeen(ctx)
        // Notification, tile and widget say "Connected" or "last seen" from this; redraw all three.
        val svc = PbService.instance
        if (svc != null) svc.updateStatus() else { refreshTile(ctx); RelayWidget.update(ctx) }
    }


    /**
     * The one status answer for notification, tile, panel and widget (see [relayStatus]).
     * [serviceUp]: true from inside the service, which is running although [running] is set a moment later.
     */
    fun status(ctx: Context, serviceUp: Boolean = false): RelayStatus {
        val up = running.value || serviceUp
        return relayStatus(
            // That PC's own link: every share is a connection of its own PC, so another PC's never reads as this one.
            up, nodeReady.value, linked.value, defaultLink(), controlledBy.value,
            discoveryOff = node?.let { !it.discoveryActive() } ?: false,
            identityLost = Prefs(ctx).identityLost,
            audioHeld = AudioShare.heldFor.value,
            net = LanRoute.fact,
            via = via(pcs.value.defaultId),
        )
    }

    /** A PC session is live right now (Home's "Connected"). */
    fun isConnected(): Boolean =
        widgetConnected(running.value, linked.value, liveSessions.intValue, controlledBy.value, inContact(ScreenShare.sharingWith.value, ScreenShare.waiting.value), inContact(CameraShare.usedBy.value, CameraShare.waiting.value), AudioShare.activePeer())

    /** The PC was in contact just now. */
    fun stampSeen(ctx: Context) {
        val now = System.currentTimeMillis()
        lastSeen.longValue = now
        Prefs(ctx).lastSeenMs = now
    }

    /** Allow PC control without asking, or ask each time; off also ends a running session. */
    fun setAllowControl(ctx: Context, on: Boolean) {
        val prefs = Prefs(ctx)
        prefs.allowControl = on
        allowControl.value = prefs.allowControl
        // PcAsks.control decides per PC who skips the question; the node always asks us.
        node?.setAllowControl(false)
        if (!on) node?.stopControl()
        // On clears a PC's earlier Never for control: a share running view only for it can now be used, so the PC
        // window and the share notice learn it at once, as after the per-PC dialog.
        ScreenShare.controlChanged()
    }

    /** One PC's answer to one question. [Allow.Never] also ends what that PC is doing with it now. */
    fun answer(ctx: Context, p: PbPeer, kind: dev.phonebridge.app.devices.ConsentKind, allow: dev.phonebridge.app.devices.Allow) {
        Prefs(ctx).setPcAllow(p.id, kind, allow)
        // A share already running learns a new Control answer at once (Never = view only).
        if (kind == dev.phonebridge.app.devices.ConsentKind.Control) ScreenShare.controlChanged()
        if (allow != dev.phonebridge.app.devices.Allow.Never) return
        // Control carries only the PC's name (its own, or the one given to it here).
        // shortcut: a Control session begun before a rename goes on; compare ids once it keeps one.
        fun its(name: String?) = name != null && (name == p.name || name == pcs.value.name(p.id))
        when (kind) {
            dev.phonebridge.app.devices.ConsentKind.Control -> if (its(controlledBy.value)) node?.stopControl()
            dev.phonebridge.app.devices.ConsentKind.Screen -> if (ScreenShare.sharingWith.value != null && ScreenShare.ask?.peerId == p.id) ScreenShare.stop(userStopped = true)
            dev.phonebridge.app.devices.ConsentKind.Camera -> if (CameraShare.usedBy.value != null && CameraShare.usedById == p.id) CameraShare.stop(userStopped = true)
            dev.phonebridge.app.devices.ConsentKind.Audio -> if (AudioShare.sharesWith(p.id)) AudioShare.stop(dev.phonebridge.app.audio.AudioDirection.PHONE_TO_PC)
        }
    }

    /** The previous node's shutdown; a new node waits for it so the ports are free. */
    @Volatile var stopping: kotlinx.coroutines.Job? = null

    fun firstPeer() = node?.peers()?.firstOrNull()

    /** Tells the node which PCs have clipboard sync, notifications and automatic accept on (each PC's own switch). */
    fun applyPeerSwitches(ctx: android.content.Context, n: PbNode? = node) {
        val node = n ?: return
        val prefs = Prefs(ctx)
        val ids = node.peers().map { it.id }
        val clipPeers = prefs.pcsWithFlag("clipboard_sync", ids)
        node.setClipboardPeers(clipPeers)
        // The node's own clipboard switch follows the per-PC ones: set before the node was published it read the stored global (off by default), and a per-PC switch never updated it, so phone to PC copies were silently not sent.
        node.setClipboardSync(clipPeers.isNotEmpty())
        node.setNotifyPeers(prefs.pcsWithFlag("notifications", ids))
        node.setAutoAcceptPeers(prefs.pcsWithFlag("auto_accept", ids))
        // The touch window follows the same switches (per-PC row, Quick panel, pairing, service start).
        syncTouchWatch(ctx)
    }

    /** What to call the default PC (its nickname, with a suffix when two share a name), or null when none is paired. */
    fun defaultLabel(ctx: android.content.Context): String? {
        val peers = node?.peers().orEmpty()
        val d = defaultPeer(ctx) ?: return null
        return dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to Prefs(ctx).pcNickname(it.id) })[d.id] ?: d.name
    }

    /** The paired PC that sends go to when none is chosen: the saved default while it is paired, else the first. */
    fun defaultPeer(ctx: android.content.Context): uniffi.pb_ffi.PbPeer? {
        return defaultOf(node?.peers().orEmpty(), Prefs(ctx))
    }

    private fun defaultOf(peers: List<PbPeer>, prefs: Prefs): PbPeer? {
        val saved = prefs.defaultPc
        return peers.firstOrNull { it.id == saved } ?: peers.firstOrNull()
    }

    /** What to call PC [peerId] in History and messages: the name the person gave it, else [peerName], its own. */
    fun shownName(peerId: String, peerName: String): String = pcs.value.name(peerId) ?: peerName

    /** The node, waiting up to [ms] for a service that is just starting. */
    suspend fun awaitNode(ms: Long = 10_000): PbNode? {
        repeat((ms / 100).toInt()) {
            node?.let { return it }
            kotlinx.coroutines.delay(100)
        }
        return node
    }

}

/** Hands the Application context to Rust (iroh needs it for system network config). */
object NativeInit {
    init {
        System.loadLibrary("pb_ffi")
    }

    /** Touching this object loads the native library (the log needs it before the node starts). */
    fun ensureLoaded() = Unit

    @JvmStatic
    external fun initContext(context: Context)
}
