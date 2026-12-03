package dev.phonebridge.app.ui.components

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Radius

/**
 * Relay's menu (COMPONENTS C1.3): the one place the stock `DropdownMenu` is called, drawn with Relay's corner
 * radius and container colour. Items are `DropdownMenuItem`s; a menu opened for a row lives inside that row, so it
 * closes when the row goes away (C1.5).
 */
@Composable
fun RelayMenu(expanded: Boolean, onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(Radius.chip),
        containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
        tonalElevation = 0.dp,
        content = content,
    )
}
