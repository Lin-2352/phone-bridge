package dev.phonebridge.app.ui.settings

import dev.phonebridge.app.ui.components.RelayTextField
import dev.phonebridge.app.ui.components.RelayTextButton
import dev.phonebridge.app.ui.components.RelayButton
import android.content.Intent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.UnfoldMore
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.PbService
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.RelayDialog
import dev.phonebridge.app.ScanActivity
import dev.phonebridge.app.Spacing
import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.devices.ConsentKind
import dev.phonebridge.app.hasNotifyAccess
import dev.phonebridge.app.notifyInfo
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.SwitchKey
import dev.phonebridge.app.security.flipSwitch
import dev.phonebridge.app.security.gated
import dev.phonebridge.app.ui.LocalResumeCount
import dev.phonebridge.app.ui.components.Mark
import dev.phonebridge.app.ui.components.RelayCard
import dev.phonebridge.app.ui.components.RelayMenu
import dev.phonebridge.app.ui.components.RelayRow
import dev.phonebridge.app.ui.components.RowDivider
import dev.phonebridge.app.ui.components.SectionHeader
import dev.phonebridge.app.ui.components.sought
import kotlinx.coroutines.launch
import uniffi.pb_ffi.PbPeer

/** The paired PCs, each a way to its own page. */
@Composable
internal fun PcsPage(onPc: (String) -> Unit) {
    val ctx = LocalContext.current
    val pcs = Bridge.pcs.value
    val prefs = remember { Prefs(ctx) }
    RelayCard(Modifier.sought("Paired PCs")) {
        // The row below says how to pair; this one only states the fact.
        if (pcs.peers.isEmpty()) RelayRow("No PC paired")
        pcs.peers.forEachIndexed { i, p ->
            if (i > 0) RowDivider(inset = true)
            val word = Bridge.linkLine(p.id)
            RelayRow(
                // The name gets the room: one line, cut with an ellipsis; everything about the PC is on its page.
                title = pcs.name(p.id) ?: p.name,
                titleMaxLines = 1,
                supporting = if (p.id == pcs.defaultId && pcs.peers.size > 1) "$word \u00b7 default" else word,
                leading = { Mark(Icons.Filled.Computer) },
                trailing = { Chevron() },
                onClick = { onPc(p.id) },
            )
        }
    }
    RelayCard {
        RelayRow(
            title = "Pair a new PC",
            supporting = "Scan the QR code shown on your PC",
            titleColor = MaterialTheme.colorScheme.primary,
            trailing = { Chevron() },
            onClick = { ctx.startActivity(Intent(ctx, ScanActivity::class.java)) },
        )
    }
    RelayCard {
        var follow by remember { mutableStateOf(prefs.followRemoval) }
        RelayRow(
            title = "When a PC removes this phone",
            supporting = "Remove the PC here too",
            checked = follow,
            onChecked = { on -> follow = on; prefs.followRemoval = on; Bridge.node?.setFollowRemoval(on) },
        )
    }
}

/** What one PC may do, what is shared with it, and what can be done with it. */
@Composable
internal fun PcPage(p: PbPeer, onGone: () -> Unit) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val pcs = Bridge.pcs.value
    val name = pcs.name(p.id) ?: p.name
    var renaming by rememberSaveable(p.id) { mutableStateOf(false) }
    var removing by rememberSaveable(p.id) { mutableStateOf(false) }
    if (renaming) {
        // What is typed survives rotation (AND-11).
        var text by rememberSaveable(p.id) { mutableStateOf(prefs.pcNickname(p.id).orEmpty()) }
        RelayDialog(
            title = "Rename $name",
            onDismissRequest = { renaming = false },
            confirmText = "Save",
            onConfirm = {
                prefs.setPcNickname(p.id, text)
                renaming = false
                Bridge.pcsChanged(ctx)
                dev.phonebridge.app.publishShareTargets(ctx)
                dev.phonebridge.app.PbService.refresh()
            },
            dismissText = "Cancel",
        ) {
            RelayTextField(
                value = text,
                onValueChange = { text = it.take(dev.phonebridge.app.devices.MAX_NICKNAME) },
                singleLine = true,
                label = { Text("Name on this phone") },
                supportingText = { Text("Only you see it. Leave it empty to use ${p.name}.") },
            )
        }
    }
    if (removing) {
        RelayDialog(
            title = "Remove $name?",
            onDismissRequest = { removing = false },
            confirmText = "Remove",
            destructive = true,
            onConfirm = {
                removing = false
                val removeIt = {
                    // A failed save keeps the PC paired; the list is re-read either way.
                    runCatching { Bridge.node?.tryUnpair(p.id) }.exceptionOrNull()?.let {
                        notifyInfo(ctx, "Couldn't remove $name", "It is still paired. Try again.")
                    }
                    dev.phonebridge.app.afterPcRemoved(ctx, p.id, "settings")
                    onGone()
                }
                // Unpairing is guarded: an unlock first (a failed or cancelled one leaves the PC paired).
                val gateActivity = (ctx as? androidx.fragment.app.FragmentActivity)
                if (gateActivity != null) gateActivity.gated(Guarded.Unpair, "Remove $name") { removeIt() } else removeIt()
            },
            dismissText = "Cancel",
        ) {
            Text("It will no longer be able to connect. You can pair again later by scanning its QR code.", style = MaterialTheme.typography.bodyMedium)
        }
    }
    dev.phonebridge.app.batteryText(Bridge.links.value[p.id])?.let { level ->
        RelayCard { Note("PC battery $level") }
    }
    SectionHeader("When this PC asks to")
    RelayCard {
        ConsentKind.entries.forEachIndexed { i, k ->
            if (i > 0) RowDivider()
            PermissionRow(p, k)
        }
        Note("“Always” allows it without asking. “Never” refuses it without asking.")
        RowDivider()
        var ring by remember(p.id) { mutableStateOf(prefs.pcFlag(p.id, "ring")) }
        RelayRow(
            title = "Ring my phone",
            supporting = "This PC may sound the alarm for up to a minute, to find the phone",
            checked = ring,
            onChecked = { on ->
                val apply = { ring = on; prefs.setPcFlag(p.id, "ring", on); if (!on) dev.phonebridge.app.Ring.stop(ctx) }
                ctx.flipSwitch(SwitchKey.RingPhone, on) { apply() }
            },
        )
    }
    SectionHeader("Share with this PC")
    RelayCard { PcShares(p.id) }
    RelayCard {
        if (pcs.peers.size > 1 && p.id != pcs.defaultId) {
            RelayRow(
                title = "Make default",
                supporting = "Home, tiles and quick sends use this PC",
                onClick = {
                    prefs.defaultPc = p.id
                    // Every surface names the default PC with its own state.
                    Bridge.pcsChanged(ctx)
                    dev.phonebridge.app.PbService.refresh()
                },
            )
            RowDivider()
        }
        LockRow(p.id, name)
        RelayRow(title = "Rename", trailing = { Chevron() }, onClick = { renaming = true })
        RowDivider()
        // Only the running node can remove a PC.
        val up = Bridge.nodeReady.value
        val hint = if (up) null else "Turn on $APP_NAME first"
        RelayRow(title = "Remove", supporting = hint, danger = up, enabled = up, onClick = { removing = true })
        Note("Fingerprint ${p.fingerprint}")
    }
}

/** Asks PC [id] to lock and says what it answered. */
internal suspend fun lockAnswer(node: uniffi.pb_ffi.PbNode, id: String, name: String): String = try {
    node.lockPc(id)
    "$name locked"
} catch (e: kotlinx.coroutines.CancellationException) {
    throw e
} catch (e: Exception) {
    if ("declined" in e.message.orEmpty()) "$name does not allow this. Turn it on in $APP_NAME on that PC"
    else "Couldn't reach $name"
}

/** "Lock PC", only for a PC that says it can be asked. What is said after a tap is what the PC answered. */
@Composable
internal fun LockRow(id: String, name: String) {
    // Known once a link has been up: read again when the links change.
    val node = Bridge.node
    val offered = remember(id, node, Bridge.links.value) { runCatching { node?.peerSupports(id, "lock-pc") == true }.getOrDefault(false) }
    if (!offered || node == null) return
    var said by rememberSaveable(id) { mutableStateOf<String?>(null) }
    var asking by remember(id) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    RelayRow(
        title = "Lock PC",
        supporting = said,
        enabled = !asking,
        onClick = {
            asking = true
            said = null
            scope.launch {
                said = lockAnswer(node, id, name)
                asking = false
            }
        },
    )
    RowDivider()
}

/** One thing a PC can ask for: the answer in effect at its end, the three answers in its menu. */
@Composable
private fun PermissionRow(p: PbPeer, kind: ConsentKind) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val cur = remember(p.id, Bridge.answersChanged.intValue) { prefs.pcAllow(p.id, kind) }
    val label = when (kind) {
        ConsentKind.Control -> "Control this phone"
        ConsentKind.Screen -> "See the screen"
        ConsentKind.Camera -> "Use the camera"
        ConsentKind.Audio -> "Hear the audio"
    }
    val choices = permissionChoices(cur)
    var open by remember { mutableStateOf(false) }
    RelayRow(
        title = label,
        onClick = { open = true },
        trailing = {
            Box {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(choices.first { it.selected }.label, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Icon(Icons.Filled.UnfoldMore, null, Modifier.padding(start = Spacing.xs).size(20.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                RelayMenu(expanded = open, onDismiss = { open = false }) {
                    choices.forEach { c ->
                        DropdownMenuItem(
                            text = { Text(c.label) },
                            modifier = Modifier.semantics { selected = c.selected },
                            trailingIcon = if (c.selected) ({ Icon(Icons.Filled.Check, null) }) else null,
                            onClick = {
                                open = false
                                // Null: already chosen, so nothing changes and no unlock is asked.
                                val next = permissionAfterTap(cur, c.allow) ?: return@DropdownMenuItem
                                val change = { Bridge.answer(ctx, p, kind, next) }
                                val gate = ctx as? androidx.fragment.app.FragmentActivity
                                // Always is guarded: the answer moves only once the unlock succeeds.
                                if (next == Allow.Always && gate != null) gate.gated(Guarded.AlwaysAllow, "Always allow: $label") { change() } else change()
                            },
                        )
                    }
                }
            }
        },
    )
}

/** What this phone shares with PC [id] by itself: on its page, and asked once after pairing. */
@Composable
fun PcShares(id: String) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val resumed = LocalResumeCount.current
    val access = remember(resumed) { hasNotifyAccess(ctx) }
    val opener = rememberAccessOpener()
    listOf(
        Triple("clipboard_sync", "Share the clipboard", "Copy on one, paste on the other. Turn it on in $APP_NAME on the PC too"),
        Triple("notifications", "Show phone notifications", "They appear on the PC as they arrive"),
        Triple("auto_accept", "Accept files automatically", "Files from this PC are saved without a question"),
    ).forEachIndexed { i, (key, title, line) ->
        if (i > 0) RowDivider()
        val on = remember(id, Bridge.answersChanged.intValue) { prefs.pcFlag(id, key) }
        // As on the Notifications page: without access nothing is sent, so the switch is not on.
        val needsAccess = key == "notifications" && !access
        val choose = { v: Boolean ->
            val apply = { prefs.setPcFlag(id, key, v); Bridge.answersChanged.intValue++; Bridge.applyPeerSwitches(ctx); if (key == "clipboard_sync") dev.phonebridge.app.requestClipboardOverlay(ctx, v) }
            // One PC's own switch asks for the same unlock as the all-PCs one (gateFor); Notifications is not gated.
            val gate = when (key) { "clipboard_sync" -> SwitchKey.ShareClipboard; "auto_accept" -> SwitchKey.AcceptAutomatically; else -> null }
            if (gate != null) ctx.flipSwitch(gate, v) { apply() } else apply()
            if (key == "notifications" && v && !access) opener(SpecialAccess.Notifications)
        }
        RelayRow(
            title = title,
            supporting = if (needsAccess && on) "Needs notification access. Tap to turn it on" else line,
            checked = on && !needsAccess,
            trailing = if (needsAccess && on) ({
                RelayTextButton(onClick = { choose(false) }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Not now") }
            }) else null,
            onChecked = choose,
        )
    }
}

/** Asked once, right after pairing: what to share with the new PC. Closing it leaves everything off, as it is. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewPcSheet(id: String, name: String, onDone: () -> Unit) {
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    ModalBottomSheet(onDismissRequest = onDone, sheetState = sheet) {
        // It hands out access: a tap through another app's overlay does nothing.
        dev.phonebridge.app.IgnoreObscuredTouches()
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = Spacing.sm).padding(bottom = Spacing.xl)) {
            Text("Paired with $name", style = MaterialTheme.typography.titleLarge, modifier = Modifier.padding(horizontal = Spacing.lg))
            Text(
                "Choose what the two share. You can change it later in Settings, Paired PCs.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = Spacing.lg, end = Spacing.lg, top = Spacing.xs, bottom = Spacing.sm),
            )
            PcShares(id)
            RelayButton(
                onClick = { scope.launch { sheet.hide() }.invokeOnCompletion { onDone() } },
                modifier = Modifier.fillMaxWidth().padding(start = Spacing.lg, end = Spacing.lg, top = Spacing.lg),
            ) { Text("Done") }
        }
    }
}
