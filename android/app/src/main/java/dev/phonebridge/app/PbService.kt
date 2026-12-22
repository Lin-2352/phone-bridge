package dev.phonebridge.app

import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.ConsentStep
import dev.phonebridge.app.devices.consentStep
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.IBinder
import android.os.PersistableBundle
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import dev.phonebridge.app.widget.RelayWidget
import dev.phonebridge.app.widget.inContact
import dev.phonebridge.app.widget.widgetConnected
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.pb_ffi.EventListener
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.startNode

private const val TAG = "PhoneBridge"
private const val PORT = 47100
private const val CH_STATUS = "status"
internal const val CH_EVENTS = "events"
private const val ONGOING_ID = 1
private const val CH_PROGRESS = "progress"
private const val PROGRESS_IN_ID = 2
private const val PROGRESS_OUT_ID = 3
private const val CH_CONTROL = "control"
/** "Turn on Relay control" for a waiting control request; the questions themselves have one id each ([askNoteId]). */
const val CONTROL_ASK_ID = 4
const val SCREEN_SHARE_ID = 7
const val CAMERA_SHARE_ID = 9
/** How long a requested start reads as "Starting" before the service is up ([Bridge.shownOn]). */
const val STARTING_SHOWN_MS = 10_000L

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
    @Volatile var startingSince = 0L

    /** What the UI should show: running, or a start requested in the last 10 s. */
    fun shownOn(): Boolean =
        running.value || (startingSince != 0L && android.os.SystemClock.uptimeMillis() - startingSince < STARTING_SHOWN_MS)
    /** Long-lived scope for sends started from share/tile entry points. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    /** Clips waiting for "Copy", oldest first (notification ids wrap, so order is by insertion). */
    val pendingClips = java.util.LinkedHashMap<Int, Pair<String, Boolean>>()
    /** Pairing code check in progress (survives screen rotation). */
    val sas = mutableStateOf<String?>(null)
    val pairMessage = mutableStateOf<String?>(null)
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

    /** The default PC's link (what the notification, tile and widget describe). */
    fun defaultLink(ctx: Context): LinkState? = links.value.stateOf(defaultPeer(ctx)?.id)

    /** Which node's `Links` events count: the one started last, until it stops (see [NodeGeneration]). */
    val nodeGen = NodeGeneration()
    /** The generation check, the map and the saved last-seen times change together. */
    private val linksLock = Any()

    /** A `Links` event of the node started as generation [gen]: keep it, save each PC's last contact, redraw every surface. */
    fun linksChanged(ctx: Context, all: List<uniffi.pb_ffi.PbLink>, gen: Long) {
        val (before, after) = synchronized(linksLock) {
            // A node that stopped or was replaced may still have events queued: its "Connected" must not come back.
            if (!nodeGen.isCurrent(gen)) {
                Log.i(TAG, "LINK event from a stopped node dropped")
                return
            }
            val before = links.value
            val after = all.associate { it.peerId to PcLink(linkStateOf(it.state), it.lastContactMs.toLong()) }
            // Saved before the map is published: Home reads both when it redraws.
            saveLastSeen(ctx, before, after, after.keys)
            links.value = after
            before to after
        }
        // One line per change (no names): the gap from Connecting to Connected is the real dial time.
        for ((id, l) in after) {
            if (before[id]?.state != l.state) Log.i(TAG, "LINK ${id.take(8)} ${l.state}")
        }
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
        PbService.refresh(ctx)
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
            up, nodeReady.value, linked.value, defaultLink(ctx), controlledBy.value,
            discoveryOff = node?.let { !it.discoveryActive() } ?: false,
            identityLost = Prefs(ctx).identityLost,
            audioHeld = AudioShare.heldFor.value,
            net = LanRoute.fact,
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
        // Which PC may skip the question is decided here, per PC (askControl); the node always asks us.
        node?.setAllowControl(false)
        if (!on) node?.stopControl()
        // On clears a PC's earlier Never for control: a share running view only for it can now be used, so the PC
        // window and the share notice learn it at once, as after the per-PC dialog.
        ScreenShare.controlChanged()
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
        val peers = node?.peers().orEmpty()
        val saved = Prefs(ctx).defaultPc
        return peers.firstOrNull { it.id == saved } ?: peers.firstOrNull()
    }

    /** The node, waiting up to [ms] for a service that is just starting. */
    suspend fun awaitNode(ms: Long = 10_000): PbNode? {
        repeat((ms / 100).toInt()) {
            node?.let { return it }
            kotlinx.coroutines.delay(100)
        }
        return node
    }

    /** Pairing, step 1: join with the scanned code; the code check shows next. */
    suspend fun join(code: String) {
        val n = awaitNode() ?: run { pairMessage.value = "$APP_NAME is off"; return }
        try {
            val s = n.joinPairing(code.trim())
            Log.i(TAG, "SAS shown (${s.length} digits)")
            AppLog.event("events", "pair_step", "step" to "code_shown")
            sas.value = s
        } catch (e: Throwable) {
            Log.i(TAG, "Pairing failed: ${e.message}")
            AppLog.event("events", "pair_step", "step" to "join_failed", "type" to e.javaClass.simpleName)
            pairMessage.value = "Pairing failed: ${e.message}"
        }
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

/**
 * Keeps the node reachable while the UI is closed. `connectedDevice` FGS type:
 * no 6-hour limit. Android requires an ongoing notification; it is minimal
 * priority, silent and has no buttons (the Quick Settings tile turns us off).
 * Idle cost is network-driven (no polling): events arrive via [EventListener].
 */
class PbService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val nextId = AtomicInteger(0)
    /** Network events are handled here, one at a time, never on Rust's runtime threads. */
    private val events = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-events") }
    private val saves = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-saves") }
    private val router = EventRouter(events, saves)
    @Volatile private var destroyed = false
    /** What the status notification says now, and whether the person swiped it away (see [statusPostNeeded]). */
    private var statusText: String? = null
    @Volatile private var statusSwiped = false

    private val statusDismissed = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            statusSwiped = true
            Log.i(TAG, "STATUS notification dismissed: not posted again until the service or a share needs it")
        }
    }
    private var netCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var lanCallback: android.net.ConnectivityManager.NetworkCallback? = null
    private var rediscoverJob: kotlinx.coroutines.Job? = null

    private val lanSeen = TransportsSeen()

    /** A network or the VPN changed: bind again if needed, measure the route, and tell the node and every surface. */
    private fun lanChanged() {
        if (LanRoute.refresh(this)) {
            rediscoverSoon()
            updateStatus()
        }
    }

    /** New Wi-Fi or new address: find the paired PC again (debounced). */
    private fun rediscoverSoon() {
        rediscoverJob?.cancel()
        // A failure on the old network says nothing about this one.
        if (Bridge.attemptFailed.value) { Bridge.attemptFailed.value = false; updateStatus() }
        rediscoverJob = scope.launch {
            kotlinx.coroutines.delay(2000)
            val n = Bridge.node ?: return@launch
            runCatching { n.networkChanged() }
            runCatching { n.rediscover() }
                .onSuccess { Log.i(TAG, "DISCOVERY probe sent") }
                .onFailure { Log.w(TAG, "DISCOVERY probe failed: ${it.javaClass.simpleName}") }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        EncoderCaps.allowSoftware = applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0
        // Foreground first: the start deadline is short, and the log, timeline and stale-notice work below is not needed for it.
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel(CH_STATUS, "Connection status", NotificationManager.IMPORTANCE_MIN))
        nm.createNotificationChannel(NotificationChannel(CH_EVENTS, "Files and clipboard", NotificationManager.IMPORTANCE_DEFAULT))
        nm.createNotificationChannel(NotificationChannel(CH_PROGRESS, "Transfer progress", NotificationManager.IMPORTANCE_LOW))
        nm.createNotificationChannel(NotificationChannel(CH_CONTROL, "Control requests", NotificationManager.IMPORTANCE_HIGH))
        try {
            startForeground(ONGOING_ID, statusNotification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
            statusText = Bridge.status(this, serviceUp = true).key
            statusSwiped = false
        } catch (t: Throwable) {
            // A background restart (after a low-memory kill) may be refused on
            // Android 12+. Stop cleanly instead of crash-looping; RecoveryJob retries.
            AppLog.init(this)
            Log.e(TAG, "SERVICE could not go foreground: $t")
            AppLog.event("events", "service_refused", "type" to t.javaClass.simpleName)
            // The dead process's share notices and questions must not stay because this start was refused.
            clearStaleSharing(this)
            Bridge.startingSince = 0L
            destroyed = true
            stopSelf()
            return
        }
        AppLog.init(this)
        AppLog.event("events", "service_start")
        // Before the node makes its sockets: with a VPN up, local traffic goes to the Wi-Fi directly.
        LanRoute.refresh(this)
        Timeline.init(this)
        // A crash while streaming must not leave the phone muted. Off the main thread, in order with shares.
        dev.phonebridge.app.audio.VolumeJobs.shared.submit { PhoneSpeaker.restore(this) }
        Prefs(this).pendingVolumeRestore = false // done here: the service is in the foreground
        HelperCleanup.runOnce(this) // builds without the helper: remove an old install's leftovers
        HelperStarter.maintain(this) // after a reboot or an update: nothing for the user to do
        // A new process shares nothing yet: drop the old process's ongoing notifications.
        clearStaleSharing(this)
        // Bars from a process that was killed mid-transfer never end by themselves.
        nm.cancel(PROGRESS_IN_ID)
        nm.cancel(PROGRESS_OUT_ID)
        Bridge.running.value = true
        Bridge.startingSince = 0L
        // Running now: an earlier system "Stop" must not read as new and switch it off again.
        consumeUserStop(this)
        Prefs(this).stoppedNotified = false
        getSystemService(NotificationManager::class.java).cancel(STOPPED_ID)
        refreshTile(this)
        RelayWidget.update(this)
        scheduleRecovery(this)
        scope.launch { start() }
        scope.launch { AppLog.sampleLoop(this@PbService) }
        // "<PC> not reachable, last seen 5 min ago" only moves when redrawn: do it while the PC is away
        // and the screen is on. With the screen off nobody sees it, so this never wakes the phone.
        Bridge.screenOn.value = getSystemService(android.os.PowerManager::class.java).isInteractive
        syncTouchWatch(this)
        androidx.core.content.ContextCompat.registerReceiver(
            this, statusDismissed, android.content.IntentFilter(ACTION_STATUS_DISMISSED),
            androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        androidx.core.content.ContextCompat.registerReceiver(
            this, screenWatch,
            android.content.IntentFilter(Intent.ACTION_SCREEN_ON).apply { addAction(Intent.ACTION_SCREEN_OFF) },
            androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        AppLog.permissionsChanged(this)
        val cb = object : android.net.ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: android.net.Network) {
                AppLog.sampleNetwork(this@PbService)
                rediscoverSoon()
            }
            override fun onLinkPropertiesChanged(network: android.net.Network, lp: android.net.LinkProperties) {
                AppLog.sampleNetwork(this@PbService)
                rediscoverSoon()
            }
            override fun onLost(network: android.net.Network) {
                AppLog.sampleNetwork(this@PbService)
                // No other network may follow (airplane mode, Wi-Fi off without mobile data): the node must hear of
                // the loss now, not at the 60 s idle timeout, or "Connected" stays for that long.
                rediscoverSoon()
            }
        }
        runCatching { getSystemService(android.net.ConnectivityManager::class.java).registerDefaultNetworkCallback(cb) }
            .onSuccess { netCallback = cb }
        // The default network is the tunnel while a VPN is up and never reports the Wi-Fi: watch every network, so
        // the Wi-Fi binding follows a VPN coming or going.
        // A VPN changing its routes (reconnecting on a new network, a LAN setting flipped) shows as a change of its link
        // properties; signal-strength updates only change capabilities, so those count only when a transport changed.
        val lan = object : android.net.ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: android.net.Network) = lanChanged()
            override fun onLost(network: android.net.Network) {
                lanSeen.forget(network.networkHandle)
                lanChanged()
            }
            override fun onLinkPropertiesChanged(network: android.net.Network, lp: android.net.LinkProperties) = lanChanged()
            override fun onCapabilitiesChanged(network: android.net.Network, c: android.net.NetworkCapabilities) {
                if (lanSeen.changed(network.networkHandle, transportBits(c))) lanChanged()
            }
        }
        runCatching {
            getSystemService(android.net.ConnectivityManager::class.java)
                .registerNetworkCallback(
                    // The default request leaves VPN networks out: without this the callback never hears a VPN come up.
                    android.net.NetworkRequest.Builder()
                        .removeCapability(android.net.NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                        .build(),
                    lan,
                )
        }.onSuccess { lanCallback = lan }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            Prefs(this).enabled = false
            // A stop request to a service that was not running creates it, and onCreate schedules the job again.
            cancelRecovery(this)
            stopSelf()
            return START_NOT_STICKY
        }
        if (intent?.action == ACTION_REFRESH) updateStatus()
        return START_STICKY
    }

    /** Low memory: keep the bare minimum and leave a trace for diagnosis. */
    override fun onTrimMemory(level: Int) {
        // Memory is really short while running (not just our own UI going to
        // the background, level 20+): screen sharing steps down.
        if (level == android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW ||
            level == android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL
        ) {
            ScreenShare.capture?.memoryPressure()
        }
        super.onTrimMemory(level)
        Log.i(TAG, "TRIM level=$level")
    }

    override fun onDestroy() {
        // Under the monitor updateStatus and applyTypes hold (M6): a status post already running finishes first, and
        // none starts after this.
        synchronized(this) { destroyed = true }
        runCatching { unregisterReceiver(screenWatch) }
        runCatching { unregisterReceiver(statusDismissed) }
        TouchWatch.stop(this)
        if (instance === this) instance = null
        AppLog.event("events", "service_stop")
        AppLog.flush()
        ScreenshotWatcher.stop(this)
        ScreenShare.stop(userStopped = true)
        // The webcam goes with the service: its camera, encoder and "in use" notice must not outlive "Relay is off".
        if (CameraShare.capture != null || CameraShare.usedBy.value != null) CameraShare.stop(userStopped = true)
        AudioShare.stopAll()
        // The speaker comes back even if the stop path above could not reach it (instance is already null).
        // On this thread on purpose: it must finish while the service still holds the foreground.
        PhoneSpeaker.restore(this)
        // Leaving the foreground, Android 17 may have ignored that: the next start or app open does it again.
        if (volumeRestoreAction(Build.VERSION.SDK_INT, inForegroundService = false, pending = true) == VolumeAction.Defer) {
            Prefs(this).pendingVolumeRestore = true
        }
        // Those paths skip their notices for the same reason: none may claim a share with Relay off. Every share
        // notice goes, whatever is in memory (a camera notice used to stay when no camera share was known here).
        clearStaleSharing(this)
        ControlService.instance?.endForServiceStop()
        val n = synchronized(Bridge) {
            destroyed = true
            Bridge.node.also { Bridge.node = null }
        }
        // Never block the main thread on the network: close in the background,
        // bounded so a stuck peer cannot keep the node alive.
        val previous = Bridge.stopping
        Bridge.stopping = Bridge.scope.launch {
            previous?.join()
            if (n != null) {
                withTimeoutOrNull(3000) { n.shutdown() }
                n.destroy()
            }
            // Events still queued (a file that just arrived) are handled; the
            // next start (which empties incoming/) waits for this.
            events.shutdown()
            saves.shutdown()
            runCatching {
                kotlinx.coroutines.runInterruptible {
                    events.awaitTermination(60, java.util.concurrent.TimeUnit.SECONDS)
                    // A copy out of incoming/ must finish before the next start empties it.
                    saves.awaitTermination(60, java.util.concurrent.TimeUnit.SECONDS)
                }
            }
        }
        Bridge.nodeReady.value = false
        // Late Links events of the stopped node are dropped from here on; a PC Connected until now was seen now.
        Bridge.resetLinks(this, begin = false)
        Bridge.liveSessions.intValue = 0
        Bridge.refreshActivity()
        cancelProgress(true)
        cancelProgress(false)
        netCallback?.let { cb -> runCatching { getSystemService(android.net.ConnectivityManager::class.java).unregisterNetworkCallback(cb) } }
        netCallback = null
        lanCallback?.let { cb -> runCatching { getSystemService(android.net.ConnectivityManager::class.java).unregisterNetworkCallback(cb) } }
        lanCallback = null
        scope.cancel()
        Bridge.running.value = false
        Bridge.startingSince = 0L
        refreshTile(this)
        RelayWidget.update(this)
        // Quitting right after a transfer: its timeline entry is still waiting
        // for the delayed write. Write it now, bounded (at most 500 ms).
        Timeline.flush(500)
        super.onDestroy()
    }

    private suspend fun start() {
        if (Bridge.node != null) return
        // Turned off and on again quickly: the old node still holds the ports.
        Bridge.stopping?.join()
        // A new node has no sessions yet (the old node's last events are handled by now).
        Bridge.liveSessions.intValue = 0
        Bridge.refreshActivity()
        // Nor links: the old node's must not show until the new node's first event, and its late events are dropped.
        // Under the lock onDestroy sets `destroyed` with: a start that resumes after its own service stopped must not
        // begin a generation, or the next service's would no longer be current and its links would never show.
        val gen = synchronized(Bridge) {
            if (destroyed) return
            Bridge.resetLinks(this, begin = true)
        }
        var attempt = 1
        while (true) {
            try {
                startNodeOnce(gen)
                return
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Throwable) {
                val failure = startFailure(e)
                if (failure == StartFailure.KEYSTORE_RESET) {
                    // The identity can't be opened: retrying can never help (M3.7, B5). Stop, say so once,
                    // and keep the recovery job from starting it again until the user resets.
                    Log.e(TAG, "SERVICE failed to start: $failure")
                    AppLog.event("events", "node_failed", "failure" to failure.name, "try" to attempt)
                    Prefs(this).identityLost = identityLostAfter(Prefs(this).identityLost, failure)
                    cancelRecovery(this)
                    notifyIdentityLost(this)
                    android.os.Handler(mainLooper).post { stopSelf() }
                    return
                }
                // Keystore not ready, port busy...: try again briefly, then do not sit in
                // the foreground pretending to work. RecoveryJob retries later.
                val reason = nodeFailureReason((e as? uniffi.pb_ffi.PbException.Failed)?.reason ?: e.message)
                Log.e(TAG, "SERVICE failed to start (try $attempt, $failure): $reason")
                AppLog.event("events", "node_failed", "failure" to failure.name, "why" to reason, "try" to attempt)
                val wait = nodeRetryDelayMs(attempt)
                if (wait == null) {
                    notifyInfo(this, "$APP_NAME couldn't start", "Open $APP_NAME to try again. If this keeps happening, restart your phone")
                    android.os.Handler(mainLooper).post { stopSelf() }
                    return
                }
                // Anything the last run left for the garbage collector may still be holding the port.
                Runtime.getRuntime().gc()
                kotlinx.coroutines.delay(wait)
                attempt++
            }

        }
    }

    /** [gen]: this start's generation; the node's Links events carry it (see [Bridge.linksChanged]). */
    private suspend fun startNodeOnce(gen: Long) {
        dropHalfSave()
        NativeInit.initContext(applicationContext)
        // Not cancellable: a stop that arrives while Rust is starting must still get the node back, so the orphan
        // path below shuts it down (cancelled, it would keep running unseen and hold the ports).
        val n = kotlinx.coroutines.withContext(kotlinx.coroutines.NonCancellable) { startNode(
            filesDir.absolutePath,
            dev.phonebridge.app.devices.phoneName(this@PbService),
            PORT.toUShort(),
            KeystoreWrapper(),
            object : EventListener {
                // Called on a Rust runtime thread: hand off and return at once.
                override fun onEvent(event: PbEvent) {
                    try {
                        // Progress clears in order with later transfers; the copy runs on its own thread.
                        if (event is PbEvent.FileReceived) events.execute { cancelProgress(true) }
                        router.route(event) { e ->
                            try {
                                handle(e, gen)
                            } catch (t: Throwable) {
                                Log.e(TAG, "EVENT handling failed: $t")
                            }
                        }
                    } catch (_: Throwable) {
                        // Executor shut down: the service is going away.
                    }
                }
            },
        ) }
        val prefs = Prefs(this)
        n.setClipboardSync(prefs.clipboardSync)
        n.setClipboardImages(prefs.clipboardImages)
        n.setAutoAccept(prefs.autoAccept)
        n.setFollowRemoval(prefs.followRemoval)
        prefs.migrateAllowances(n.peers().map { it.id })
        prefs.migrateToPerPc(n.peers().map { it.id })
        // What a PC removed while Relay was away was allowed (or refused) goes with it, for all four kinds (G9).
        prefs.pruneAnswers(n.peers().map { it.id })
        // The all-PCs switches speak for these PCs while Relay is off too.
        prefs.rememberPaired(n.peers().map { it.id })
        prefs.healHandsFree(n.peers().map { it.id })
        Bridge.applyPeerSwitches(this, n)
        n.setAllowControl(false) // per-PC "Always allow" is applied in askControl
        n.setNotifyEnabled(prefs.notifyToPc)
        n.setNotifyHandler(NotifyActions)
        n.setAudioSink(AudioShare.sink)
        Bridge.allowControl.value = prefs.allowControl
        ControlService.instance?.let { n.setInputListener(it) }
        // Published under the same lock onDestroy takes, so a stop racing
        // this start either sees the node or makes us drop it.
        val orphan = synchronized(Bridge) {
            if (destroyed) true else { Bridge.node = n; false }
        }
        if (orphan) {
            // Our scope is being cancelled: close on the long-lived one, and
            // let the next start wait for it (the ports must be free).
            val previous = Bridge.stopping
            Bridge.stopping = Bridge.scope.launch {
                previous?.join()
                withTimeoutOrNull(3000) { n.shutdown() }
                n.destroy()
            }
            return
        }
        // The accessibility service may have connected while we started.
        ControlService.instance?.let { n.setInputListener(it) }
        // The touch window needs the published node (touchWatchWanted: running): the sync inside applyPeerSwitches and
        // the one in onCreate both ran before it existed, so with "Send copies right away" on the window stayed down
        // after every service start until the screen went off and on.
        syncTouchWatch(this)
        // So the node knows what is already on the phone (sync with PCs).
        NotifyListener.instance?.seedAll()
        // A call silenced from the PC ended while Phone Bridge was not running.
        if (!NotifyListener.live.any { it.category == android.app.Notification.CATEGORY_CALL }) {
            restoreRinger(this)
        }
        Bridge.linked.value = Bridge.defaultLabel(this)
        publishShareTargets(this)
        Bridge.nodeReady.value = true
        // No snapshot of the links here (M16): it ran on this thread and could overwrite a newer Links event handled on
        // the events thread. The node's link watcher sends the current links as its first event (pb-ffi start_node).
        syncLink(this)
        Prefs(this).let { if (it.identityLost) it.identityLost = identityLostAfter(it.identityLost, failure = null) }
        AppLog.event("events", "node_ready", "paired" to n.peers().size, "ids" to n.peers().joinToString(",") { it.id.take(8) })
        ScreenshotWatcher.sync(this)
        updateStatus()
        Log.i(TAG, "SERVICE node started id=${n.peerId()}")
        // Read once, off the main thread: asking holds each network thread for a moment.
        java.util.concurrent.Executors.newSingleThreadExecutor().apply {
            execute {
                AudioShare.networkThreads = runCatching { n.networkThreadIds().map { it.toInt() } }.getOrDefault(emptyList())
                Log.i(TAG, "SERVICE network threads ${AudioShare.networkThreads}")
            }
            shutdown()
        }
        runCatching { EncoderCaps.get() }.onSuccess { c ->
            Log.i(TAG, "SCREEN encoder caps ${c.encoderName} codecs=${c.codecs} vbr=${c.vbr} qpMax=${c.qpMax} align=${c.alignW}x${c.alignH}")
        }
        rediscoverSoon()
    }

    /** A question's notification on screen: its id (one per request, see [askNoteId]) and its kind (null: a file offer). */
    private data class AskNote(val id: Int, val kind: ConsentKind?)

    /** Question id -> notification still on screen for it. */
    private val askNotes = java.util.concurrent.ConcurrentHashMap<ULong, AskNote>()

    /** Answered (from a notification button or a window): AskEnded will not come for it. */
    fun askAnswered(id: ULong) { askNotes.remove(id) }

    /** The PC gave up on question `id` before it was answered (or the time ran out): exactly its notification goes. */
    private fun askEnded(id: ULong) {
        val note = askNotes.remove(id) ?: return
        getSystemService(NotificationManager::class.java).cancel(note.id)
        when (note.kind) {
            ConsentKind.Control -> ControlRequestActivity.answeredElsewhere(id.toLong())
            ConsentKind.Screen -> ScreenConsentActivity.withdrawn(id)
            ConsentKind.Camera -> CameraConsentActivity.withdrawn(id)
            ConsentKind.Audio, null -> {}
        }
        Log.i(TAG, "ASK $id ended without an answer")
    }

    private fun handle(e: PbEvent, gen: Long) {
        // Late events from a node that is shutting down: no progress bar or
        // offer that nothing can update or answer any more. A file that
        // already arrived is still saved.
        if (destroyed && dropsWhileStopping(e)) {
            // A PC waiting on a share is told now instead of waiting its time out.
            when (e) {
                is PbEvent.ScreenRequest -> Bridge.node?.answerScreen(e.id, null)
                is PbEvent.CameraRequest -> Bridge.node?.answerCamera(e.id, null)
                is PbEvent.AudioRequest -> refuseAudioWhileStopping(e)
                is PbEvent.ControlRequest -> Bridge.node?.answerOffer(e.id, false)
                else -> {}
            }
            return
        }
        when (e) {
            is PbEvent.ScreenRequest -> askScreen(e)
            is PbEvent.CameraRequest -> askCamera(e)
            is PbEvent.AudioRequest -> askAudio(e)
            is PbEvent.AskEnded -> askEnded(e.id)
            is PbEvent.AudioAskEnded, is PbEvent.AudioStarted, is PbEvent.AudioEnded, is PbEvent.AudioRefused -> AudioShare.onEvent(e)
            is PbEvent.Clipboard -> notifyClip(e.peerName, e.text, e.sensitive)
            is PbEvent.ClipboardPull -> PullClip.handle(this, e.peerId, e.wantImage, e.auto, e.pcChangedAgoMs.toLong())
            is PbEvent.RemoteClipboard -> {
                // Share clipboard: writing the clipboard is allowed in the background.
                writeClipboard(e.text, e.sensitive)
                Log.i(TAG, "CLIPSYNC received from ${e.peerName}${if (e.sensitive) " (sensitive)" else ""}")
                Timeline.add(clipTextEntry(e.peerName, e.text, TlDir.ToPhone, sensitive = e.sensitive))
            }
            is PbEvent.RemoteImage -> {
                // Share copied images: a picture copied on the PC goes on the clipboard.
                // Size and dimensions first: applying moves the file.
                val src = File(e.path)
                val size = src.length()
                val dims = runCatching { java.io.DataInputStream(src.inputStream()).use { d -> ByteArray(24).also { d.readFully(it) } } }
                    .getOrNull()?.let(::pngDims)
                ClipImages.applyReceived(this, e.path)
                Log.i(TAG, "CLIPIMG received from ${e.peerName}")
                Timeline.add(clipImageEntry(e.peerName, TlDir.ToPhone, size, dims))
            }
            is PbEvent.FileReceived -> saveReceived(e)
            is PbEvent.SharedText -> {
                if (e.isLink) notifyLink(e.peerName, e.text) else {
                    writeClipboard(e.text, false)
                    // The clipboard was just replaced: say so (F14).
                    notifyInfo(this, "Text from ${e.peerName} copied", "It is on this phone's clipboard. Paste it anywhere")
                }
                Timeline.add(if (e.isLink) linkEntry(e.peerName, e.text, TlDir.ToPhone) else clipTextEntry(e.peerName, e.text, TlDir.ToPhone))
            }
            is PbEvent.IncomingOffer -> notifyOffer(e)
            is PbEvent.ControlRequest -> askControl(e)
            is PbEvent.ControlServiceNeeded -> sendToControlSettings(e.peerName)
            is PbEvent.TransferFailed -> {
                dev.phonebridge.app.ui.Transfers.feed(dev.phonebridge.app.ui.TransferSignal.Failed(e.peerId, isCancelled(e.reason)))
                cancelProgress(true)
                if (isCancelled(e.reason)) notifySimple("Transfer cancelled", e.reason.replaceFirstChar { it.uppercase() })
                else notifySimple("Transfer from ${e.peerName} failed", e.reason)
            }
            is PbEvent.TransferProgress -> {
                dev.phonebridge.app.ui.Transfers.feed(
                    dev.phonebridge.app.ui.TransferSignal.Progress(e.peerId, e.peerName, e.name, e.done.toLong(), e.total.toLong(), e.incoming),
                )
                notifyProgress(e)
            }
            is PbEvent.Connected -> {
                Log.i(TAG, "Connected: ${e.peerName}")
                Bridge.pcContact(this, opened = true)
            }
            is PbEvent.Disconnected -> {
                Log.i(TAG, "Disconnected: ${e.peerName} (${e.reason})")
                Bridge.pcContact(this, opened = false)
            }
            is PbEvent.RemovedByPeer -> {
                if (e.removed) afterPcRemoved(this, e.peerId, "removed_there")
                val (title, text) = removedThereText(e.peerName, e.removed)
                notifyInfo(this, title, text)
            }
            is PbEvent.Reached -> Bridge.attemptDone(this, reached = true)
            // A stopping service's node is not the current one either (onDestroy clears the links after this flag).
            is PbEvent.Links -> if (!destroyed) Bridge.linksChanged(this, e.links, gen)
            is PbEvent.OfferRefused -> {
                AppLog.event("events", "offer_refused", "reason" to e.reason)
                // At most one note a minute per PC, so a PC that keeps offering cannot fill the shade.
                val now = android.os.SystemClock.elapsedRealtime()
                val key = "${e.peerId}/offer"
                if (dev.phonebridge.app.devices.shouldNotifyBlock(blockNoted[key], now)) {
                    blockNoted[key] = now
                    val why = if (e.reason == "no_space") "its files would not fit on this phone" else "too many requests"
                    notifyInfo(this, "File refused", "${e.peerName}: $why")
                }
            }
        }
        Bridge.listeners.forEach { it(e) }
    }

    /** Text from a PC onto the clipboard, fingerprinted first so the clipboard watcher never sends it back. */
    private fun writeClipboard(text: String, sensitive: Boolean) = pcTextToClipboard(text, { ClipFingerprints.remember(this, it) }) {
        val clip = ClipData.newPlainText("$APP_NAME", it)
        if (sensitive) {
            clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        }
        android.os.Handler(mainLooper).post { getSystemService(ClipboardManager::class.java).setPrimaryClip(clip) }
    }

    /** Once per process, before the received files are offered again: a copy the last process was killed in goes. */
    private fun dropHalfSave() {
        if (!halfSaveChecked.compareAndSet(false, true)) return
        val p = Prefs(this)
        val uri = p.halfSaved?.let(Uri::parse) ?: return
        val gone = runCatching { DocumentsContract.deleteDocument(contentResolver, uri) }.getOrDefault(false)
        Log.i(TAG, "FILE cut-off copy of the last run removed=$gone")
        p.halfSaved = null
    }

    /** Into the folder the user picked, else Downloads/Phone Bridge. */
    private fun saveReceived(e: PbEvent.FileReceived) {
        val src = File(e.path)
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(src.extension.lowercase()) ?: "application/octet-stream"
        val tree = Prefs(this).saveTree
        if (tree != null) {
            var created: Uri? = null
            try {
                val dir = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
                val uri = DocumentsContract.createDocument(contentResolver, dir, mime, e.name) ?: error("couldn't create the file")
                created = uri
                // Known before the first byte: a kill during the copy must not leave a cut-off file under the real name.
                Prefs(this).halfSaved = uri.toString()
                contentResolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out, 256 * 1024) } }
                // A file kept after an earlier failed save leaves the kept list now that it is saved.
                if (afterSaveOf(e, src, uri.toString()).deleteReceived) src.delete()
                val label = treeLabel(tree)
                Log.i(TAG, "FILE saved ext=${LogFields.extOnly(e.name)} (${e.size} bytes)")
                Timeline.add(fileEntry(e.peerName, TlDir.ToPhone, e.name, e.size.toLong(), uri.toString()))
                notifyFile(e.peerName, e.name, e.size, uri, mime, label)
                return
            } catch (t: Throwable) {
                // Folder removed, access revoked or full: fall back to Downloads,
                // leaving no half-written copy behind.
                Log.e(TAG, "FILE save to chosen folder failed: $t")
                created?.let { runCatching { DocumentsContract.deleteDocument(contentResolver, it) } }
            } finally {
                Prefs(this).halfSaved = null
            }
        }
        saveToDownloads(e, src, mime)
    }

    /** Move a received file into Downloads/Phone Bridge via MediaStore (no storage permission needed). */
    private fun saveToDownloads(e: PbEvent.FileReceived, src: File, mime: String) {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, e.name)
            put(MediaStore.Downloads.MIME_TYPE, mime)
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/$APP_NAME")
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = try {
            contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
        } catch (t: Throwable) {
            null
        }
        if (uri == null) return keepReceived(e, src, "storage is not available")
        try {
            contentResolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out, 256 * 1024) } }
            contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        } catch (t: Throwable) {
            // No half-written copy in Downloads; the received file itself stays.
            runCatching { contentResolver.delete(uri, null, null) }
            return keepReceived(e, src, t.javaClass.simpleName)
        }
        // Saved: only now does the received copy go (nothing after this can undo the save).
        val after = afterSaveOf(e, src, uri.toString())
        if (after.deleteReceived) src.delete()
        Log.i(TAG, "FILE saved ext=${LogFields.extOnly(e.name)} (${e.size} bytes)")
        Timeline.add(fileEntry(e.peerName, TlDir.ToPhone, e.name, e.size.toLong(), after.rowUri))
        notifyFile(e.peerName, e.name, e.size, uri, mime, "Downloads/$APP_NAME")
    }

    /**
     * Saving failed after the PC was told the file arrived: it stays in Relay's received folder, never deleted. A
     * later start of Relay offers it again, so the save is tried once more then.
     */
    private fun keepReceived(e: PbEvent.FileReceived, src: File, why: String) {
        val after = afterSaveOf(e, src, null)
        if (after.deleteReceived) src.delete()
        Log.e(TAG, "FILE save to Downloads failed ($why), kept ext=${LogFields.extOnly(e.name)}")
        // Offered again at a later start and still not saved: no second row or notice.
        after.rowUri?.let { Timeline.add(fileEntry(e.peerName, TlDir.ToPhone, e.name, e.size.toLong(), it)) }
        after.notice?.let { (title, text) -> notifySimple(title, text) }
    }

    /** [afterSave] for this file, with the kept list updated (a saved file leaves it, a newly kept one joins it). */
    private fun afterSaveOf(e: PbEvent.FileReceived, src: File, savedUri: String?): AfterSave {
        val prefs = Prefs(this)
        val after = afterSave(e.name, savedUri, src.absolutePath, Uri.fromFile(src).toString(), prefs.keptReceived)
        if (after.kept != prefs.keptReceived) prefs.keptReceived = after.kept
        return after
    }

    private fun notifyFile(from: String, name: String, size: ULong, uri: Uri, mime: String, folder: String) {
        val id = nextNotificationId()
        val open = PendingIntent.getActivity(
            this, id,
            Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(this, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("$from sent $name")
            .infoNote(this, "${sizeText(size.toLong())}, saved to $folder", "$name\n${sizeText(size.toLong())}, saved to $folder")
            .setContentIntent(open)
            .build()
        getSystemService(NotificationManager::class.java).notify(id, n)
    }

    private fun notifyLink(from: String, link: String) {
        val id = nextNotificationId()
        val open = PendingIntent.getActivity(
            this, id, Intent(Intent.ACTION_VIEW, Uri.parse(link)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE,
        )
        val n = Notification.Builder(this, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Link from $from")
            .infoNote(this, link)
            .setContentIntent(open)
            .build()
        getSystemService(NotificationManager::class.java).notify(id, n)
    }

    private fun notifyOffer(e: PbEvent.IncomingOffer) {
        val id = nextNotificationId()
        fun action(accept: Boolean) = PendingIntent.getBroadcast(
            this, id * 2 + if (accept) 1 else 0,
            Intent(this, OfferReceiver::class.java).putExtra("offer", e.id.toLong()).putExtra("accept", accept).putExtra("nid", id),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        // With "Ask to unlock before accepting a file" on (and the gate on), Accept opens the unlock instead of answering.
        val prefs = Prefs(this)
        val acceptAction = if (acceptNeedsUnlock(prefs.unlockGate, prefs.askUnlockForFiles)) {
            PendingIntent.getActivity(
                this, id * 2 + 1,
                Intent(this, OfferAcceptActivity::class.java).putExtra("offer", e.id.toLong()).putExtra("nid", id).putExtra("name", e.name)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        } else action(true)
        val n = Notification.Builder(this, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("${e.peerName} wants to send ${e.name}")
            .setContentText(offerNotificationText(e.size))
            // Tapping the body opens Relay but must not dismiss the question: the answer is the two buttons.
            .setContentIntent(PendingIntent.getActivity(this, id, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE))
            .addAction(Notification.Action.Builder(null, "Decline", action(false)).build())
            .addAction(Notification.Action.Builder(null, "Accept", acceptAction).build())
            // The sender gives up after 2 minutes; so does the question.
            .setTimeoutAfter(120_000)
            .setAutoCancel(false)
            .build()
        getSystemService(NotificationManager::class.java).notify(id, n)
        askNotes[e.id] = AskNote(id, null)
    }

    private fun notifyClip(from: String, text: String, sensitive: Boolean) {
        Log.i(TAG, "CLIP from $from (${text.length} chars${if (sensitive) ", sensitive" else ""})")
        val id = nextNotificationId()
        synchronized(Bridge.pendingClips) {
            Bridge.pendingClips.remove(id)
            Bridge.pendingClips[id] = text to sensitive
            // Swiped-away clips are never claimed: keep only the newest few.
            while (Bridge.pendingClips.size > 10) Bridge.pendingClips.remove(Bridge.pendingClips.keys.first())
        }
        val copy = PendingIntent.getBroadcast(
            this, id, Intent(this, CopyReceiver::class.java).putExtra("id", id),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(this, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("Clipboard from $from")
            .setDeleteIntent(
                PendingIntent.getBroadcast(
                    this, id, Intent(this, ClipDropReceiver::class.java).putExtra("id", id),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
            .infoNote(this, if (sensitive) "Sensitive text (hidden)" else text)
            .setVisibility(if (sensitive) Notification.VISIBILITY_SECRET else Notification.VISIBILITY_PRIVATE)
            .addAction(Notification.Action.Builder(null, "Copy", copy).build())
            .setContentIntent(copy)
            .build()
        getSystemService(NotificationManager::class.java).notify(id, n)
    }

    /**
     * The PC asks to control this phone and "Let my PC control this phone" is
     * off: show the question (the app's accessibility service lets it open a
     * window from the background) and a notification as the fallback. The
     * request times out after 30 s on the Rust side.
     */
    /** A PC asks to see this screen: resume within the grace, else ask. */
    private fun askScreen(e: PbEvent.ScreenRequest) {
        val peerId = askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty())
        // Never is checked before the grace resume: a PC set to Never must not slip back in through it.
        if (blockedByNever(ConsentKind.Screen, peerId, e.peerName)) {
            Bridge.node?.answerScreen(e.id, null)
            return
        }
        if (e.resume && ScreenShare.resume(e.id)) return
        // One capture grant at a time (audit e1): never end a running phone-audio share to start this one.
        captureClash(Capture.Screen, screenLive = false, audioCapturing = audioProjecting)?.let { why ->
            Log.i(TAG, "SCREEN request from ${e.peerName} refused: phone audio is captured")
            notifyInfo(this, "Screen sharing did not start", why)
            Bridge.node?.answerScreen(e.id, null)
            return
        }
        if (ScreenShare.armed != null && allowsUnasked(ConsentKind.Screen, peerId)) {
            val a = ScreenAsk(
                e.id, e.peerName, e.maxLongSide.toInt(), e.sharp, e.dim,
                List(e.codecs.size) { e.codecs[it].toInt() and 0xff },
                peerId,
            )
            android.os.Handler(mainLooper).post { ScreenShare.startArmed(a) }
            Log.i(TAG, "SCREEN request from ${e.peerName}: instant")
            return
        }
        val noteId = askNoteId(ConsentKind.Screen, e.id)
        askNotes[e.id] = AskNote(noteId, ConsentKind.Screen)
        val ask = Intent(this, ScreenConsentActivity::class.java)
            .putExtra("id", e.id.toLong())
            .putExtra("peer", e.peerName)
            .putExtra("peerId", peerId)
            .putExtra("at", android.os.SystemClock.elapsedRealtime())
            .putExtra("maxLong", e.maxLongSide.toInt())
            .putExtra("sharp", e.sharp)
            .putExtra("dim", e.dim)
            .putExtra("codecs", IntArray(e.codecs.size) { e.codecs[it].toInt() and 0xff })
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val locked = getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked
        // Always posted: Android may refuse to open the window from the
        // background (the accessibility service gives the exemption and is
        // off after a force-stop). The window cancels it when it opens.
        run {
            val n = Notification.Builder(this, CH_CONTROL)
                .setSmallIcon(R.drawable.ic_stat_bridge)
                .setContentTitle(askTitle("share your screen", e.peerName, locked))
                .setContentText(askBody(locked))
                .setContentIntent(PendingIntent.getActivity(this, askPendingCode(noteId, 0), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
                .setTimeoutAfter(30_000)
                .setAutoCancel(true)
                .build()
            getSystemService(NotificationManager::class.java).notify(noteId, n)
        }
        runCatching { startActivity(ask) }.onFailure { Log.i(TAG, "SCREEN ask window not allowed: $it") }
        Log.i(TAG, "SCREEN request from ${e.peerName} resume=${e.resume}")
    }

    /** A PC asks to use this camera: resume within the grace, else ask. */
    private fun askCamera(e: PbEvent.CameraRequest) {
        if (blockedByNever(ConsentKind.Camera, askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty()), e.peerName)) {
            Bridge.node?.answerCamera(e.id, null)
            return
        }
        if (e.resume && CameraShare.resume(e.id)) return
        val noteId = askNoteId(ConsentKind.Camera, e.id)
        askNotes[e.id] = AskNote(noteId, ConsentKind.Camera)
        val ask = Intent(this, CameraConsentActivity::class.java)
            .putExtra("id", e.id.toLong())
            .putExtra("peer", e.peerName)
            .putExtra("peerId", askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty()))
            .putExtra("at", android.os.SystemClock.elapsedRealtime())
            .putExtra("lens", e.lens.toInt())
            .putExtra("width", e.width.toInt())
            .putExtra("height", e.height.toInt())
            .putExtra("codecs", IntArray(e.codecs.size) { e.codecs[it].toInt() and 0xff })
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val locked = getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked
        run {
            val n = Notification.Builder(this, CH_CONTROL)
                .setSmallIcon(R.drawable.ic_stat_bridge)
                .setContentTitle(askTitle("use your camera", e.peerName, locked))
                .setContentText(askBody(locked))
                .setContentIntent(PendingIntent.getActivity(this, askPendingCode(noteId, 0), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
                .setTimeoutAfter(30_000)
                .setAutoCancel(true)
                .build()
            getSystemService(NotificationManager::class.java).notify(noteId, n)
        }
        runCatching { startActivity(ask) }.onFailure { Log.i(TAG, "CAMERA ask window not allowed: $it") }
        Log.i(TAG, "CAMERA request from ${e.peerName} resume=${e.resume}")
    }

    private fun refuseAudioWhileStopping(e: PbEvent.AudioRequest) {
        Bridge.node?.answerAudioRefuse(e.id, dev.phonebridge.app.audio.AudioReason.DECLINED.code.toUByte())
    }

    /**
     * A PC asks for this phone's audio. Playback: Relay's dialog (unless the setting skips it), then
     * Android's capture dialog. Microphone: Relay's dialog every time. The window does the steps; the
     * notification is the fallback when Android refuses to open it from the background.
     */
    private fun askAudio(e: PbEvent.AudioRequest) {
        // The PC's retry after a dead link: the kept capture, or a quiet no. Never a question.
        if (e.resume) {
            AudioShare.resumeKept(e, blockedByNever(ConsentKind.Audio, askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty()), e.peerName))
            return
        }
        val mic = e.source.toInt() == 1
        // Starting the helper takes seconds and the PC waits for up to 40: never on the events thread.
        val prefs = Prefs(this)
        if (helperAskWaits(dev.phonebridge.app.audio.HELPER_OFFERED, mic, prefs.audioHelperPaired, prefs.audioSilencePhone)) {
            Thread({
                HelperStarter.ensure(this, asked = true)
                answerAudio(e, mic)
            }, "pb-audio-ask").start()
        } else {
            answerAudio(e, mic)
        }
    }

    private fun answerAudio(e: PbEvent.AudioRequest, mic: Boolean) {
        // The helper start above takes seconds: Relay may have been turned off meanwhile.
        if (destroyed) return refuseAudioWhileStopping(e)
        val audioPeer = askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty())
        val src = if (mic) dev.phonebridge.app.audio.AudioSource.MICROPHONE else dev.phonebridge.app.audio.AudioSource.PLAYBACK
        if (blockedByNever(ConsentKind.Audio, audioPeer, e.peerName)) {
            AudioShare.abort(AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer), dev.phonebridge.app.audio.AudioReason.DECLINED, teardown = false)
            return
        }
        // Held for a PC whose link died: only that PC replaces it (audit e2); another one is told it is busy. By id
        // (M10): two PCs may share a name.
        if (!dev.phonebridge.app.audio.freshRequestTakesHold(AudioShare.heldPcId(), audioPeer)) {
            Log.i(TAG, "AUDIO request from ${e.peerName} refused: the capture is held for ${AudioShare.heldFor.value}")
            AudioShare.abort(AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer), dev.phonebridge.app.audio.AudioReason.BUSY, teardown = false)
            return
        }
        AudioShare.dropKept()
        // One capture grant at a time (audit e1): never end a running screen share to start this one. Instant screen's
        // idle kept capture is no share: the consent window lets it go when phone audio takes the grant (M15).
        if (!mic && !HelperAudio.alive(this)) {
            captureClash(Capture.PhoneAudio, screenLive = ScreenShare.sharingWith.value != null || ScreenShare.waiting.value, audioCapturing = false)?.let { why ->
                Log.i(TAG, "AUDIO request from ${e.peerName} refused: the screen is shared")
                notifyInfo(this, "Phone audio did not start", why)
                AudioShare.abort(AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer), dev.phonebridge.app.audio.AudioReason.BUSY, teardown = false)
                return
            }
        }
        if (AudioShare.debugTone && applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            val src = dev.phonebridge.app.audio.AudioSource.PLAYBACK
            AudioShare.launchTone(this, AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer))
            return
        }
        if (!mic) {
            val prefs = Prefs(this)
            val kind = dev.phonebridge.app.audio.chooseCapture(
                dev.phonebridge.app.audio.AudioSource.PLAYBACK, prefs.audioSilencePhone, HelperAudio.alive(this),
            )
            if (dev.phonebridge.app.audio.startsWithoutWindow(kind, allowsUnasked(ConsentKind.Audio, audioPeer))) {
                val a = AudioAsk(e.id, e.peerName, dev.phonebridge.app.audio.AudioSource.PLAYBACK, e.sampleRate.toInt(), e.channels.toInt(), audioPeer)
                val reason = AudioShare.prepareHelper()
                if (reason != null) AudioShare.abort(a, reason, teardown = false) else AudioShare.launch(this, a, null, helper = true)
                return
            }
        }
        val ask = Intent(this, AudioConsentActivity::class.java)
            .putExtra("id", e.id.toLong())
            .putExtra("peer", e.peerName)
            .putExtra("peerId", audioPeer)
            .putExtra("source", e.source.toInt())
            .putExtra("rate", e.sampleRate.toInt())
            .putExtra("channels", e.channels.toInt())
            .putExtra("at", android.os.SystemClock.elapsedRealtime())
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val locked = getSystemService(android.app.KeyguardManager::class.java).isKeyguardLocked
        val noteId = askNoteId(ConsentKind.Audio, e.id)
        val n = Notification.Builder(this, CH_CONTROL)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(askTitle(if (mic) "hear your microphone" else "hear this phone's audio", e.peerName, locked))
            .setContentText(askBody(locked))
            .setContentIntent(PendingIntent.getActivity(this, askPendingCode(noteId, 0), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setTimeoutAfter(30_000)
            .setAutoCancel(true)
            .build()
        getSystemService(NotificationManager::class.java).notify(noteId, n)
        runCatching { startActivity(ask) }.onFailure { Log.i(TAG, "AUDIO ask window not allowed: $it") }
        Log.i(TAG, "AUDIO request from ${e.peerName} source=${e.source}")
    }

    /** The service types in force: connectedDevice always, plus mediaProjection, camera and microphone while in use. */
    private var projecting = false
    private var cameraOn = false
    private var audioProjecting = false
    private var micOn = false

    // Same monitor as updateStatus: an older title must not be posted after a newer one (review I3).
    @Synchronized
    private fun applyTypes(): Boolean = try {
        var types = ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
        if (projecting || audioProjecting) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        if (micOn && Build.VERSION.SDK_INT >= 30) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        if (cameraOn && Build.VERSION.SDK_INT >= 30) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA
        val st = Bridge.status(this, serviceUp = true)
        startForeground(ONGOING_ID, statusNotification(st), types)
        statusText = st.key
        statusSwiped = false
        true
    } catch (t: Throwable) {
        Log.e(TAG, "SERVICE types refused (projection=$projecting camera=$cameraOn): $t")
        false
    }

    /** Phone audio holds Android's capture grant now (see [captureClash]). */
    fun audioCapturing(): Boolean = audioProjecting

    /** While sharing the screen the service also runs as mediaProjection (Android 14+ rule). */
    fun enterProjection(): Boolean {
        projecting = true
        return applyTypes().also { if (!it) projecting = false }
    }

    /** Phone audio sharing: playback capture needs the mediaProjection type, the microphone the microphone type. */
    fun enterAudio(source: dev.phonebridge.app.audio.AudioSource): Boolean {
        val mic = source == dev.phonebridge.app.audio.AudioSource.MICROPHONE
        if (mic) micOn = true else audioProjecting = true
        return applyTypes().also {
            if (!it) {
                if (mic) micOn = false else audioProjecting = false
            }
        }
    }

    fun leaveAudio(source: dev.phonebridge.app.audio.AudioSource) {
        if (source == dev.phonebridge.app.audio.AudioSource.MICROPHONE) micOn = false else audioProjecting = false
        applyTypes()
    }

    fun leaveProjection() {
        projecting = false
        applyTypes()
    }

    /** While the camera is on the service also runs as camera (entered while our window is visible). */
    fun enterCamera(): Boolean {
        cameraOn = true
        return applyTypes().also { if (!it) cameraOn = false }
    }

    fun leaveCamera() {
        cameraOn = false
        applyTypes()
    }

    /**
     * A PC asks for control and Relay control is off, as it is after every session (banking apps
     * refuse to open while it is on). Opens its settings when Android allows that; from the
     * background Android refuses without an error, so the notification is always posted too.
     */
    private fun sendToControlSettings(peer: String) {
        Log.i(TAG, "CONTROL request from $peer: Relay control is off, sending the user to its settings")
        val settings = controlSettingsIntent(this)
        val n = Notification.Builder(this, CH_CONTROL)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("$peer wants to control this phone")
            .setContentText("Tap, then turn on \u201c$APP_NAME control\u201d")
            .setContentIntent(PendingIntent.getActivity(this, 46, settings, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setCategory(Notification.CATEGORY_CALL)
            .setTimeoutAfter(40_000)
            .setAutoCancel(true)
            .build()
        getSystemService(NotificationManager::class.java).notify(CONTROL_ASK_ID, n)
        runCatching { startActivity(settings) }.onFailure { Log.i(TAG, "CONTROL settings not opened: $it") }
    }

    /** True (and the person is told) when this PC is set to Never for this kind of request: it is refused unasked. */
    private fun blockedByNever(kind: dev.phonebridge.app.devices.ConsentKind, peerId: String, peerName: String): Boolean {
        if (consentStep(Prefs(this).pcAllow(peerId, kind), keyguardLocked()) != ConsentStep.AutoDeny) return false
        Log.i(TAG, "${kind.key.uppercase()} request from $peerName blocked: set to Never")
        AppLog.event("events", "consent_blocked", "kind" to kind.key)
        // One note per PC and kind a minute: a PC that keeps asking must not fill the shade.
        val now = android.os.SystemClock.elapsedRealtime()
        val key = "$peerId/${kind.key}"
        if (dev.phonebridge.app.devices.shouldNotifyBlock(blockNoted[key], now)) {
            blockNoted[key] = now
            notifyInfo(this, "Request blocked", dev.phonebridge.app.devices.blockedText(kind, peerName))
        }
        return true
    }

    private val blockNoted = HashMap<String, Long>()

    private fun allowsUnasked(kind: dev.phonebridge.app.devices.ConsentKind, peerId: String): Boolean =
        consentStep(Prefs(this).pcAllow(peerId, kind), keyguardLocked()) == ConsentStep.AutoAllow

    private fun askControl(e: PbEvent.ControlRequest) {
        val peerId = askPeerId(e.peerId, Bridge.node?.peers()?.map { it.id }.orEmpty())
        if (blockedByNever(ConsentKind.Control, peerId, e.peerName)) {
            Bridge.node?.answerOffer(e.id, false)
            return
        }
        if (allowsUnasked(ConsentKind.Control, peerId)) {
            Bridge.node?.answerOffer(e.id, true)
            Log.i(TAG, "CONTROL request from ${e.peerName}: always allowed")
            return
        }
        val noteId = askNoteId(ConsentKind.Control, e.id)
        askNotes[e.id] = AskNote(noteId, ConsentKind.Control)
        fun answer(accept: Boolean) = PendingIntent.getBroadcast(
            this, askPendingCode(noteId, if (accept) 2 else 1),
            Intent(this, OfferReceiver::class.java).putExtra("offer", e.id.toLong()).putExtra("accept", accept).putExtra("nid", noteId).putExtra("control", true),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val ask = Intent(this, ControlRequestActivity::class.java)
            .putExtra("id", e.id.toLong())
            .putExtra("peer", e.peerName)
            .putExtra("peerId", peerId)
            .putExtra("at", android.os.SystemClock.elapsedRealtime())
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val n = Notification.Builder(this, CH_CONTROL)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("${e.peerName} wants to control this phone")
            .setContentText("Its mouse and keyboard would work here until you stop it")
            .setContentIntent(PendingIntent.getActivity(this, askPendingCode(noteId, 0), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .addAction(Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_DENY, answer(false)).build())
            .addAction(
                // Control of the phone must not be granted from a locked screen: from Android 12 the
                // action asks for the unlock; before that, and whenever Relay's own unlock gate is on, Allow once
                // opens the question (behind that gate). "Always allow" is in the question only: a notification
                // button never stores an answer.
                if (allowActionOpensActivity(Build.VERSION.SDK_INT, Prefs(this).unlockGate)) {
                    Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_ALLOW_ONCE, PendingIntent.getActivity(this, askPendingCode(noteId, 3), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)).build()
                } else {
                    Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_ALLOW_ONCE, answer(true)).apply {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAuthenticationRequired(true)
                    }.build()
                },
            )
            .setCategory(Notification.CATEGORY_CALL)
            .setTimeoutAfter(30_000)
            .setAutoCancel(true)
            .build()
        getSystemService(NotificationManager::class.java).notify(noteId, n)
        runCatching { startActivity(ask) }.onFailure { Log.i(TAG, "CONTROL ask window not allowed: $it") }
        Log.i(TAG, "CONTROL request from ${e.peerName}")
    }

    /** Quiet progress for a file on its way (one per direction). */
    private fun notifyProgress(e: PbEvent.TransferProgress) {
        val id = if (e.incoming) PROGRESS_IN_ID else PROGRESS_OUT_ID
        if (e.done >= e.total) {
            cancelProgress(e.incoming)
            return
        }
        val pct = if (e.total == 0uL) 0 else (e.done.toDouble() * 100 / e.total.toDouble()).toInt()
        val now = android.os.SystemClock.elapsedRealtime()
        val started = progressStart.compute(e.incoming) { _, old -> if (old != null && old.first == e.name && e.done >= old.third) old else Triple(e.name, now, e.done) }!!
        val line = transferLine(e.done.toLong() - started.third.toLong(), e.total.toLong() - started.third.toLong(), now - started.second)
        val stop = PendingIntent.getBroadcast(
            this, if (e.incoming) 61 else 60,
            Intent(this, TransferReceiver::class.java).putExtra("do", "cancel").putExtra("incoming", e.incoming),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = Notification.Builder(this, CH_PROGRESS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(if (e.incoming) "Receiving ${e.name}" else "Sending ${e.name}")
            .setContentText("${if (e.incoming) "From" else "To"} ${e.peerName} \u00b7 $pct% \u00b7 $line")
            .addAction(Notification.Action.Builder(null, "Cancel", stop).build())
            .setProgress(100, pct, false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .build()
        getSystemService(NotificationManager::class.java).notify(id, n)
    }

    /** Per direction: file name, when its first progress arrived and how much was done then (for speed and ETA). */
    private val progressStart = java.util.concurrent.ConcurrentHashMap<Boolean, Triple<String, Long, ULong>>()

    private fun cancelProgress(incoming: Boolean) {
        progressStart.remove(incoming)
        getSystemService(NotificationManager::class.java).cancel(if (incoming) PROGRESS_IN_ID else PROGRESS_OUT_ID)
    }

    /** Ids 100..139, reused: at most 40 of our notifications exist at once. */
    private fun nextNotificationId() = 100 + Math.floorMod(nextId.getAndIncrement(), 40)

    private fun notifySimple(title: String, text: String) {
        val n = Notification.Builder(this, CH_EVENTS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            .infoNote(this, text)
            .build()
        getSystemService(NotificationManager::class.java).notify(nextNotificationId(), n)
    }

    /** One quiet line: how Relay stands with the PC (see [Bridge.status]). Tap opens the app. */
    private fun statusNotification(st: RelayStatus = Bridge.status(this, serviceUp = true)): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val swiped = PendingIntent.getBroadcast(
            this, 0, Intent(ACTION_STATUS_DISMISSED).setPackage(packageName), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, CH_STATUS)
            .setSmallIcon(R.drawable.ic_stat_bridge)
            // No "last seen" here (Home has it): a notification that sits for hours isn't the place for a time.
            .setContentTitle(st.title)
            // Why it is not connected, when this phone knows (ruling P17): the line ruling P2 promised.
            .setContentText(st.detail)
            .setOngoing(true)
            .setShowWhen(false)
            .setContentIntent(open)
            .setDeleteIntent(swiped)
            .build()
    }

    /** Screen on: redraw the status at once (it may say "5 min ago" from an hour ago). */
    private val screenWatch = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            Bridge.screenOn.value = i.action == Intent.ACTION_SCREEN_ON
            syncTouchWatch(c)
            syncLink(c)
        }
    }

    // Called from the events thread, the main thread and network callbacks: one at a time, or an older title can
    // be posted after a newer one and stay.
    @Synchronized
    fun updateStatus() {
        // After stopForeground a notify would leave a stale status line behind.
        if (destroyed) return
        // One look at the status: the title recorded is the one posted.
        val st = Bridge.status(this, serviceUp = true)
        val text = st.key
        if (statusPostNeeded(statusText, text, statusSwiped, forced = false, important = Bridge.controlledBy.value != null)) {
            // Checked again right before the post: the service may have been destroyed while the status was worked out.
            if (destroyed) return
            statusText = text
            getSystemService(NotificationManager::class.java).notify(ONGOING_ID, statusNotification(st))
            // On screen again: the swipe is over, so the title that follows (control ended) is posted too.
            statusSwiped = statusSwipedAfter(posted = true, swiped = statusSwiped)
        }
        refreshTile(this)
        // Node up, PC paired or removed, control started or ended (all come through here).
        RelayWidget.update(this)
    }

    companion object {
        private const val ACTION_STATUS_DISMISSED = "dev.phonebridge.app.STATUS_DISMISSED"

        /** The running service (screen sharing changes its foreground type). */
        @Volatile var instance: PbService? = null


        const val ACTION_STOP = "dev.phonebridge.app.STOP"
        private const val ACTION_REFRESH = "dev.phonebridge.app.REFRESH"

        /** A send from this phone ended without finishing: drop its progress bar. */
        fun cancelOutgoingProgress(ctx: Context) {
            ctx.getSystemService(NotificationManager::class.java).cancel(PROGRESS_OUT_ID)
        }

        /** Pairing changed: refresh the status line and the tile. */
        fun refresh(ctx: Context) {
            // Only a service that is up: during onDestroy a late event must not start a new one.
            if (Bridge.running.value && instance != null) ctx.startService(Intent(ctx, PbService::class.java).setAction(ACTION_REFRESH))
        }
    }
}

/** Writes a received clip to the clipboard when the user taps "Copy". */
/** A clipboard note was swiped away or timed out: its text is not kept in memory for a button that is gone. */
class ClipDropReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getIntExtra("id", -1)
        synchronized(Bridge.pendingClips) { Bridge.pendingClips.remove(id) }
    }
}

class CopyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getIntExtra("id", -1)
        val (text, sensitive) = synchronized(Bridge.pendingClips) { Bridge.pendingClips.remove(id) } ?: run {
            // Phone Bridge restarted since this notification was posted.
            context.getSystemService(NotificationManager::class.java).cancel(id)
            android.widget.Toast.makeText(context, "That clip is no longer available", android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        // Fingerprinted first, like every text from a PC, so the clipboard watcher never sends it back.
        pcTextToClipboard(text, { ClipFingerprints.remember(context, it) }) {
            val clip = ClipData.newPlainText("$APP_NAME", it)
            if (sensitive) {
                clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
            }
            context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        }
        context.getSystemService(NotificationManager::class.java).cancel(id)
        Log.i(TAG, "COPIED clip $id to clipboard")
    }
}

/** Accept/Decline buttons on an incoming-file notification. */
/** "Stop" and "Restore brightness" on the screen-sharing notification. */
class ScreenReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "stop" -> {
                ScreenShare.stop(userStopped = true)
                // A fresh process (the old one died) has nothing to stop; the stale bar must still go.
                context.getSystemService(NotificationManager::class.java).cancel(SCREEN_SHARE_ID)
            }
            "bright" -> {
                ControlService.instance?.setDim(false)
                ScreenShare.dimEnded()
            }
        }
    }
}

class CameraReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "stop" -> {
                CameraShare.stop(userStopped = true)
                context.getSystemService(NotificationManager::class.java).cancel(CAMERA_SHARE_ID)
            }
            "lens" -> CameraShare.switchLens()
        }
    }
}

/** This process has looked for a copy the one before it was killed in. */
private val halfSaveChecked = java.util.concurrent.atomic.AtomicBoolean(false)

/**
 * Share notices and questions with no service behind them are stale: nothing is shared and nothing can answer. Run by a
 * new service, a service that stops or was refused the foreground, and recovery when no service is coming.
 */
fun clearStaleSharing(ctx: Context) {
    val nm = ctx.getSystemService(NotificationManager::class.java)
    SHARE_NOTICE_IDS.forEach { nm.cancel(it) }
    // Questions of the old process can no longer be answered (each has its own id now, e7).
    runCatching { nm.activeNotifications.filter { isAskNoteId(it.id) }.forEach { nm.cancel(it.id) } }
}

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
    val n = Notification.Builder(ctx, "control")
        .setSmallIcon(R.drawable.ic_stat_bridge)
        .setContentTitle(cameraShareTitle(peer, reconnecting))
        .setContentText(if (reconnecting) "The link dropped. Nothing is being sent" else "Your camera is a webcam on that PC")
        .setOngoing(true)
        .addAction(Notification.Action.Builder(null, "Stop", action("stop", 52)).build())
        .addAction(Notification.Action.Builder(null, "Switch lens", action("lens", 53)).build())
        .build()
    nm.notify(CAMERA_SHARE_ID, n)
}

/** The camera notice's title. */
fun cameraShareTitle(peer: String, reconnecting: Boolean): String =
    if (reconnecting) "Reconnecting the camera to $peer" else "Camera in use by $peer"

/** What a node that is shutting down may not start: nothing could update or answer it. */
fun dropsWhileStopping(e: PbEvent): Boolean = e is PbEvent.TransferProgress || e is PbEvent.IncomingOffer ||
    e is PbEvent.ControlRequest || e is PbEvent.ScreenRequest || e is PbEvent.CameraRequest || e is PbEvent.AudioRequest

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
    val n = Notification.Builder(ctx, "control")
        .setSmallIcon(R.drawable.ic_stat_bridge)
        // During the grace after a dropped link nothing is sent: it says "Reconnecting", not "Sharing" (e8).
        .setContentTitle(screenShareTitle(peer, reconnecting = ScreenShare.waiting.value))
        .setContentText(screenShareText(ScreenShare.touchUsable(), ScreenShare.inputWasIgnored()))
        .setOngoing(true)
        .addAction(Notification.Action.Builder(null, "Stop", action("stop", 50)).build())
        .addAction(Notification.Action.Builder(null, "Restore brightness", action("bright", 51)).build())
        .build()
    nm.notify(SCREEN_SHARE_ID, n)
}

/** "Cancel" on a progress notification and "Retry" on a failed send. */
class TransferReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.getStringExtra("do")) {
            "cancel" -> {
                val incoming = intent.getBooleanExtra("incoming", false)
                if (!incoming) OutgoingShare.cancelRequested = true
                Bridge.node?.cancelTransfers(incoming)
                Log.i(TAG, "TRANSFER cancel requested incoming=$incoming")
            }
            "retry" -> {
                val id = intent.getLongExtra("retry", -1)
                context.getSystemService(NotificationManager::class.java).cancel(intent.getIntExtra("nid", 0))
                OutgoingShare.retry(context.applicationContext, id)
            }
        }
    }
}

class OfferReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val offer = intent.getLongExtra("offer", -1)
        val accept = intent.getBooleanExtra("accept", false)
        // The gate may have been turned on after this notice was posted: its button must not answer past it.
        val prefs = Prefs(context)
        val gated = if (intent.getBooleanExtra("control", false)) prefs.unlockGate else acceptNeedsUnlock(prefs.unlockGate, prefs.askUnlockForFiles)
        if (!actionMayAnswer(accept, gated)) {
            android.widget.Toast.makeText(context, "Open $APP_NAME to answer: it asks you to unlock first", android.widget.Toast.LENGTH_LONG).show()
            return
        }
        Bridge.node?.answerOffer(offer.toULong(), accept)
        PbService.instance?.askAnswered(offer.toULong())
        context.getSystemService(NotificationManager::class.java).cancel(intent.getIntExtra("nid", 0))
        // Answered from the notification: close the popup asking the same thing.
        ControlRequestActivity.answeredElsewhere(offer)
        Log.i(TAG, "OFFER $offer answered accept=$accept")
    }
}
