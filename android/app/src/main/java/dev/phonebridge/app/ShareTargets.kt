package dev.phonebridge.app

import android.content.Context
import android.content.Intent
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat

/** The sharing-shortcut category that res/xml/shortcuts.xml's share-target matches. */
const val SHARE_PC_CATEGORY = "dev.phonebridge.app.category.SHARE_PC"

private const val SHORTCUT_PREFIX = "share_pc_"
private const val MAX_LABEL = 40

/** A paired PC as the share sheet needs it: its id and the name shown for it. */
data class PcRef(val id: String, val name: String)

/** One entry in Android's share sheet: [id] is the shortcut id (stable per PC), [pcId] the PC it sends to. */
data class ShareTarget(val id: String, val pcId: String, val label: String)

private fun cleanLabel(raw: String): String =
    raw.map { if (it.isISOControl()) ' ' else it }.joinToString("").trim().replace(Regex("""\s+"""), " ")
        .take(MAX_LABEL).trim().ifEmpty { "PC" }

/** One target per paired PC, the default first, at most [maxCount] (the platform's limit, passed in to keep this pure). */
fun shareTargets(pcs: List<PcRef>, defaultId: String?, maxCount: Int): List<ShareTarget> =
    pcs.sortedByDescending { it.id == defaultId } // stable: the others keep their order
        .take(maxCount.coerceAtLeast(0))
        .map { ShareTarget(SHORTCUT_PREFIX + it.id, it.id, cleanLabel(it.name)) }

/** The PC a share's shortcut id names, only while it is one of [pairedIds]: the id comes from outside and is never trusted. */
fun sharedPcFromShortcutId(shortcutId: String?, pairedIds: Collection<String>): String? =
    shortcutId?.takeIf { it.startsWith(SHORTCUT_PREFIX) }?.removePrefix(SHORTCUT_PREFIX)?.takeIf { it in pairedIds }

/** The question "Send to PC?" is skipped only when the switch is on, the phone is unlocked and the target is a paired PC. */
fun shareNeedsConfirm(switchOn: Boolean, deviceLocked: Boolean, targetPaired: Boolean): Boolean =
    !(switchOn && !deviceLocked && targetPaired)

/** The PC the share sheet names first: the one a share link chose, else the last one picked, else the default (each only while paired). */
fun shareInitialPc(extraPc: String?, lastPicked: String?, defaultId: String?, pairedIds: Collection<String>): String? =
    listOf(extraPc, lastPicked, defaultId).firstOrNull { it != null && it in pairedIds }

const val SEND_WITHOUT_CONFIRM_KEY = "send_without_confirm"

/** The stored switch: off unless an explicit true is there, so older preferences without the key read as off. */
fun sendWithoutConfirmOn(all: Map<String, Any?>): Boolean = all[SEND_WITHOUT_CONFIRM_KEY] as? Boolean ?: false

/**
 * After PC [id] left the paired list, by the person here ([from]: which screen) or because it was removed on that PC:
 * what it was allowed, its settings and its sharing shortcut go with it.
 */
fun afterPcRemoved(ctx: Context, id: String, from: String) {
    val left = Bridge.node?.peers() ?: return // nothing is dropped on an unknown list
    // A removal is always explained in the log: which PC, from where, how many remain.
    AppLog.event("events", "pc_removed", "id" to id.take(8), "from" to from, "left" to left.size)
    // A removal that couldn't be saved keeps the PC, and then everything it was allowed.
    if (left.any { it.id == id }) return
    Prefs(ctx).dropAllowancesExcept(left.map { it.id })
    Prefs(ctx).forgetPc(id, left)
    Bridge.linked.value = Bridge.defaultLabel(ctx)
    publishShareTargets(ctx)
    PbService.refresh(ctx)
}

/** What the phone says when the person removed it on PC [name]: title and text. */
fun removedThereText(name: String, removed: Boolean): Pair<String, String> =
    "$name removed this phone" to
        if (removed) "It was removed here too. Pair again to use it." else "It is still in your list here. To use it again, pair it again."

/** Publishes every paired PC as a sharing shortcut, replacing the old set (a removed or renamed PC changes with it). */
fun publishShareTargets(ctx: Context) {
    val peers = Bridge.node?.peers() ?: return // no node yet: leave what is published
    val prefs = Prefs(ctx)
    val names = dev.phonebridge.app.devices.labels(peers, peers.associate { it.id to prefs.pcNickname(it.id) })
    val targets = shareTargets(
        peers.map { PcRef(it.id, names[it.id] ?: it.name) },
        Bridge.defaultPeer(ctx)?.id,
        ShortcutManagerCompat.getMaxShortcutCountPerActivity(ctx),
    )
    val shortcuts = targets.map { t ->
        ShortcutInfoCompat.Builder(ctx, t.id)
            .setShortLabel(t.label)
            .setLongLived(true)
            .setCategories(setOf(SHARE_PC_CATEGORY))
            .setIntent(Intent(Intent.ACTION_SEND).setClassName(ctx, ShareActivity::class.java.name).setType("text/plain"))
            .build()
    }
    runCatching { ShortcutManagerCompat.setDynamicShortcuts(ctx, shortcuts) }
        .onFailure { android.util.Log.e("PhoneBridge", "SHARE targets not published: ${it.javaClass.simpleName}") }
}
