package dev.phonebridge.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** The one spacing scale. */
object Spacing {
    val xs: Dp = 4.dp
    val sm: Dp = 8.dp
    val md: Dp = 12.dp
    val lg: Dp = 16.dp
    val xl: Dp = 24.dp
}

/** The corner radii: small chips, cards, banners, big home card and dialogs. */
object Radius {
    val chip = 12.dp
    val card = 16.dp
    val banner = 20.dp
    val hero = 28.dp
}

/**
 * The app's dialog: one shape and type convention. The primary action is a
 * filled button on the right; the dismiss action is a TextButton on its left.
 * [destructive] draws the primary in the error colour (Remove).
 */
@Composable
fun RelayDialog(
    title: String?,
    onDismissRequest: () -> Unit,
    confirmText: String,
    onConfirm: () -> Unit,
    dismissText: String? = null,
    onDismiss: () -> Unit = onDismissRequest,
    destructive: Boolean = false,
    content: @Composable () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismissRequest,
        shape = RoundedCornerShape(Radius.hero),
        title = title?.let { { Text(it, style = MaterialTheme.typography.headlineSmall) } },
        text = { Column(verticalArrangement = Arrangement.spacedBy(Spacing.lg)) { content() } },
        confirmButton = {
            if (destructive) {
                Button(
                    onClick = onConfirm,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                ) { Text(confirmText) }
            } else {
                Button(onClick = onConfirm) { Text(confirmText) }
            }
        },
        dismissButton = dismissText?.let { { TextButton(onClick = onDismiss) { Text(it) } } },
    )
}

/**
 * The consent prompt shared by camera, screen, control and phone audio: heading, one line
 * on what is shared with which PC, then Deny and Allow once, both plainly tappable
 * (Deny is tonal, not a bare text button). [onAlways] adds "Always allow", stored for that PC;
 * "Allow once" answers only this request and is never stored (ruling P5).
 */
@Composable
fun ConsentDialog(
    title: String,
    body: String,
    onAllow: () -> Unit,
    onDeny: () -> Unit,
    onAlways: (() -> Unit)? = null,
) {
    val answers = dev.phonebridge.app.devices.consentAnswers(alwaysOffered = onAlways != null)
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDeny,
        // These windows open on their own, sometimes under a finger: a stray tap beside one must not answer it.
        properties = androidx.compose.ui.window.DialogProperties(dismissOnClickOutside = false),
        shape = RoundedCornerShape(Radius.hero),
        title = { Text(title, style = MaterialTheme.typography.headlineSmall) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(Spacing.sm)) {
                Text(body, style = MaterialTheme.typography.bodyMedium)
                if (onAlways != null) TextButton(onClick = onAlways) { Text(answers[2]) }
            }
        },
        dismissButton = { FilledTonalButton(onClick = onDeny) { Text(answers[0]) } },
        confirmButton = { Button(onClick = onAllow) { Text(answers[1]) } },
    )
}
