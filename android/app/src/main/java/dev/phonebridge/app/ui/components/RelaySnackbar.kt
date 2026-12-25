package dev.phonebridge.app.ui.components

import dev.phonebridge.app.ui.components.RelayTextButton
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing

/**
 * Relay's timed bar (COMPONENTS C3.1): 16 dp corners, `surfaceContainerHigh` with `onSurface` text, at most two
 * lines. It only confirms something the person just did ("Copied", "Removed from history"); an explanation goes in
 * the row's Details or a dialog instead. Show it for 4 s, or 10 s when it carries an action.
 */
@Composable
fun RelaySnackbarHost(state: SnackbarHostState, modifier: Modifier = Modifier) {
    SnackbarHost(state, modifier.padding(underBarPadding { it.all })) { data ->
        val colors = MaterialTheme.colorScheme
        Snackbar(
            modifier = Modifier.padding(Spacing.md),
            shape = RoundedCornerShape(Radius.card),
            containerColor = colors.surfaceContainerHigh,
            contentColor = colors.onSurface,
            action = data.visuals.actionLabel?.let { label ->
                { RelayTextButton(onClick = data::performAction) { Text(label, color = colors.primary) } }
            },
        ) {
            Text(data.visuals.message, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}
