package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PersistableBundle
import android.util.Log
import dev.phonebridge.app.widget.RelayWidget
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.pb_ffi.EventListener
import uniffi.pb_ffi.PbEvent
import uniffi.pb_ffi.startNode

private const val TAG = "PhoneBridge"
private const val PORT = 47100
private const val CH_STATUS = "status"
internal const val CH_EVENTS = "events"
private const val ONGOING_ID = 1
/** The most a stop waits on the main thread for the volume to come back. */
private const val VOLUME_WAIT_MS = 30L
internal const val CH_PROGRESS = "progress"
internal const val PROGRESS_IN_ID = 2
internal const val PROGRESS_OUT_ID = 3
internal const val CH_CONTROL = "control"
/** "Turn on Relay control" for a waiting control request; the questions themselves have one id each ([askNoteId]). */
const val CONTROL_ASK_ID = 4
const val SCREEN_SHARE_ID = 7
const val CAMERA_SHARE_ID = 9
/**
 * The phone's battery, told to the PCs. Registered only while a link is held, so an idle phone is never woken for it.
 */
object BatteryWatch {
    /** Sent off the main thread, in order. */
    internal var run: java.util.concurrent.Executor =
        java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-battery") }
    private var receiver: android.content.BroadcastReceiver? = null
    private var said: Pair<Int, Boolean>? = null

    @Synchronized
    fun sync(ctx: Context, linked: Boolean) {
        if (linked == (receiver != null)) return
        val app = ctx.applicationContext
        if (!linked) {
            receiver?.let { runCatching { app.unregisterReceiver(it) } }
            receiver = null
            said = null
            return
        }
        val r = object : android.content.BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) = heard(i)
        }
        receiver = r
        // Sticky: the level as it is now arrives at once.
        androidx.core.content.ContextCompat.registerReceiver(
            app, r, android.content.IntentFilter(Intent.ACTION_BATTERY_CHANGED),
            androidx.core.content.ContextCompat.RECEIVER_NOT_EXPORTED,
        )
    }

    /** Android also reports temperature and voltage: only a new level or charger goes out. */
    @Synchronized
    private fun heard(i: Intent) {
        if (receiver == null) return
        val level = i.getIntExtra(android.os.BatteryManager.EXTRA_LEVEL, -1)
        val scale = i.getIntExtra(android.os.BatteryManager.EXTRA_SCALE, -1)
        if (level < 0 || scale <= 0) return
        val status = i.getIntExtra(android.os.BatteryManager.EXTRA_STATUS, -1)
        val now = level * 100 / scale to
            (status == android.os.BatteryManager.BATTERY_STATUS_CHARGING || status == android.os.BatteryManager.BATTERY_STATUS_FULL)
        if (now == said) return
        said = now
        run.execute { runCatching { Bridge.node?.setBattery(now.first.toUByte(), now.second) } }
    }
}

/**
 * Keeps the node reachable while the UI is closed. `connectedDevice` FGS type:
 * no 6-hour limit. Android requires an ongoing notification; it is minimal
 * priority, silent and has no buttons (the Quick Settings tile turns us off).
 * Idle cost is network-driven (no polling): events arrive via [EventListener].
 */
class PbService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val notes = EventNotes(this)
    private val files = ReceivedFiles(this, notes)
    private val asks = PcAsks(this, notes)
    /** Network events are handled here, one at a time, never on Rust's runtime threads. */
    private val events = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-events") }
    private val saves = java.util.concurrent.Executors.newSingleThreadExecutor { r -> Thread(r, "pb-saves") }
    private val router = EventRouter(events, saves)
    @Volatile private var destroyed = false
    internal val stopped get() = destroyed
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
        val route = LanRoute.refresh(this)
        if (route) rediscoverSoon()
        // New networks alone only change the name shown.
        if (Bridge.netsChanged(this) || route) updateStatus()
    }

    /** This phone's own hotspot changes no network Android reports: looked at when somebody looks at the phone. */
    fun lookAtNetwork() { scope.launch { lanChanged() } }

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
        OutgoingShare.restore(applicationContext)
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
        Ring.stop(this)
        if (instance === this) instance = null
        AppLog.event("events", "service_stop")
        AppLog.flush()
        ScreenshotWatcher.stop(this)
        ScreenShare.stop(userStopped = true)
        // The webcam goes with the service: its camera, encoder and "in use" notice must not outlive "Relay is off".
        if (CameraShare.capture != null || CameraShare.usedBy.value != null) CameraShare.stop(userStopped = true)
        // The volume first, and on the volume thread: ending the effect takes a settle the screen must not wait for.
        // The short wait lets the volume steps finish while the service still holds the foreground. Owed until done
        // (the process can die first), and on Android 17, which may ignore it from here, until the next start or app open.
        val app = applicationContext
        val defer = volumeRestoreAction(Build.VERSION.SDK_INT, inForegroundService = false, pending = true) == VolumeAction.Defer
        Prefs(this).pendingVolumeRestore = true
        dev.phonebridge.app.audio.VolumeJobs.shared.runAndWait(VOLUME_WAIT_MS) {
            PhoneSpeaker.restore(app)
            if (!defer) Prefs(app).pendingVolumeRestore = false
        }
        AudioShare.stopAll()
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
        getSystemService(NotificationManager::class.java).run { cancel(PROGRESS_IN_ID); cancel(PROGRESS_OUT_ID) }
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
        // for the delayed write. Write it now, behind the main thread.
        Bridge.scope.launch { Timeline.flush() }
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
                    notifyStartFailed(this)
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
        files.dropHalfSave()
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
                        router.route(event) { e ->
                            try {
                                handle(e, gen)
                            } catch (t: Throwable) {
                                Log.e(TAG, "EVENT handling failed: $t")
                            }
                        }
                    } catch (_: Throwable) {
                        // Executor shut down: the service is going away. The list outlives it, so its row still ends.
                        if (event is PbEvent.TransferEnded) TransferNotes.received(this@PbService, event)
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
        n.setAllowControl(false) // per-PC "Always allow" is applied in PcAsks.control
        n.setNotifyEnabled(prefs.notifyToPc)
        n.setNotifyHandler(NotifyActions)
        n.setRingListener(Ring.listener(this))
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
        Bridge.pcsChanged(this)
        publishShareTargets(this)
        Bridge.nodeReady.value = true
        getSystemService(NotificationManager::class.java).cancel(START_FAILED_ID)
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

    fun askAnswered(id: ULong) = asks.answered(id)

    /** One event of the node, on the events thread. [gen]: the node it came from (see [Bridge.linksChanged]). */
    internal fun handle(event: PbEvent, gen: Long) {
        val e = event.named { id, name -> Bridge.pcs.value.name(id) ?: name }
        // Late events from a node that is shutting down: no progress bar or
        // offer that nothing can update or answer any more. A file that
        // already arrived is still saved.
        if (destroyed && dropsWhileStopping(e)) {
            asks.refuse(e)
            return
        }
        when (e) {
            is PbEvent.ScreenRequest -> asks.screen(e)
            is PbEvent.CameraRequest -> asks.camera(e)
            is PbEvent.AudioRequest -> asks.audio(e)
            is PbEvent.AskEnded -> asks.ended(e.id)
            is PbEvent.AudioAskEnded, is PbEvent.AudioStarted, is PbEvent.AudioEnded, is PbEvent.AudioRefused -> AudioShare.onEvent(e)
            is PbEvent.PcAudioRefused -> dev.phonebridge.app.ui.home.PhoneStarts.refused(e.peerId, e.peerName)
            is PbEvent.Clipboard -> notes.clip(e.peerName, e.text, e.sensitive)
            is PbEvent.ClipboardPull -> PullClip.handle(this, e.peerId, e.wantImage, e.auto, e.pcChangedAgoMs.toLong())
            is PbEvent.RemoteClipboard -> {
                // Share clipboard: writing the clipboard is allowed in the background.
                writeClipboard(e.text, e.sensitive)
                Log.i(TAG, "CLIPSYNC received from ${e.peerName}${if (e.sensitive) " (sensitive)" else ""}")
                Timeline.add(clipTextEntry(Bridge.shownName(e.peerId, e.peerName), e.text, TlDir.ToPhone, sensitive = e.sensitive))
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
                Timeline.add(clipImageEntry(Bridge.shownName(e.peerId, e.peerName), TlDir.ToPhone, size, dims))
            }
            is PbEvent.FileReceived -> files.save(e)
            is PbEvent.SharedText -> {
                if (e.isLink) notes.link(e.peerName, e.text) else {
                    writeClipboard(e.text, false)
                    // The clipboard was just replaced: say so (F14).
                    notifyInfo(this, "Text from ${e.peerName} copied", "It is on this phone's clipboard. Paste it anywhere")
                }
                val from = Bridge.shownName(e.peerId, e.peerName)
                val entry = if (e.isLink) linkEntry(from, e.text, TlDir.ToPhone) else clipTextEntry(from, e.text, TlDir.ToPhone)
                Timeline.add(entry.copy(said = e.text))
            }
            is PbEvent.IncomingOffer -> asks.offer(e)
            is PbEvent.ControlRequest -> asks.control(e)
            is PbEvent.ControlServiceNeeded -> asks.controlIsOff(e.peerName)
            is PbEvent.TransferEnded -> TransferNotes.received(this, e)
            is PbEvent.TransferFailed -> {
                // Cancelled on this phone: whoever tapped it knows.
                if (e.reason != CANCELLED_HERE) notes.simple(if (isCancelled(e.reason)) "Transfer cancelled" else "A file from ${e.peerName} did not arrive", receiveProblem(e.reason))
            }
            is PbEvent.TransferProgress -> TransferNotes.progress(this, e)
            is PbEvent.Connected -> {
                Log.i(TAG, "Connected: ${e.peerName}")
                Bridge.pcContact(this, opened = true)
                PullClip.connected()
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
                if (asks.mayNote("${e.peerId}/offer")) {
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
            if (Bridge.screenOn.value) lookAtNetwork()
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

        /** Pairing changed: refresh the status line and the tile. */
        fun refresh() {
            // Only a service already running: starting one here, right after a Stop, turned Relay on again.
            Bridge.scope.launch { instance?.updateStatus() }
        }
    }
}

private const val START_FAILED_ID = 17

/** The start gave up; the recovery job tries again every 15 minutes. */
fun notifyStartFailed(ctx: android.content.Context) =
    notifyInfo(ctx, "$APP_NAME couldn't start", "Open $APP_NAME to try again. If this keeps happening, restart your phone", id = START_FAILED_ID)
