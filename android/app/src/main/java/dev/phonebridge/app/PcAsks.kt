package dev.phonebridge.app

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.util.Log
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.ConsentStep
import dev.phonebridge.app.devices.consentStep
import uniffi.pb_ffi.PbEvent

private const val TAG = "PhoneBridge"

/**
 * A paired PC asks for something: refuse, allow or put the question to the person, one notification per question.
 */
internal class PcAsks(private val svc: PbService, private val notes: EventNotes) {
    /** A question's notification on screen: its id (one per request, see [askNoteId]) and its kind (null: a file offer). */
    private data class AskNote(val id: Int, val kind: ConsentKind?)

    /** Question id -> notification still on screen for it. */
    private val askNotes = java.util.concurrent.ConcurrentHashMap<ULong, AskNote>()

    /** When a refusal was last noted, by [mayNote]'s key. Phone audio asks from a thread of its own. */
    private val blockNoted = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** Answered (from a notification button or a window): AskEnded will not come for it. */
    fun answered(id: ULong) { askNotes.remove(id) }

    /** The PC gave up on question `id` before it was answered (or the time ran out): exactly its notification goes. */
    fun ended(id: ULong) {
        val note = askNotes.remove(id) ?: return
        svc.getSystemService(NotificationManager::class.java).cancel(note.id)
        when (note.kind) {
            ConsentKind.Control -> ControlRequestActivity.answeredElsewhere(id.toLong())
            ConsentKind.Screen -> ScreenConsentActivity.withdrawn(id)
            ConsentKind.Camera -> CameraConsentActivity.withdrawn(id)
            ConsentKind.Audio, null -> {}
        }
        Log.i(TAG, "ASK $id ended without an answer")
    }

    /** A PC asks to see this screen: resume within the grace, else ask. */
    fun screen(e: PbEvent.ScreenRequest) {
        val peerId = paired(e.peerId)
        // Never is checked before the grace resume: a PC set to Never must not slip back in through it.
        if (blockedByNever(ConsentKind.Screen, peerId, e.peerName)) {
            Bridge.node?.answerScreen(e.id, null)
            return
        }
        if (e.resume && ScreenShare.resume(e.id)) return
        // One capture grant at a time (audit e1): never end a running phone-audio share to start this one.
        captureClash(Capture.Screen, screenLive = false, audioCapturing = svc.audioCapturing())?.let { why ->
            Log.i(TAG, "SCREEN request from ${e.peerName} refused: phone audio is captured")
            notifyInfo(svc, "Screen sharing did not start", why)
            Bridge.node?.answerScreen(e.id, null)
            return
        }
        if (ScreenShare.armed != null && allowsUnasked(ConsentKind.Screen, peerId)) {
            val a = ScreenAsk(
                e.id, e.peerName, e.maxLongSide.toInt(), e.sharp, e.dim,
                List(e.codecs.size) { e.codecs[it].toInt() and 0xff },
                peerId,
            )
            android.os.Handler(svc.mainLooper).post { ScreenShare.startArmed(a) }
            Log.i(TAG, "SCREEN request from ${e.peerName}: instant")
            return
        }
        val ask = window(ScreenConsentActivity::class.java, e.id, e.peerName, peerId)
            .putExtra("armed", tapped(e.armed))
            .putExtra("maxLong", e.maxLongSide.toInt())
            .putExtra("sharp", e.sharp)
            .putExtra("dim", e.dim)
            .putExtra("codecs", IntArray(e.codecs.size) { e.codecs[it].toInt() and 0xff })
        question(ConsentKind.Screen, e.id, askTitle("share your screen", e.peerName, svc.keyguardLocked()), askBody(svc.keyguardLocked()), ask)
        Log.i(TAG, "SCREEN request from ${e.peerName} resume=${e.resume}")
    }

    /** A PC asks to use this camera: resume within the grace, else ask. */
    fun camera(e: PbEvent.CameraRequest) {
        val peerId = paired(e.peerId)
        if (blockedByNever(ConsentKind.Camera, peerId, e.peerName)) {
            Bridge.node?.answerCamera(e.id, null)
            return
        }
        if (e.resume && CameraShare.resume(e.id)) return
        val ask = window(CameraConsentActivity::class.java, e.id, e.peerName, peerId)
            .putExtra("armed", tapped(e.armed))
            .putExtra("lens", e.lens.toInt())
            .putExtra("width", e.width.toInt())
            .putExtra("height", e.height.toInt())
            .putExtra("codecs", IntArray(e.codecs.size) { e.codecs[it].toInt() and 0xff })
        question(ConsentKind.Camera, e.id, askTitle("use your camera", e.peerName, svc.keyguardLocked()), askBody(svc.keyguardLocked()), ask)
        Log.i(TAG, "CAMERA request from ${e.peerName} resume=${e.resume}")
    }

    private fun refuseAudio(e: PbEvent.AudioRequest) {
        Bridge.node?.answerAudioRefuse(e.id, dev.phonebridge.app.audio.AudioReason.DECLINED.code.toUByte())
    }

    /**
     * A PC asks for this phone's audio. Playback: Relay's dialog (unless the setting skips it), then
     * Android's capture dialog. Microphone: Relay's dialog every time. The window does the steps; the
     * notification is the fallback when Android refuses to open it from the background.
     */
    fun audio(e: PbEvent.AudioRequest) {
        // The PC's retry after a dead link: the kept capture, or a quiet no. Never a question.
        if (e.resume) {
            AudioShare.resumeKept(e, blockedByNever(ConsentKind.Audio, paired(e.peerId), e.peerName))
            return
        }
        val mic = e.source.toInt() == 1
        // Starting the helper takes seconds and the PC waits for up to 40: never on the events thread.
        val prefs = Prefs(svc)
        if (helperAskWaits(dev.phonebridge.app.audio.HELPER_OFFERED, mic, prefs.audioHelperPaired, prefs.audioSilencePhone)) {
            Thread({
                HelperStarter.ensure(svc, asked = true)
                answerAudio(e, mic)
            }, "pb-audio-ask").start()
        } else {
            answerAudio(e, mic)
        }
    }

    private fun answerAudio(e: PbEvent.AudioRequest, mic: Boolean) {
        // The helper start above takes seconds: Relay may have been turned off meanwhile.
        if (svc.stopped) return refuseAudio(e)
        val audioPeer = paired(e.peerId)
        val src = if (mic) dev.phonebridge.app.audio.AudioSource.MICROPHONE else dev.phonebridge.app.audio.AudioSource.PLAYBACK
        val asked = AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer)
        if (blockedByNever(ConsentKind.Audio, audioPeer, e.peerName)) {
            AudioShare.abort(asked, dev.phonebridge.app.audio.AudioReason.DECLINED, teardown = false)
            return
        }
        // Held for a PC whose link died: only that PC replaces it (audit e2); another one is told it is busy. By id
        // (M10): two PCs may share a name.
        if (!dev.phonebridge.app.audio.freshRequestTakesHold(AudioShare.heldPcId(), audioPeer)) {
            Log.i(TAG, "AUDIO request from ${e.peerName} refused: the capture is held for ${AudioShare.heldFor.value}")
            AudioShare.abort(asked, dev.phonebridge.app.audio.AudioReason.BUSY, teardown = false)
            return
        }
        AudioShare.dropKept()
        // One capture grant at a time (audit e1): never end a running screen share to start this one. Instant screen's
        // idle kept capture is no share: the consent window lets it go when phone audio takes the grant (M15).
        if (!mic && !HelperAudio.alive(svc)) {
            captureClash(Capture.PhoneAudio, screenLive = ScreenShare.sharingWith.value != null || ScreenShare.waiting.value, audioCapturing = false)?.let {
                Log.i(TAG, "AUDIO request from ${e.peerName} refused: the screen is shared")
                // The one notice is abort's.
                AudioShare.abort(asked, dev.phonebridge.app.audio.AudioReason.BUSY, teardown = false)
                return
            }
        }
        if (AudioShare.debugTone && svc.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            val src = dev.phonebridge.app.audio.AudioSource.PLAYBACK
            AudioShare.launchTone(svc, AudioAsk(e.id, e.peerName, src, e.sampleRate.toInt(), e.channels.toInt(), audioPeer))
            return
        }
        if (!mic) {
            val prefs = Prefs(svc)
            val kind = dev.phonebridge.app.audio.chooseCapture(
                dev.phonebridge.app.audio.AudioSource.PLAYBACK, prefs.audioSilencePhone, HelperAudio.alive(svc),
            )
            if (dev.phonebridge.app.audio.startsWithoutWindow(kind, allowsUnasked(ConsentKind.Audio, audioPeer))) {
                val reason = AudioShare.prepareHelper()
                if (reason != null) AudioShare.abort(asked, reason, teardown = false) else AudioShare.launch(svc, asked, null, helper = true)
                return
            }
        }
        val ask = window(AudioConsentActivity::class.java, e.id, e.peerName, audioPeer)
            .putExtra("armed", tapped(e.armed))
            .putExtra("source", e.source.toInt())
            .putExtra("rate", e.sampleRate.toInt())
            .putExtra("channels", e.channels.toInt())
        question(ConsentKind.Audio, e.id, askTitle(if (mic) "hear your microphone" else "hear this phone's audio", e.peerName, svc.keyguardLocked()), askBody(svc.keyguardLocked()), ask)
        Log.i(TAG, "AUDIO request from ${e.peerName} source=${e.source}")
    }

    /**
     * A PC asks for control and Relay control is off, as it is after every session (banking apps
     * refuse to open while it is on). Opens its settings when Android allows that; from the
     * background Android refuses without an error, so the notification is always posted too.
     */
    fun controlIsOff(peer: String) {
        Log.i(TAG, "CONTROL request from $peer: Relay control is off, sending the user to its settings")
        val settings = controlSettingsIntent(svc)
        val n = Notification.Builder(svc, askChannel(svc.getSystemService(NotificationManager::class.java)))
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle("$peer wants to control this phone")
            .expanding("Tap, then turn on \u201c$APP_NAME control\u201d")
            .setContentIntent(PendingIntent.getActivity(svc, 46, settings, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setCategory(Notification.CATEGORY_CALL)
            .setTimeoutAfter(40_000)
            .setAutoCancel(true)
            .build()
        svc.getSystemService(NotificationManager::class.java).notify(CONTROL_ASK_ID, n)
        runCatching { svc.startActivity(settings) }.onFailure { Log.i(TAG, "CONTROL settings not opened: $it") }
    }

    /** True (and the person is told) when this PC is set to Never for this kind of request: it is refused unasked. */
    private fun blockedByNever(kind: dev.phonebridge.app.devices.ConsentKind, peerId: String, peerName: String): Boolean {
        if (consentStep(Prefs(svc).pcAllow(peerId, kind), svc.keyguardLocked()) != ConsentStep.AutoDeny) return false
        Log.i(TAG, "${kind.key.uppercase()} request from $peerName blocked: set to Never")
        AppLog.event("events", "consent_blocked", "kind" to kind.key)
        // One note per PC and kind a minute: a PC that keeps asking must not fill the shade.
        if (mayNote("$peerId/${kind.key}")) notifyInfo(svc, "Request blocked", dev.phonebridge.app.devices.blockedText(kind, peerName))
        return true
    }

    private fun allowsUnasked(kind: dev.phonebridge.app.devices.ConsentKind, peerId: String): Boolean =
        consentStep(Prefs(svc).pcAllow(peerId, kind), svc.keyguardLocked()) == ConsentStep.AutoAllow

    fun control(e: PbEvent.ControlRequest) {
        val peerId = paired(e.peerId)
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
        fun answer(accept: Boolean) = PendingIntent.getBroadcast(
            svc, askPendingCode(noteId, if (accept) 2 else 1),
            Intent(svc, OfferReceiver::class.java).putExtra("offer", e.id.toLong()).putExtra("accept", accept).putExtra("nid", noteId).putExtra("control", true),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val ask = window(ControlRequestActivity::class.java, e.id, e.peerName, peerId)
        question(
            ConsentKind.Control, e.id, "${e.peerName} wants to control this phone",
            "Its mouse and keyboard would work here until you stop it", ask,
        ) {
            addAction(Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_DENY, answer(false)).build())
                .addAction(
                    // Control of the phone must not be granted from a locked screen: from Android 12 the
                    // action asks for the unlock; before that, and whenever Relay's own unlock gate is on, Allow once
                    // opens the question (behind that gate). "Always allow" is in the question only: a notification
                    // button never stores an answer.
                    if (allowActionOpensActivity(Build.VERSION.SDK_INT, Prefs(svc).unlockGate)) {
                        Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_ALLOW_ONCE, PendingIntent.getActivity(svc, askPendingCode(noteId, 3), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)).build()
                    } else {
                        Notification.Action.Builder(null, dev.phonebridge.app.devices.ANSWER_ALLOW_ONCE, answer(true)).apply {
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setAuthenticationRequired(true)
                        }.build()
                    },
                )
                .setCategory(Notification.CATEGORY_CALL)
        }
        Log.i(TAG, "CONTROL request from ${e.peerName}")
    }

    fun offer(e: PbEvent.IncomingOffer) {
        askNotes[e.id] = AskNote(notes.offer(e), null)
    }

    /** The service is stopping: a PC waiting on a share or control is told now instead of waiting its time out. */
    fun refuse(e: PbEvent) {
        when (e) {
            is PbEvent.ScreenRequest -> Bridge.node?.answerScreen(e.id, null)
            is PbEvent.CameraRequest -> Bridge.node?.answerCamera(e.id, null)
            is PbEvent.AudioRequest -> refuseAudio(e)
            is PbEvent.ControlRequest -> Bridge.node?.answerOffer(e.id, false)
            else -> {}
        }
    }

    /** At most one note a minute for each [key]: a PC that keeps asking must not fill the shade. */
    fun mayNote(key: String): Boolean {
        val now = android.os.SystemClock.elapsedRealtime()
        if (!dev.phonebridge.app.devices.shouldNotifyBlock(blockNoted[key], now)) return false
        blockNoted[key] = now
        return true
    }

    /** The tap counts only if the phone was unlocked when the request came: a window opened locked stays a question. */
    private fun tapped(armed: Boolean) = armed && !svc.keyguardLocked()

    private fun paired(peerId: String) = askPeerId(peerId, Bridge.node?.peers()?.map { it.id }.orEmpty())

    /** The window that puts the question; what this kind needs besides is added by the caller. */
    private fun window(activity: Class<*>, id: ULong, peer: String, peerId: String) = Intent(svc, activity)
        .putExtra("id", id.toLong())
        .putExtra("peer", peer)
        .putExtra("peerId", peerId)
        .putExtra("at", android.os.SystemClock.elapsedRealtime())
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    /**
     * Always a notification too: Android may refuse to open the window from the background (the accessibility service
     * gives the exemption and is off after a force-stop). The window cancels it when it opens.
     */
    private fun question(kind: ConsentKind, id: ULong, title: String, text: String, ask: Intent, more: Notification.Builder.() -> Unit = {}) {
        val noteId = askNoteId(kind, id)
        // A phone-audio question ends with its own event, not with AskEnded.
        if (kind != ConsentKind.Audio) askNotes[id] = AskNote(noteId, kind)
        val n = Notification.Builder(svc, askChannel(svc.getSystemService(NotificationManager::class.java)))
            .setSmallIcon(R.drawable.ic_stat_bridge)
            .setContentTitle(title)
            .expanding(text)
            .setContentIntent(PendingIntent.getActivity(svc, askPendingCode(noteId, 0), ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setTimeoutAfter(30_000)
            .setAutoCancel(true)
            .apply(more)
            .build()
        svc.getSystemService(NotificationManager::class.java).notify(noteId, n)
        runCatching { svc.startActivity(ask) }.onFailure { Log.i(TAG, "${kind.key.uppercase()} ask window not allowed: $it") }
    }
}

/** Where a PC's question is posted: with "Control requests" turned off it would be dropped, and the request with it. */
fun askChannel(nm: NotificationManager): String =
    if (nm.getNotificationChannel(CH_CONTROL)?.importance == NotificationManager.IMPORTANCE_NONE) CH_EVENTS else CH_CONTROL

/** What a node that is shutting down may not start: nothing could update or answer it. */
fun dropsWhileStopping(e: PbEvent): Boolean = e is PbEvent.TransferProgress || e is PbEvent.IncomingOffer ||
    e is PbEvent.ControlRequest || e is PbEvent.ScreenRequest || e is PbEvent.CameraRequest || e is PbEvent.AudioRequest
