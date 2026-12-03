package dev.phonebridge.app.devices

import uniffi.pb_ffi.PbPeer

/** An answer to a request from one PC: ask each time, always allow, or never ask (refuse without a prompt). */
enum class Allow { Ask, Always, Never }

/**
 * Everything the phone remembers about one paired PC. Keys are `<peerId>/<key>` in one preferences file, so a PC
 * removed from the phone takes its settings with it and a new PC starts from [freshDefaults].
 */
data class PcSettings(
    val nickname: String?,
    val control: Allow,
    val screen: Allow,
    val camera: Allow,
    val audio: Allow,
    val clipboardSync: Boolean,
    val notifications: Boolean,
    val autoAccept: Boolean,
    val lastSeenMs: Long,
)

/** A new PC: ask for everything, share nothing automatically. */
fun freshDefaults(): PcSettings = PcSettings(
    nickname = null,
    control = Allow.Ask,
    screen = Allow.Ask,
    camera = Allow.Ask,
    audio = Allow.Ask,
    clipboardSync = false,
    notifications = false,
    autoAccept = false,
    lastSeenMs = 0L,
)

private fun allow(v: Any?): Allow = when (v) {
    "always" -> Allow.Always
    "never" -> Allow.Never
    else -> Allow.Ask
}

/** The stored value of an [Allow], as written to preferences. */
fun Allow.stored(): String = name.lowercase()

/** One PC's settings from the flat preferences map; a missing or unknown value reads as the fresh default. */
fun pcSettings(all: Map<String, Any?>, id: String): PcSettings {
    val d = freshDefaults()
    fun key(k: String) = "$id/$k"
    return PcSettings(
        nickname = (all[key("nickname")] as? String)?.takeIf { it.isNotBlank() },
        control = allow(all[key("control")]),
        screen = allow(all[key("screen")]),
        camera = allow(all[key("camera")]),
        audio = allow(all[key("audio")]),
        clipboardSync = all[key("clipboard_sync")] as? Boolean ?: d.clipboardSync,
        notifications = all[key("notifications")] as? Boolean ?: d.notifications,
        autoAccept = all[key("auto_accept")] as? Boolean ?: d.autoAccept,
        lastSeenMs = all[key("last_seen_ms")] as? Long ?: d.lastSeenMs,
    )
}

/** Preference keys of the form `<peer id>/...` whose peer is no longer paired: they go when the PC is removed. */
fun keysOfUnpaired(allKeys: Collection<String>, pairedIds: Collection<String>): List<String> {
    val id = Regex("^[0-9a-fA-F]{64}/")
    return allKeys.filter { k -> id.containsMatchIn(k) && k.substringBefore('/') !in pairedIds }
}

/** The default PC after the paired set changed without a removal event: kept while paired, else the first. */
fun defaultIfStillPaired(current: String?, pairedIds: List<String>): String? =
    if (current != null && current in pairedIds) current else pairedIds.firstOrNull()

/** The longest nickname kept. */
const val MAX_NICKNAME = 64

/** A nickname is a local label: control characters are dropped, it is trimmed and cut to [MAX_NICKNAME]. */
fun cleanNickname(raw: String?): String? =
    raw?.filter { !it.isISOControl() }?.trim()?.take(MAX_NICKNAME)?.takeIf { it.isNotEmpty() }

/** What to show for a PC: its nickname if it has one, otherwise the name it announced. */
fun displayName(nickname: String?, name: String): String = cleanNickname(nickname) ?: name

/**
 * A label for each PC, by id. Two PCs with the same display name get the first four characters of their
 * fingerprint added, so they can be told apart; a nickname that breaks the tie needs no suffix.
 */
fun labels(peers: List<PbPeer>, nick: Map<String, String?>): Map<String, String> {
    val base = peers.associate { it.id to displayName(nick[it.id], it.name) }
    val repeated = base.values.groupingBy { it }.eachCount().filterValues { it > 1 }.keys
    return peers.associate { p ->
        val b = base.getValue(p.id)
        p.id to if (b in repeated) "$b (${p.fingerprint.take(4)})" else b
    }
}

/**
 * The default PC after a removal: the current one stays unless it is the one removed; then the first remaining PC
 * by name ignoring case, or none when no PC is left.
 */
fun defaultAfterRemoval(remaining: List<PbPeer>, removed: String, current: String?): String? {
    if (current != null && current != removed && remaining.any { it.id == current }) return current
    return remaining.minByOrNull { it.name.lowercase() }?.id
}

/**
 * What an all-PCs switch in Settings shows: on only when every paired PC has it on, so a PC paired later (it starts
 * off) is never hidden behind a switch that reads on. With no PC list yet the stored value stands.
 */
fun allPcsSwitch(flags: List<Boolean>, stored: Boolean): Boolean = if (flags.isEmpty()) stored else flags.all { it }

/**
 * What a gate reads: the feature works for the PCs that have it on, so it is live when ANY paired PC has the switch on.
 * (The Settings display uses [allPcsSwitch]; a gate that used it would stop every PC because one was off.)
 */
fun anyPcSwitch(flags: List<Boolean>, stored: Boolean): Boolean = if (flags.isEmpty()) stored else flags.any { it }

/**
 * The PCs a per-PC switch ("clipboard_sync", "notifications", "auto_accept") speaks for: the node's list while Relay
 * runs, the one stored when it last ran while it is off (BOTH-1 #1: with no list a change only reached the global key,
 * and the next start put each PC's old flag back).
 */
fun pcSwitchIds(live: List<String>?, stored: Collection<String>): List<String> = pairedNowOrStored(live, stored)

/** Each of those PCs' own value for [key] (off for a PC that never had it set). */
fun pcSwitchFlags(all: Map<String, Any?>, key: String, live: List<String>?, stored: Collection<String>): List<Boolean> =
    pcSwitchIds(live, stored).map { all["$it/$key"] == true }

/** An all-PCs switch set to [on]: every PC it speaks for follows (the global key is the caller's). */
fun withPcSwitch(all: Map<String, Any?>, key: String, live: List<String>?, stored: Collection<String>, on: Boolean): Map<String, Any?> =
    all + pcSwitchIds(live, stored).associate { "$it/$key" to on }

/** The preference key of each kind's "Always allow" list (PC ids). */
fun allowListKey(kind: ConsentKind): String = "allow_${kind.key}_pcs"

/** Marks an explicit "Ask each time" (or Never) chosen for one PC, so nothing turns it back into Always by itself. */
fun askedKey(id: String, kind: ConsentKind): String = "$id/asked_${kind.key}"

/**
 * The flag behind each all-PCs switch for the time no PC is paired: turned on then, the first PC paired follows it.
 * Camera has no all-PCs switch. The control and screen keys are the ones older versions wrote as a pending answer.
 */
fun pendingKey(kind: ConsentKind): String? = when (kind) {
    ConsentKind.Control -> "allow_control"
    ConsentKind.Screen -> "allow_screen"
    ConsentKind.Audio -> "audio_skip_confirm_phone_to_pc"
    ConsentKind.Camera -> null
}

/** The kinds that have an all-PCs "without asking" switch in Settings. */
val ALL_PCS_KINDS = listOf(ConsentKind.Control, ConsentKind.Screen, ConsentKind.Audio)

private fun idsIn(v: Any?): Set<String> = (v as? Set<*>)?.filterIsInstance<String>()?.toSet().orEmpty()

/** The PCs a switch speaks for: the node's list while Relay runs ([live]), else the list stored when it last ran. */
fun pairedNowOrStored(live: List<String>?, stored: Collection<String>): List<String> = live ?: stored.toList()

/**
 * What an all-PCs switch reads (G2-G4): On only when every paired PC is Always for [kind]. With no PC paired it reads
 * its [pendingKey], so a switch turned on before the first pairing stays on and that PC follows it.
 */
fun allPcsOn(all: Map<String, Any?>, kind: ConsentKind, paired: List<String>): Boolean {
    // An empty list would make "every PC" true by itself: with no PC paired only the switch turned on then counts.
    if (paired.isEmpty()) return pendingKey(kind)?.let { all[it] == true } == true
    val allowed = idsIn(all[allowListKey(kind)])
    return paired.all { it in allowed }
}

/**
 * The preferences after an all-PCs switch was turned [on]: every paired PC becomes Always (an earlier Never or
 * explicit Ask for this kind goes with it), or every paired PC leaves the Always list. With no PC paired only the
 * pending flag records the choice.
 */
fun withAllPcs(all: Map<String, Any?>, kind: ConsentKind, paired: List<String>, on: Boolean): Map<String, Any?> {
    val out = all.toMutableMap()
    val allowed = idsIn(all[allowListKey(kind)])
    out[allowListKey(kind)] = when {
        on -> allowed + paired
        // Off only removes access: with no known PC list (a just-updated phone while Relay is off) it clears them all.
        paired.isEmpty() -> emptySet()
        else -> allowed - paired.toSet()
    }
    // On speaks for every paired PC: what one of them said for this kind before (Never, an explicit Ask) gives way.
    if (on) for (id in paired) {
        out.remove("$id/never_${kind.key}")
        out.remove(askedKey(id, kind))
    }
    pendingKey(kind)?.let { k ->
        // Only a switch turned on while no PC is paired is pending (P12), audio included (C1): applied to the paired
        // PCs above, or turned off, nothing is left that a later PC or start could take Always from.
        if (on && paired.isEmpty()) out[k] = true else out.remove(k)
    }
    return out
}

/** What an all-PCs switch can say: every paired PC is Always, some are, or none is. */
enum class AllPcsState { All, Some, None }

/** The line under an all-PCs switch when only some PCs are Always: "Off" with "asks you first" would be false for them. */
const val SOME_PCS_ALLOWED = "Some PCs are allowed without asking. See each PC's permissions"

/** [allPcsOn], plus the middle case for the switch's line (minor 2 of fix round 1). */
fun allPcsState(all: Map<String, Any?>, kind: ConsentKind, paired: List<String>): AllPcsState = when {
    allPcsOn(all, kind, paired) -> AllPcsState.All
    paired.any { it in idsIn(all[allowListKey(kind)]) } -> AllPcsState.Some
    else -> AllPcsState.None
}

/**
 * The preferences after PCs were removed ([remaining] is who is still paired): each kind's Always list and the
 * Never and explicit-ask keys keep only the remaining PCs, and no pending flag survives (C1).
 */
fun afterRemoval(all: Map<String, Any?>, remaining: Collection<String>): Map<String, Any?> {
    // A pending flag spoke for the PCs paired when it was set; after a removal it speaks for none of the rest.
    return prunedAnswers(all, remaining) - ALL_PCS_KINDS.mapNotNull { pendingKey(it) }.toSet()
}

/**
 * The preferences after the person chose [allow] for one PC ([id]) and [kind], in its own permissions or with
 * "Always allow" in a question. Anything but Always is an explicit choice: it is recorded ([askedKey]) and the
 * all-PCs switch no longer reads On for a PC paired later.
 */
fun withPcAnswer(all: Map<String, Any?>, id: String, kind: ConsentKind, allow: Allow): Map<String, Any?> {
    if (id.isEmpty()) return all
    val out = all.toMutableMap()
    val allowed = idsIn(all[allowListKey(kind)])
    out[allowListKey(kind)] = if (allow == Allow.Always) allowed + id else allowed - id
    if (allow == Allow.Never) out["$id/never_${kind.key}"] = true else out.remove("$id/never_${kind.key}")
    if (allow == Allow.Always) {
        out.remove(askedKey(id, kind))
    } else {
        out[askedKey(id, kind)] = true
        // The all-PCs switch no longer speaks for every PC: a PC paired later must not take Always from it.
        pendingKey(kind)?.let { out.remove(it) }
    }
    return out
}

/**
 * The preferences after pairing (G2-G4, ruling P12): a new PC starts at "Ask each time" for everything. Another PC's
 * "Always" is that PC's own answer and is never inherited. The one exception: a switch turned on while no PC was
 * paired (its pending flag) is the person's choice for the first PC. Every pending flag (audio too, C1) is used up
 * here: the next start or pairing must not fold it into another PC.
 */
fun withNewPcs(all: Map<String, Any?>, pairedBefore: List<String>, pairedAfter: List<String>): Map<String, Any?> {
    val fresh = pairedAfter.filter { it.isNotEmpty() && it !in pairedBefore }
    if (fresh.isEmpty()) return all
    val out = all.toMutableMap()
    for (kind in ALL_PCS_KINDS) {
        if (pairedBefore.isEmpty() && allPcsOn(all, kind, pairedBefore)) out[allowListKey(kind)] = idsIn(all[allowListKey(kind)]) + fresh
        pendingKey(kind)?.let { out.remove(it) }
    }
    return out
}

/**
 * The stored answers kept at service start (G9): each kind's Always list keeps only paired PCs, and the Never and
 * explicit-ask keys of a PC that is no longer paired go, so pairing it again asks again. With no PC paired every
 * PC's answers go. A pending flag means something only while no PC is paired (P12): with PCs paired it goes (an
 * older version's audio switch, C1; control and screen were folded by migrateAllowances just before).
 */
fun prunedAnswers(all: Map<String, Any?>, paired: Collection<String>): Map<String, Any?> {
    val answer = Regex("^[0-9a-fA-F]{64}/(never|asked)_")
    val out = all.filterKeys { k -> !(answer.containsMatchIn(k) && k.substringBefore('/') !in paired) }.toMutableMap()
    if (paired.isNotEmpty()) ALL_PCS_KINDS.mapNotNull { pendingKey(it) }.forEach { out.remove(it) }
    for (kind in ConsentKind.entries) {
        val k = allowListKey(kind)
        if (all.containsKey(k)) out[k] = idsIn(all[k]).filter { it in paired }.toSet()
    }
    return out
}

/**
 * Screen "without asking" skips Relay's question, but Android's capture prompt still shows on every share unless
 * Instant screen keeps a capture ready. Turn Instant screen on once (the user can turn it off again later).
 */
fun shouldEnableInstantScreen(alwaysAllowedPcs: Int, instantOn: Boolean, alreadyHealed: Boolean): Boolean =
    alwaysAllowedPcs > 0 && !instantOn && !alreadyHealed

/** The status of one PC in a list. The last-seen time lives on the Home card only. */
fun pcStatus(link: dev.phonebridge.app.LinkState?, paired: Boolean, pc: String): String =
    // d9: the status notification's own words (LinkText.kt), so a Ready PC reads "Paired with" in both places.
    if (!paired) "No PC paired" else dev.phonebridge.app.linkTitle(link, pc)

/**
 * Gives every paired PC today's global switches, once (marked `pcs_migrated`). Always stays in the allow sets, so
 * a PC already in one keeps it; the audio, clipboard, notification and automatic-accept switches become each PC's
 * own. Old global keys are kept for one release (a downgrade still finds them). A PC paired later finds no
 * entries and starts from [freshDefaults]. Running it twice changes nothing.
 */
fun migrateToPerPc(all: Map<String, Any?>, pairedIds: List<String>): Map<String, Any?> {
    if (all["pcs_migrated"] == true) return all
    val out = all.toMutableMap()
    val audioOn = all["audio_skip_confirm_phone_to_pc"] == true
    val audio = (all["allow_audio_pcs"] as? Set<*>)?.filterIsInstance<String>()?.toSet().orEmpty()
    if (audioOn) out["allow_audio_pcs"] = audio + pairedIds
    for (id in pairedIds) {
        if (all["clipboard_sync"] == true) out["$id/clipboard_sync"] = true
        // These two are on unless the person turned them off: an install that never chose keeps what it had.
        if (all["notify_to_pc"] != false) out["$id/notifications"] = true
        if (all["auto_accept"] != false) out["$id/auto_accept"] = true
    }
    pairedIds.firstOrNull()?.let { first ->
        (all["last_seen_ms"] as? Long)?.let { out["$first/last_seen_ms"] = it }
        if (all["default_pc"] == null) out["default_pc"] = first
    }
    out["pcs_migrated"] = true
    return out
}

/** Where a send goes: to one PC, to a choice among several, or nowhere because none is paired. */
sealed interface SendTarget {
    data class One(val id: String) : SendTarget

    /** Several PCs: ids ordered default first, then by label ignoring case. */
    data class Ask(val ids: List<String>) : SendTarget

    object None : SendTarget
}

/**
 * Picks the target of a send. An explicit id that is still paired wins; one PC needs no question; several ask with
 * the default first; an explicit id that is no longer paired is ignored.
 */
fun sendTarget(peers: List<PbPeer>, explicit: String?, defaultId: String?): SendTarget {
    if (explicit != null && peers.any { it.id == explicit }) return SendTarget.One(explicit)
    return when (peers.size) {
        0 -> SendTarget.None
        1 -> SendTarget.One(peers[0].id)
        else -> SendTarget.Ask(
            peers.sortedWith(compareBy({ it.id != defaultId }, { it.name.lowercase() })).map { it.id },
        )
    }
}

/** The tile's second line: where a tap sends. */
fun tileSubtitle(defaultLabel: String?): String = if (defaultLabel.isNullOrBlank()) "To your PC" else "To $defaultLabel"

/** The widget's status line: the default PC's label, or the plain state when none is paired. */
fun widgetLabel(defaultLabel: String?, fallback: String): String = defaultLabel?.takeIf { it.isNotBlank() } ?: fallback

/** True when a tap cannot pick a PC by itself: several are paired and none is the saved default. */
fun needsPicker(peers: List<PbPeer>, defaultId: String?): Boolean =
    peers.size > 1 && peers.none { it.id == defaultId }
