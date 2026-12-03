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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider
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
 * [destructive] draws the primary in the error colour (Remove). [extraText] adds a third answer as a text button
 * left of the dismiss one ("Change PC"); a null or blank label draws no button (C2.3).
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
    extraText: String? = null,
    onExtra: () -> Unit = {},
    content: @Composable () -> Unit,
) {
    val extra = extraText?.takeIf { it.isNotBlank() }
    val dismiss = dismissText?.takeIf { it.isNotBlank() }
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
        // The flow row lays these out left to right before the confirm button: extra, dismiss, then the main action.
        dismissButton = if (extra == null && dismiss == null) null else {
            {
                if (extra != null) TextButton(onClick = onExtra) { Text(extra) }
                if (dismiss != null) TextButton(onClick = onDismiss) { Text(dismiss) }
            }
        },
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
                IgnoreObscuredTouches()
                Text(body, style = MaterialTheme.typography.bodyMedium)
                if (onAlways != null) TextButton(onClick = onAlways) { Text(answers[2]) }
            }
        },
        dismissButton = { FilledTonalButton(onClick = onDeny) { Text(answers[0]) } },
        confirmButton = { Button(onClick = onAllow) { Text(answers[1]) } },
    )
}

/** Logged once per process: a popup whose window could not be found keeps only the view-level filter. */
@Volatile private var noPopupWindowLogged = false

/**
 * Call inside a dialog's or sheet's content. That popup draws in a window of its own, which the activity's
 * `dispatchTouchEvent` never sees, so its window callback is wrapped in [ObscuredTouchFilter]: a tap that went
 * through, or next to, another app's overlay never sends, picks or answers (the [isObscured] rule, partial cover
 * included). The original callback comes back when the popup goes. `filterTouchesWhenObscured` stays as a second layer.
 */
@Composable
fun IgnoreObscuredTouches() {
    val view = LocalView.current
    val window = remember(view) {
        generateSequence(view.parent) { it.parent }.filterIsInstance<DialogWindowProvider>().firstOrNull()?.window
    }
    SideEffect {
        view.filterTouchesWhenObscured = true
        view.rootView.filterTouchesWhenObscured = true
    }
    DisposableEffect(window) {
        val before = window?.callback
        val ours = if (window == null || before == null || before is ObscuredTouchFilter) null else ObscuredTouchFilter(before)
        if (window != null && ours != null) window.callback = ours
        if (window == null && !noPopupWindowLogged) {
            noPopupWindowLogged = true
            android.util.Log.w("PhoneBridge", "TOUCH no popup window found: only fully covered taps are dropped")
        }
        onDispose { if (window != null && ours != null && window.callback === ours) window.callback = ours.original }
    }
}
