package dev.phonebridge.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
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

/** The buttons a [RelayDialog] draws: [filled] is the main action on the right, [text] the dismiss as a text button. */
data class DialogButtons(val filled: String?, val text: String?)

/**
 * Which buttons a dialog draws (COMPONENTS C2.3): a null or blank label draws no button, and with no main action
 * the dismiss ("Cancel" on a progress dialog) is a text button, never the filled main action.
 */
fun dialogButtons(confirm: String?, dismiss: String?): DialogButtons =
    DialogButtons(confirm?.takeIf { it.isNotBlank() }, dismiss?.takeIf { it.isNotBlank() })

/**
 * The app's dialog: one shape and type convention. The primary action is a
 * filled button on the right; the dismiss action is a TextButton on its left.
 * [destructive] draws the primary in the error colour (Remove). [extraText] adds a third answer as a text button
 * left of the dismiss one ("Change PC"). A null or blank label draws no button, and a dialog with no main action
 * shows its dismiss alone as a text button ([dialogButtons]). The content scrolls inside the dialog when it is longer
 * than the window, and the buttons stay in view (C2.6).
 */
@Composable
fun RelayDialog(
    title: String?,
    onDismissRequest: () -> Unit,
    confirmText: String?,
    onConfirm: () -> Unit = {},
    dismissText: String? = null,
    onDismiss: () -> Unit = onDismissRequest,
    destructive: Boolean = false,
    extraText: String? = null,
    onExtra: () -> Unit = {},
    content: @Composable () -> Unit,
) {
    val extra = extraText?.takeIf { it.isNotBlank() }
    val buttons = dialogButtons(confirmText, dismissText)
    val main = buttons.filled
    // With no main action the dismiss takes the right-hand slot itself; otherwise it sits left of the main action.
    val leftDismiss = if (main != null) buttons.text else null
    AlertDialog(
        onDismissRequest = onDismissRequest,
        shape = RoundedCornerShape(Radius.hero),
        title = title?.let { { Text(it, style = MaterialTheme.typography.headlineSmall) } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(Spacing.lg)) { content() }
        },
        confirmButton = {
            when {
                main != null && destructive -> Button(
                    onClick = onConfirm,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                ) { Text(main) }
                main != null -> Button(onClick = onConfirm) { Text(main) }
                buttons.text != null -> TextButton(onClick = onDismiss) { Text(buttons.text) }
            }
        },
        // The flow row lays these out left to right before the confirm button: extra, dismiss, then the main action.
        dismissButton = if (extra == null && leftDismiss == null) null else {
            {
                if (extra != null) TextButton(onClick = onExtra) { Text(extra) }
                if (leftDismiss != null) TextButton(onClick = onDismiss) { Text(leftDismiss) }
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
        // Other apps' overlays are hidden while this popup shows (Android 12+): a dimmer or a floating button
        // would otherwise cover it and every tap on it would be dropped.
        val hides = window != null && android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S
        if (hides) window!!.setHideOverlayWindows(true)
        val before = window?.callback
        val ours = if (window == null || before == null || before is ObscuredTouchFilter) null else ObscuredTouchFilter(before)
        if (window != null && ours != null) window.callback = ours
        if (window == null && !noPopupWindowLogged) {
            noPopupWindowLogged = true
            android.util.Log.w("PhoneBridge", "TOUCH no popup window found: only fully covered taps are dropped")
        }
        onDispose {
            if (window != null && ours != null && window.callback === ours) window.callback = ours.original
            if (hides) window!!.setHideOverlayWindows(false)
        }
    }
}
