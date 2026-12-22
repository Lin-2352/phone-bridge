package dev.phonebridge.app.ui

import dev.phonebridge.app.Spacing
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.IgnoreObscuredTouches
import uniffi.pb_ffi.PbPeer

/** One PC in the picker: its label (a fingerprint suffix when names repeat), its status line and its flags. */
data class PickerRow(
    val id: String,
    val label: String,
    val status: String,
    val isDefault: Boolean,
    val live: Boolean,
)

/**
 * The picker's rows: the default PC first, then the connected ones, then the rest, each group by name ignoring
 * case. Two PCs with the same name get a suffix of the first four characters of their fingerprint. [names], when it
 * holds a PC, gives its label instead (the nickname labels of `devices.labels`, which carry their own suffix).
 * A PC that is away is only "Not connected": when it was last seen is on Home alone.
 */
fun pickerRows(
    peers: List<PbPeer>,
    live: Set<String>,
    defaultId: String?,
    names: Map<String, String> = emptyMap(),
): List<PickerRow> {
    val repeated = peers.groupBy { it.name }.filterValues { it.size > 1 }.keys
    return peers
        .map { p ->
            val label = names[p.id] ?: if (p.name in repeated) "${p.name} (${p.fingerprint.take(4)})" else p.name
            val isLive = p.id in live
            PickerRow(
                id = p.id,
                label = label,
                status = if (isLive) "Connected" else "Not connected",
                isDefault = p.id == defaultId,
                live = isLive,
            )
        }
        .sortedWith(
            compareBy<PickerRow>({ !it.isDefault }, { !it.live }, { it.label.lowercase() }),
        )
}

/**
 * What the share target's confirm dialog shows. [targetId] is the PC that Send sends to and that [title] names, so
 * the two never disagree; null only while no PC is known yet (the service is still starting).
 */
data class ShareDialogModel(
    val title: String,
    val canChangePc: Boolean,
    val rows: List<PickerRow>,
    val targetId: String? = null,
)

/**
 * "Send to <PC>?" for the PC [chosenId], or, when that PC is no longer paired, the default [defaultId] (else the first
 * PC, as `Bridge.defaultPeer` picks it): a removed PC is never named or sent to. "Change PC" only with two or more
 * PCs. The rows are in `devices.sendTarget` order (the chosen PC first, then by name); "(default)" marks [defaultId].
 */
fun shareDialogModel(
    peers: List<PbPeer>,
    chosenId: String?,
    names: Map<String, String>,
    defaultId: String? = null,
    live: Set<String> = emptySet(),
): ShareDialogModel {
    val target = peers.firstOrNull { it.id == chosenId } ?: peers.firstOrNull { it.id == defaultId } ?: peers.firstOrNull()
    val label = target?.let { names[it.id] ?: it.name }
    val order = (dev.phonebridge.app.devices.sendTarget(peers, null, target?.id) as? dev.phonebridge.app.devices.SendTarget.Ask)?.ids
        ?: peers.map { it.id }
    val rows = pickerRows(peers, live, defaultId, names).sortedBy { order.indexOf(it.id) }
    return ShareDialogModel(
        title = "Send to ${label ?: "your PC"}?",
        canChangePc = peers.size >= 2,
        rows = rows,
        targetId = target?.id,
    )
}

/** The picker sheet: tap a PC to send to it. Dismissing it sends nothing. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
fun DevicePickerSheet(
    rows: List<PickerRow>,
    onPick: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    ModalBottomSheet(onDismissRequest = onDismiss) {
        IgnoreObscuredTouches()
        Column(Modifier.fillMaxWidth().padding(bottom = Spacing.xl)) {
            Text(
                "Send to",
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.padding(start = Spacing.xl, end = Spacing.xl, bottom = Spacing.sm),
            )
            rows.forEach { row ->
                Column(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .clickable(role = Role.Button) { onPick(row.id) }
                        .semantics(mergeDescendants = true) {}
                        .padding(horizontal = Spacing.xl, vertical = Spacing.md),
                    verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
                    horizontalAlignment = Alignment.Start,
                ) {
                    Text(
                        if (row.isDefault) "${row.label} (default)" else row.label,
                        style = MaterialTheme.typography.titleMedium,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        row.status,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}
