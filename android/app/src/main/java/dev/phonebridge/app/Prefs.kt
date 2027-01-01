package dev.phonebridge.app

import android.content.Context
import android.net.Uri
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.devices.AllPcsState
import dev.phonebridge.app.devices.afterRemoval
import dev.phonebridge.app.devices.allPcsOn
import dev.phonebridge.app.devices.allPcsState
import dev.phonebridge.app.devices.allowListKey
import dev.phonebridge.app.devices.askedKey
import dev.phonebridge.app.devices.pairedNowOrStored
import dev.phonebridge.app.devices.prunedAnswers
import dev.phonebridge.app.devices.withAllPcs
import dev.phonebridge.app.devices.withNewPcs
import dev.phonebridge.app.devices.withPcAnswer
import dev.phonebridge.app.devices.cleanNickname
import dev.phonebridge.app.devices.defaultIfStillPaired
import dev.phonebridge.app.devices.keysOfUnpaired
import dev.phonebridge.app.devices.migrateToPerPc as migratePrefsToPerPc
import dev.phonebridge.app.devices.defaultAfterRemoval

/** User settings. Share clipboard is off until the user turns it on. */
private const val NL = "\n"

class Prefs(context: Context) {
    private val appCtx = context.applicationContext
    private val sp = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    /** The app's own debuggable flag (the build config is not generated in this project). */
    private val debugBuild = context.applicationInfo.flags and android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE != 0

    init {
        migrateOnce()
    }

    /** Once per process, before anything reads a setting: older stored settings are brought to [PREFS_VERSION]. */
    private fun migrateOnce() {
        if (migrated) return
        synchronized(Prefs::class.java) {
            if (migrated) return
            val before = sp.all
            val from = prefsVersion(before)
            val (to, after) = migratePrefs(from, before)
            val edit = prefsDiff(before, after + (PREFS_VERSION_KEY to to))
            if (edit.put.isNotEmpty() || edit.remove.isNotEmpty()) {
                val e = sp.edit()
                edit.remove.forEach { e.remove(it) }
                for ((k, v) in edit.put) {
                    when (v) {
                        is Boolean -> e.putBoolean(k, v)
                        is Int -> e.putInt(k, v)
                        is Long -> e.putLong(k, v)
                        is Float -> e.putFloat(k, v)
                        is String -> e.putString(k, v)
                        is Set<*> -> e.putStringSet(k, v.filterIsInstance<String>().toSet())
                    }
                }
                e.commit() // all of it at once, with the version
            }
            migrated = true
        }
    }

    private companion object {
        @Volatile var migrated = false
    }

    /** Keep the day-by-day log (metadata only). On by default. */
    var keepLogs: Boolean
        get() = sp.getBoolean("keep_logs", true)
        set(v) = sp.edit().putBoolean("keep_logs", v).apply()

    /** Phone Bridge on (service running, reachable) or off. The tile's state. */
    var enabled: Boolean
        get() = sp.getBoolean("enabled", true)
        set(v) = sp.edit().putBoolean("enabled", v).apply()

    /**
     * The Settings display of a per-PC switch: on only when every paired PC has it on. While Relay is off the PCs come
     * from the list stored when it last ran (BOTH-1 #1); with no PC paired the global value stands.
     */
    private fun allPc(key: String, stored: Boolean): Boolean =
        dev.phonebridge.app.devices.allPcsSwitch(dev.phonebridge.app.devices.pcSwitchFlags(sp.all, key, livePcs(), pairedPcs), stored)

    /** What a gate reads: live when any paired PC has the switch on (the stored PC list while Relay is off). */
    private fun anyPc(key: String, stored: Boolean): Boolean =
        // Read key by key: gates ask on every notification and copy, and `sp.all` would copy every setting.
        dev.phonebridge.app.devices.anyPcSwitch(dev.phonebridge.app.devices.pcSwitchFlags({ sp.getBoolean(it, false) }, key, livePcs(), pairedPcs), stored)

    /** The node's PC list, or null while Relay is off (no node). */
    private fun livePcs(): List<String>? = Bridge.node?.peers()?.map { it.id }

    /** The Settings switch (all PCs). */
    val clipboardSyncAll: Boolean get() = allPc("clipboard_sync", sp.getBoolean("clipboard_sync", false))
    val autoAcceptAll: Boolean get() = allPc("auto_accept", sp.getBoolean("auto_accept", true))
    val notifyToPcAll: Boolean get() = allPc("notifications", sp.getBoolean("notify_to_pc", true))

    var clipboardSync: Boolean
        get() = anyPc("clipboard_sync", sp.getBoolean("clipboard_sync", false))
        set(v) {
            sp.edit().putBoolean("clipboard_sync", v).apply()
            setForAllPcs("clipboard_sync", v)
        }

    /** Also sync text an app marked sensitive (passwords, codes). Off by default. */
    var sendSensitive: Boolean
        get() = sp.getBoolean("send_sensitive", false)
        set(v) = sp.edit().putBoolean("send_sensitive", v).apply()

    /** Apply pictures copied on the PC to this phone's clipboard. Off by default. */
    /** The copy time (`ClipDescription.getTimestamp`) of the last clip an automatic pull sent to a PC. */
    var lastPullSentTs: Long
        get() = sp.getLong("last_pull_sent_ts", 0L)
        set(v) = sp.edit().putLong("last_pull_sent_ts", v).apply()

    /** Received files whose save failed, kept in Relay's received folder (paths): told about once, not at each start. */
    var keptReceived: Set<String>
        get() = sp.getStringSet("kept_received", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("kept_received", v).apply()

    var clipboardImages: Boolean
        get() = sp.getBoolean("clipboard_images", false)
        set(v) = sp.edit().putBoolean("clipboard_images", v).apply()

    /**
     * "Send copies right away": read the clipboard a moment after a touch (keeps Android's overlay notice up).
     * Off by default: measured 2026-11-15, the read lands in the middle of any press or drag longer than 0.7 s
     * (Android reports only the start of a touch), which disturbs text selection.
     */
    var clipboardTouchPush: Boolean
        get() = sp.getBoolean("clipboard_touch_push", false)
        set(v) = sp.edit().putBoolean("clipboard_touch_push", v).apply()

    /** Send each new screenshot to the PC's clipboard. Off by default; needs picture access. */
    var shareScreenshots: Boolean
        get() = sp.getBoolean("share_screenshots", false)
        set(v) = sp.edit().putBoolean("share_screenshots", v).apply()

    /** Keep "Relay control" (accessibility) on after a PC session instead of switching it off. */
    var keepControlOn: Boolean
        get() = sp.getBoolean("keep_control_on", false)
        set(v) = sp.edit().putBoolean("keep_control_on", v).apply()

    /** Keyed fingerprint of the last clipboard text synced either way, so focus changes never
     *  re-send a clipboard that has not changed (survives restarts). See [ClipFingerprints]. */
    var lastClipMac: String?
        get() = sp.getString("last_clip_mac", null)
        set(v) = sp.edit().putString("last_clip_mac", v).apply()

    /**
     * PCs (by peer id) whose control requests start without asking. "Always allow" in the question adds
     * only the PC that asked (as the camera list does). A value saved by an older version
     * ("allow_control": every PC) stays pending until [migrateAllowances] turns it into the paired PCs.
     */
    var allowedControlPcs: Set<String>
        get() = sp.getStringSet("allow_control_pcs", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("allow_control_pcs", v).apply()

    /** "Let my PC control this phone": On only while every paired PC is Always for control (see [allPcsOn]). */
    var allowControl: Boolean
        get() = allPcsOn(sp.all, ConsentKind.Control, pairedForSwitches())
        set(v) = setAllPcs(ConsentKind.Control, v)

    /**
     * The paired PCs as the node listed them when Relay last ran, so the all-PCs switches can speak for every PC
     * while it is off (the node and its list are only there while it runs).
     */
    val pairedPcs: Set<String> get() = sp.getStringSet("paired_pcs", emptySet()).orEmpty().toSet()

    /** Kept at every service start, pairing and removal. */
    fun rememberPaired(ids: List<String>) {
        if (ids.toSet() != pairedPcs) sp.edit().putStringSet("paired_pcs", ids.toSet()).apply()
    }

    /** The PCs a Settings switch speaks for: the node's list while Relay runs, the stored one while it is off. */
    private fun pairedForSwitches(): List<String> = pairedNowOrStored(Bridge.node?.peers()?.map { it.id }, pairedPcs)

    /** Writes what changed between the settings now and [after] (a pure rule's result), in one edit. */
    private fun writeAll(before: Map<String, Any?>, after: Map<String, Any?>) {
        val edit = prefsDiff(before, after)
        if (edit.put.isEmpty() && edit.remove.isEmpty()) return
        val e = sp.edit()
        edit.remove.forEach { e.remove(it) }
        for ((k, v) in edit.put) {
            when (v) {
                is Boolean -> e.putBoolean(k, v)
                is Int -> e.putInt(k, v)
                is Long -> e.putLong(k, v)
                is Float -> e.putFloat(k, v)
                is String -> e.putString(k, v)
                is Set<*> -> e.putStringSet(k, v.filterIsInstance<String>().toSet())
            }
        }
        e.apply()
    }

    /** An all-PCs switch in Settings: every paired PC (from the stored list while Relay is off) follows it. */
    private fun setAllPcs(kind: ConsentKind, on: Boolean) {
        val before = sp.all
        writeAll(before, withAllPcs(before, kind, pairedForSwitches(), on))
        Bridge.answersChanged.intValue++
    }

    /** What an all-PCs switch's line says: every paired PC Always, some, or none. */
    fun allPcs(kind: ConsentKind): AllPcsState = allPcsState(sp.all, kind, pairedForSwitches())

    /**
     * A PC was just paired: it starts at "Ask each time" for everything (ruling P12). Another PC's Always is never
     * inherited; only a switch turned on while no PC was paired gives the first PC Always.
     */
    fun applyNewPcs(pairedBefore: List<String>, pairedAfter: List<String>) {
        val before = sp.all
        writeAll(before, withNewPcs(before, pairedBefore, pairedAfter))
        rememberPaired(pairedAfter)
        Bridge.answersChanged.intValue++
    }

    /** At service start (G9): the stored answers of PCs that are no longer paired go, for all four kinds. */
    fun pruneAnswers(pairedIds: List<String>) {
        val before = sp.all
        writeAll(before, prunedAnswers(before, pairedIds))
    }

    /** Node up, [pairedIds] known: old global "always allow" values become per-PC; removed PCs are dropped. */
    fun migrateAllowances(pairedIds: List<String>) {
        if (pairedIds.isEmpty()) return
        for ((legacy, kind) in listOf("allow_control" to ConsentKind.Control, "allow_screen" to ConsentKind.Screen)) {
            val key = allowListKey(kind)
            val cur = sp.getStringSet(key, emptySet()).orEmpty()
            // A PC the person set to "Ask each time" keeps that answer.
            val open = pairedIds.filter { !sp.getBoolean(askedKey(it, kind), false) }
            val next = pruneAllowed(migrateGlobalAllow(sp.getBoolean(legacy, false), cur, open), pairedIds)
            if (sp.contains(legacy) || next != cur) sp.edit().remove(legacy).putStringSet(key, next).apply()
        }
    }

    /** A PC was removed: what it was allowed goes with it, so pairing it again asks again. */
    fun dropAllowancesExcept(pairedIds: List<String>) {
        rememberPaired(pairedIds)
        // What was typed to a PC that is gone leaves the screen too, not only the store.
        Drafts.of.keys.retainAll(pairedIds.toSet())
        Outbox.keepOnly(appCtx, pairedIds)
        OutgoingShare.keepOnly(appCtx, pairedIds)
        // All four Always lists keep only the remaining PCs, and no all-PCs pending flag survives (C1): a flag set for
        // the PCs that are gone must not hand Always to the next PC paired.
        val before = sp.all
        writeAll(before, afterRemoval(before, pairedIds))
        val e = sp.edit()
        // Everything stored for a PC that is gone (Never answers, switches, nickname) goes with it, so pairing it
        // again starts from the fresh defaults.
        keysOfUnpaired(sp.all.keys, pairedIds).forEach { e.remove(it) }
        defaultIfStillPaired(defaultPc, pairedIds).let { e.putString("default_pc", it ?: "") }
        e.apply()
        // "Let my PC control this phone" reads every paired PC: one fewer can change what it says.
        Bridge.allowControl.value = allowControl
        Bridge.answersChanged.intValue++
    }

    /** The Keystore can no longer open this phone's identity (M3.7, B5): Relay stays off until it is reset. */
    var identityLost: Boolean
        get() = sp.getBoolean("identity_lost", false)
        set(v) = sp.edit().putBoolean("identity_lost", v).apply()

    /** "Phone Bridge stopped" was shown and not yet resolved (shown once, not every 15 min). */
    var stoppedNotified: Boolean
        get() = sp.getBoolean("stopped_notified", false)
        set(v) = sp.edit().putBoolean("stopped_notified", v).apply()

    /** Newest process-exit timestamp already looked at (user stops are detected once). */
    var lastExitSeen: Long
        get() = sp.getLong("last_exit_seen", 0L)
        set(v) = sp.edit().putLong("last_exit_seen", v).apply()

    /** Phone audio to the PC: skip Relay's own confirmation (never Android's capture dialog, never for the microphone). Off by default. */
    /** Mute the media stream while this phone's audio goes to a PC. */
    var audioSilencePhone: Boolean
        get() = sp.getBoolean("audio_silence_phone", false)
        set(v) = sp.edit().putBoolean("audio_silence_phone", v).apply()

    /** Whether "silence this phone" also covers earphones, wired or wireless. */
    /** Volume keys set the PC's level in every app during a silenced share, through Relay control (opt-in). */
    var audioKeysViaControl: Boolean
        get() = sp.getBoolean("audio_keys_via_control", false)
        set(v) = sp.edit().putBoolean("audio_keys_via_control", v).apply()

    var audioSilenceEarphones: Boolean
        get() = sp.getBoolean("audio_silence_earphones", true)
        set(v) = sp.edit().putBoolean("audio_silence_earphones", v).apply()

    /** Muting was tried here and silenced the capture too. */
    var audioSilenceUnsupported: Boolean
        get() = sp.getBoolean("audio_silence_unsupported", false)
        set(v) = sp.edit().putBoolean("audio_silence_unsupported", v).apply()

    /** The PC's level the next silenced share starts at. */
    var audioPcLevel: Int
        get() = sp.getInt("audio_pc_level", dev.phonebridge.app.audio.PC_LEVEL_STEPS)
        set(v) = sp.edit().putInt("audio_pc_level", v).apply()

    /** A held volume could not be restored (Android 17 refuses outside a service): do it at the next start or open. */
    var pendingVolumeRestore: Boolean
        get() = sp.getBoolean("pending_volume_restore", false)
        set(v) = sp.edit().putBoolean("pending_volume_restore", v).commit().let {}

    private fun heldKey(earphones: Boolean) = if (earphones) "audio_held_index_earphones" else "audio_held_index"

    /** The volume to give back to that output when the share ends, -1 when none is held (survives a crash). */
    fun audioHeldIndex(earphones: Boolean): Int = sp.getInt(heldKey(earphones), -1)

    fun holdAudioIndex(earphones: Boolean, index: Int) {
        sp.edit().putInt(heldKey(earphones), index).commit()
    }

    /** The step Relay left that output's stream playing at, -1 while muted or not sharing (survives a kill). */
    fun audioLastSet(earphones: Boolean): Int = sp.getInt(heldKey(earphones) + "_last_set", -1)

    // apply(), not commit(): called on the main thread at every volume report, and only tells a stale hold from a volume set since.
    fun setAudioLastSet(earphones: Boolean, index: Int) {
        sp.edit().putInt(heldKey(earphones) + "_last_set", index).apply()
    }

    /** The one-time pairing is done: Relay may start the helper by itself. */
    var audioHelperPaired: Boolean
        get() = sp.getBoolean("audio_helper_paired", false)
        set(v) = sp.edit().putBoolean("audio_helper_paired", v).commit().let {}

    var audioHelperLastAttempt: Long
        get() = sp.getLong("audio_helper_last_attempt", 0)
        set(v) = sp.edit().putLong("audio_helper_last_attempt", v).apply()

    /** Set by earlier versions only: the phone's own volume, for a crash they left behind to be put right. -1 when there is none. */
    var audioSilencedFrom: Int
        get() = sp.getInt("audio_silenced_from", -1)
        set(v) = sp.edit().putInt("audio_silenced_from", v).commit().let {}

    /** Set by earlier versions only: where the volume bar, which set the PC's level then, was left. -1 once taken over. */
    var audioShareIndex: Int
        get() = sp.getInt("audio_share_index", -1)
        set(v) = sp.edit().putInt("audio_share_index", v).apply()

    /** What the last setup or start did, kept because the phone's log only lasts minutes. Never holds the secret. */
    var audioHelperLastResult: String
        get() = sp.getString("audio_helper_last_result", "").orEmpty()
        set(v) = sp.edit().putString("audio_helper_last_result", v).apply()

    var audioHelperLastConnect: Long
        get() = sp.getLong("audio_helper_last_connect", 0)
        set(v) = sp.edit().putLong("audio_helper_last_connect", v).apply()

    /** The audio helper's shared secret, as hex (debug builds only; see HelperSecret.kt). */
    var audioHelperSecretHex: String?
        get() = sp.getString("audio_helper_secret", null)
        set(v) = sp.edit().putString("audio_helper_secret", v).commit().let {}

    /** Every stored key, for the one-time helper cleanup. */
    val allKeys: Set<String> get() = sp.all.keys

    /** Removes [keys] from the settings file. */
    fun removeKeys(keys: Collection<String>) {
        sp.edit().apply { keys.forEach { remove(it) } }.commit()
    }

    /** The helper's leftovers were removed from a build without the helper. */
    var helperCleaned: Boolean
        get() = sp.getBoolean("helper_cleaned", false)
        set(v) = sp.edit().putBoolean("helper_cleaned", v).apply()

    /** Sound was captured while muted on this phone, so muting never needs checking again. */
    var audioMuteKeepsCapture: Boolean
        get() = sp.getBoolean("audio_mute_keeps_capture", false)
        set(v) = sp.edit().putBoolean("audio_mute_keeps_capture", v).apply()

    /** Set by earlier versions only: muted on top of the effect and not unmuted yet, for a crash they left behind. */
    var audioBypassMuted: Boolean
        get() = sp.getBoolean("audio_bypass_muted", false)
        set(v) = sp.edit().putBoolean("audio_bypass_muted", v).commit().let {}

    /** Relay muted the stream and has not given it back yet (survives a crash). */
    var audioMutedByRelay: Boolean
        get() = sp.getBoolean("audio_muted_by_relay", false)
        set(v) = sp.edit().putBoolean("audio_muted_by_relay", v).commit().let {}

    /** "Share this phone's audio without asking": On only while every paired PC is Always for audio. */
    var audioSkipConfirmPhoneToPc: Boolean
        get() = allPcsOn(sp.all, ConsentKind.Audio, pairedForSwitches())
        // The switch speaks for every paired PC, from the stored list while Relay is off: each one's own answer follows it.
        set(v) = setAllPcs(ConsentKind.Audio, v)


    var autoAccept: Boolean
        get() = anyPc("auto_accept", sp.getBoolean("auto_accept", true))
        set(v) {
            sp.edit().putBoolean("auto_accept", v).apply()
            setForAllPcs("auto_accept", v)
        }

    /** When a PC removes this phone, remove that PC here too. */
    var followRemoval: Boolean
        get() = sp.getBoolean("follow_removal", true)
        set(v) = sp.edit().putBoolean("follow_removal", v).apply()

    /** 0 = follow system, 1 = light, 2 = dark. */
    var theme: Int
        get() = sp.getInt("theme", 0)
        set(v) = sp.edit().putInt("theme", v).apply()

    /** The glass look: 0 = Native glass (the default on first run), 1 = Relay glass. */
    var themeLook: Int
        get() = sp.getInt("theme_look", 0)
        set(v) = sp.edit().putInt("theme_look", v).apply()

    /** How far the touchpad's pointer goes for the same swipe: 0 slower, 1 normal, 2 faster. */
    var pointerSpeed: Int
        get() = sp.getInt("pointer_speed", 1)
        set(v) = sp.edit().putInt("pointer_speed", v).apply()

    /** Ask for unlock before sensitive actions (M7.1). Default: on in release and qa, off in debug. */
    var unlockGate: Boolean
        get() = sp.getBoolean("unlock_gate", dev.phonebridge.app.security.gateDefault(debugBuild))
        set(v) = sp.edit().putBoolean("unlock_gate", v).apply()

    /** Accept on a file's notification asks for the unlock first (off by default; works only while [unlockGate] is on). */
    var askUnlockForFiles: Boolean
        get() = askUnlockForFilesOn(sp.all)
        set(v) = sp.edit().putBoolean(ASK_UNLOCK_FILES_KEY, v).apply()

    /** Relay's information notes remove themselves (off by default: they stay until swiped). See [infoTimeoutMs]. */
    var noteTimeoutOn: Boolean
        get() = sp.getBoolean("note_timeout_on", false)
        set(v) = sp.edit().putBoolean("note_timeout_on", v).apply()

    var noteTimeoutAmount: Int
        get() = sp.getInt("note_timeout_amount", 5)
        set(v) = sp.edit().putInt("note_timeout_amount", v).apply()

    var noteTimeoutUnit: NoteUnit
        get() = NoteUnit.entries.getOrElse(sp.getInt("note_timeout_unit", NoteUnit.Minutes.ordinal)) { NoteUnit.Minutes }
        set(v) = sp.edit().putInt("note_timeout_unit", v.ordinal).apply()

    /** Solid panels instead of see-through ones. */
    var reduceTransparency: Boolean
        get() = sp.getBoolean("reduce_transparency", false)
        set(v) = sp.edit().putBoolean("reduce_transparency", v).apply()

    /** The manual lite switch: it can force lite on; automatic reasons still apply. */
    var liteForced: Boolean
        get() = sp.getBoolean("lite_forced", false)
        set(v) = sp.edit().putBoolean("lite_forced", v).apply()

    /** Apps the user does not want mirrored to the PC (package names). */
    var notifyBlocked: Set<String>
        get() = sp.getStringSet("notify_blocked", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("notify_blocked", v).apply()

    /** Apps the user allows although they are blocked by default (banking, authenticators, secret notifications). */
    var notifyAllowed: Set<String>
        get() = sp.getStringSet("notify_allowed", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("notify_allowed", v).apply()

    /** Mirrored vs blocked notifications so far (Settings shows them). */
    var mirrorCounts: MirrorCounts
        get() = MirrorCounts(sp.getInt("mirror_sent", 0), sp.getInt("mirror_blocked", 0))
        set(v) = sp.edit().putInt("mirror_sent", v.sent).putInt("mirror_blocked", v.blocked).apply()

    /** Recently seen notifying apps, newest first, for the block list. */
    var notifySeen: List<String>
        get() = sp.getString("notify_seen", "").orEmpty().split(NL).filter { it.isNotEmpty() }
        set(v) = sp.edit().putString("notify_seen", v.joinToString(NL)).apply()

    /** Android has connected Notification access or control at least once: its restricted-settings lock is off. */
    var specialAccessConnected: Boolean
        get() = sp.getBoolean("special_access_connected", false)
        set(v) = sp.edit().putBoolean("special_access_connected", v).apply()

    /** Phone notifications are shown on paired PCs (once access is granted). */
    var notifyToPc: Boolean
        get() = anyPc("notifications", sp.getBoolean("notify_to_pc", true))
        set(v) {
            sp.edit().putBoolean("notify_to_pc", v).apply()
            setForAllPcs("notifications", v)
        }

    /** Ringer mode before a PC silenced a call, or -1: restored after the call. */
    var savedRinger: Int
        get() = sp.getInt("saved_ringer", -1)
        set(v) = sp.edit().putInt("saved_ringer", v).apply()

    /** PCs (by peer id) whose screen requests start without asking (Android's prompt still shows); like [allowedControlPcs]. */
    var allowedScreenPcs: Set<String>
        get() = sp.getStringSet("allow_screen_pcs", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("allow_screen_pcs", v).apply()

    /** "Show my screen on my PC without asking": On only while every paired PC is Always for the screen. */
    var allowScreen: Boolean
        get() = allPcsOn(sp.all, ConsentKind.Screen, pairedForSwitches())
        set(v) = setAllPcs(ConsentKind.Screen, v)

    /**
     * PCs (by peer id) that may use the camera without asking; Android's
     * camera permission still applies. The old global switch ("allow_camera")
     * is dropped, not turned into "every PC": nobody is allowed by it.
     */
    var allowedCameraPcs: Set<String>
        get() = sp.getStringSet("allow_camera_pcs", emptySet()).orEmpty().toSet()
        set(v) = sp.edit().putStringSet("allow_camera_pcs", v).apply()

    /** Keep screen capture ready between shares (Android shows its cast icon). */
    var instantScreen: Boolean
        get() = sp.getBoolean("instant_screen", false)
        set(v) = sp.edit().putBoolean("instant_screen", v).apply()


    /**
     * Run at every service start: "Show my screen on my PC without asking" must do what it says, so Instant screen
     * is turned on (once), or Android's capture prompt keeps asking. There is no audio heal any more (fix round 1,
     * C1): it gave Always to PCs that never answered; each PC's own list is the truth, and an install from before
     * the per-PC lists got them once from [migrateToPerPc].
     */
    fun healHandsFree(pairedIds: List<String>) {
        val screenPcs = allowedScreenPcs.count { it in pairedIds }
        if (dev.phonebridge.app.devices.shouldEnableInstantScreen(screenPcs, instantScreen, sp.getBoolean("instant_screen_healed", false))) {
            instantScreen = true
            sp.edit().putBoolean("instant_screen_healed", true).apply()
        }
    }

    /** "Show message text": kept texts are on screen without the eye. Off by default. */
    var showText: Boolean
        get() = sp.getBoolean("show_text", false)
        set(v) = sp.edit().putBoolean("show_text", v).apply()

    /** "Keep message text for", as chosen; without a screen lock nothing is written whatever this says. */
    var keepText: KeepText
        get() = KeepText.entries.getOrElse(sp.getInt("keep_text", KeepText.Week.ordinal)) { KeepText.Week }
        set(v) = sp.edit().putInt("keep_text", v.ordinal).apply()

    /** "Keep history": record the Timeline (metadata only). Off deletes it. On by default. */
    var keepHistory: Boolean
        get() = sp.getBoolean("keep_history", true)
        set(v) = sp.edit().putBoolean("keep_history", v).apply()

    /** When the paired PC was last in contact (wall-clock ms), 0 if never: Home's "Last seen". */
    var lastSeenMs: Long
        get() = sp.getLong("last_seen_ms", 0L)
        set(v) = sp.edit().putLong("last_seen_ms", v).apply()

    /** The paired PCs as the node last listed them, for the time there is no node. */
    var knownPcs: List<uniffi.pb_ffi.PbPeer>
        get() = runCatching {
            val a = org.json.JSONArray(sp.getString("known_pcs", null) ?: return emptyList())
            (0 until a.length()).map { a.getJSONArray(it) }.map { uniffi.pb_ffi.PbPeer(it.getString(0), it.getString(1), it.getString(2)) }
        }.getOrDefault(emptyList())
        set(v) = sp.edit().putString("known_pcs", org.json.JSONArray(v.map { org.json.JSONArray(listOf(it.id, it.name, it.fingerprint)) }).toString()).apply()

    /** The Relay tile is in Quick Settings, as far as Android has said. */
    var tileAdded: Boolean
        get() = sp.getBoolean("tile_added", false)
        set(v) = sp.edit().putBoolean("tile_added", v).apply()

    /** Name of the last paired PC, so Home can show it (dimmed) while Relay is off. Cleared once the node says nothing is paired. */
    var lastPcName: String?
        get() = sp.getString("last_pc_name", null)
        set(v) = sp.edit().putString("last_pc_name", v).apply()

    /** What this PC may do without asking: Never if refused, Always if on the allow list, otherwise Ask. */
    fun pcAllow(id: String, kind: ConsentKind): Allow = when {
        id.isEmpty() -> Allow.Ask
        sp.getBoolean("$id/never_${kind.key}", false) -> Allow.Never
        id in sp.getStringSet(allowListKey(kind), emptySet()).orEmpty() -> Allow.Always
        else -> Allow.Ask
    }

    /**
     * One PC's answer for one kind: from its permissions in Settings, or "Always allow" in a question. Anything but
     * Always is recorded as the person's own choice, so no heal or all-PCs rule turns it back into Always.
     */
    fun setPcAllow(id: String, kind: ConsentKind, allow: Allow) {
        if (id.isEmpty()) return
        val before = sp.all
        writeAll(before, withPcAnswer(before, id, kind, allow))
        // "Let my PC control this phone" reads every PC's control answer: it shows the new truth at once (G8).
        if (kind == ConsentKind.Control) Bridge.allowControl.value = allowControl
        // The audio and screen switch rows redraw from this too (fix round 1, minor 9).
        Bridge.answersChanged.intValue++
    }

    /** The all-PCs switches in Settings speak for every paired PC; each PC's own switch follows them. */
    private fun setForAllPcs(key: String, on: Boolean) {
        // While Relay is off the stored list stands in for the node's, or the next start would put the old value back.
        val before = sp.all
        writeAll(before, dev.phonebridge.app.devices.withPcSwitch(before, key, livePcs(), pairedPcs, on))
        Bridge.applyPeerSwitches(appCtx)
    }

    /** A per-PC switch: "clipboard_sync", "notifications" or "auto_accept". Off for a PC that never had it set. */
    fun pcFlag(id: String, key: String): Boolean = id.isNotEmpty() && sp.getBoolean("$id/$key", false)

    fun setPcFlag(id: String, key: String, on: Boolean) {
        if (id.isNotEmpty()) sp.edit().putBoolean("$id/$key", on).apply()
    }

    /** The paired PCs that have this switch on. */
    fun pcsWithFlag(key: String, pairedIds: List<String>): List<String> = pairedIds.filter { pcFlag(it, key) }

    /** Every "always allow" answer goes (Disconnect everything); Never answers and plain switches stay. */
    fun removeAlwaysAllow() {
        removeKeys(sp.all.keys.filter { isAlwaysAllowKey(it) })
        // The all-PCs automatic accept reads off too (the key must not vanish: its default is on).
        sp.edit().putBoolean("auto_accept", false).commit()
    }

    /** Copies today's global switches to every paired PC, once; a PC paired later starts from fresh defaults. */
    fun migrateToPerPc(pairedIds: List<String>) {
        val before = sp.all
        val after = migratePrefsToPerPc(before, pairedIds)
        if (after == before) return
        val e = sp.edit()
        for ((k, v) in after) if (before[k] != v) when (v) {
            is Boolean -> e.putBoolean(k, v)
            is String -> e.putString(k, v)
            is Set<*> -> e.putStringSet(k, v.filterIsInstance<String>().toSet())
        }
        e.commit()
    }

    /** Shares to a paired PC skip the "Send to PC?" question (off by default; turning it on asks for the unlock). */
    var sendWithoutConfirm: Boolean
        get() = sendWithoutConfirmOn(sp.all)
        set(v) = sp.edit().putBoolean(SEND_WITHOUT_CONFIRM_KEY, v).apply()

    /** The PC last picked in the share sheet (offered first next time while it is still paired). */
    var lastSharePc: String?
        get() = sp.getString("last_share_pc", null)?.takeIf { it.isNotEmpty() }
        set(v) = sp.edit().putString("last_share_pc", v ?: "").apply()

    /** The PC that sends go to when none is chosen (its peer id), or null when none is paired. */
    var defaultPc: String?
        get() = sp.getString("default_pc", null)?.takeIf { it.isNotEmpty() }
        set(v) {
            val e = sp.edit().putString("default_pc", v ?: "")
            // A new default is the newer choice: an older pick in the share sheet must not outlive it.
            if (v != defaultPc) e.putString("last_share_pc", "")
            e.apply()
        }

    /** This phone's own label for one PC (never sent to it), or null to show the PC's own name. */
    fun pcNickname(id: String): String? = cleanNickname(sp.getString("$id/nickname", null))

    fun setPcNickname(id: String, raw: String?) {
        val n = cleanNickname(raw)
        sp.edit().apply { if (n == null) remove("$id/nickname") else putString("$id/nickname", n) }.apply()
    }

    /** When this PC was last in contact (wall-clock ms), 0 if never. */
    /** Typed to a PC and not sent yet. Under the PC's id, so removing the PC removes it. */
    fun setDraft(id: String, text: String) =
        sp.edit().apply { if (text.isEmpty()) remove("$id/draft") else putString("$id/draft", text) }.apply()

    fun drafts(): Map<String, String> =
        sp.all.entries.filter { it.key.endsWith("/draft") }.associate { it.key.substringBefore('/') to it.value as String }

    fun pcLastSeenMs(id: String): Long = sp.getLong("$id/last_seen_ms", 0L)

    fun setPcLastSeenMs(id: String, ms: Long) = sp.edit().putLong("$id/last_seen_ms", ms).apply()

    /** The PC was unpaired: its settings go with it, and the default moves on if it was the default. */
    fun forgetPc(id: String, remaining: List<uniffi.pb_ffi.PbPeer>) {
        val e = sp.edit()
        sp.all.keys.filter { it.startsWith("$id/") }.forEach { e.remove(it) }
        e.putString("default_pc", defaultAfterRemoval(remaining, id, defaultPc) ?: "")
        e.apply()
        knownPcs = remaining
    }

    /** The file being copied into the chosen folder right now; written at once, for a kill can follow. */
    var halfSaved: String?
        get() = sp.getString("half_saved", null)
        @android.annotation.SuppressLint("ApplySharedPref")
        set(v) { sp.edit().putString("half_saved", v).commit() }

    /** Folder the user picked for received files (SAF tree), or null for Downloads/Phone Bridge. */
    var saveTree: Uri?
        // A folder Relay lost its access to (Android drops it with the folder) saves nothing: files go to Downloads.
        get() = sp.getString("save_tree", null)?.let(Uri::parse)
            ?.takeIf { t -> appCtx.contentResolver.persistedUriPermissions.any { it.uri == t && it.isWritePermission } }
        set(v) = sp.edit().putString("save_tree", v?.toString()).apply()
}

/** "primary:Documents/Phone" -> "Documents/Phone" for display. */
fun treeLabel(tree: Uri?): String {
    tree ?: return "Downloads/$APP_NAME"
    val id = android.provider.DocumentsContract.getTreeDocumentId(tree)
    return id.substringAfter(':').ifEmpty { "Internal storage" }
}
