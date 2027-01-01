package dev.phonebridge.app.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Spacing
import kotlinx.coroutines.delay

const val COPY_FAILED = "Couldn't copy"

/** How long a Copy button says it worked. */
const val COPIED_MS = 1500L

/** Puts [text] on the clipboard; false if Android refused. */
fun copyText(ctx: Context, label: String, text: String): Boolean = try {
    ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(label, text))
    true
} catch (e: RuntimeException) {
    false // SecurityException, or a clip too large for the clipboard
}

/**
 * Every Copy button (7.1): a green check and "Copied" for 1.5 s, only once [write] worked. Nothing moves, so there is
 * nothing to calm under reduced motion; a screen reader is told.
 */
@Composable
fun CopyButton(write: () -> Boolean, modifier: Modifier = Modifier) {
    var copies by remember { mutableIntStateOf(0) }
    LaunchedEffect(copies) {
        if (copies > 0) {
            delay(COPIED_MS)
            copies = 0
        }
    }
    RelayTextButton(onClick = { if (write()) copies++ }, modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite }) {
        if (copies > 0) {
            val green = tintColor(RelayTint.Success)
            Icon(Icons.Filled.Check, null, Modifier.size(18.dp), tint = green)
            Text("Copied", Modifier.padding(start = Spacing.xs), color = green)
        } else {
            Text("Copy", color = LocalContentColor.current)
        }
    }
}
