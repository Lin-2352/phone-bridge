package dev.phonebridge.app.ui

import dev.phonebridge.app.Spacing
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.SwapVert
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.ui.components.EmptyState
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ui.components.glass

/** The Transfers screen: files moving now, waiting, and finished, fed from [Transfers.items]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TransfersScreen(onBack: () -> Unit) {
    // Only the order here: a step of one file's progress redraws that row, not the screen.
    val rows by remember { derivedStateOf { transferRows(Transfers.items).map { it.id } } }
    Scaffold(
        containerColor = dev.phonebridge.app.ui.components.pageColor(),
        topBar = {
            TopAppBar(
                colors = androidx.compose.material3.TopAppBarDefaults.topAppBarColors(
                    containerColor = dev.phonebridge.app.ui.components.pageColor(MaterialTheme.colorScheme.surface),
                ),
                title = { Text("Transfers") },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back") }
                },
            )
        },
    ) { pad ->
        val lit = LocalLit.current
        if (rows.isEmpty() && lit) {
            EmptyState(emptyTransfersText(), "Files you send or receive show up here.", Modifier.padding(pad).fillMaxSize().wrapContentHeight(Alignment.CenterVertically), Icons.Filled.SwapVert)
            return@Scaffold
        }
        if (rows.isEmpty()) {
            Text(
                emptyTransfersText(),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(pad).padding(Spacing.xl),
            )
            return@Scaffold
        }
        LazyColumn(Modifier.padding(pad).fillMaxSize().padding(horizontal = Spacing.lg)) {
            items(rows, key = { it }) { id ->
                val item = remember(id) { derivedStateOf { Transfers.items.firstOrNull { it.id == id } } }.value ?: return@items
                val r = transferRow(item)
                Column(
                    (if (lit) Modifier.padding(vertical = Spacing.xs).glass(Radius.card).fillMaxWidth().padding(horizontal = Spacing.lg, vertical = Spacing.md) else Modifier.fillMaxWidth().padding(vertical = Spacing.sm))
                        .semantics(mergeDescendants = true) { contentDescription = "${r.title}, ${r.status}, ${r.percentText}" },
                ) {
                    Text(r.title, style = MaterialTheme.typography.bodyLarge, color = if (lit) MaterialTheme.colorScheme.onSurface else androidx.compose.ui.graphics.Color.Unspecified)
                    Text(r.status, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (r.state == TransferState.Running && item.size > 0) {
                        Spacer(Modifier.height(6.dp))
                        LinearProgressIndicator(progress = { item.done.toFloat() / item.size.toFloat() }, modifier = Modifier.fillMaxWidth())
                    }
                }
            }
        }
    }
}
