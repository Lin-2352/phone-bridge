package dev.phonebridge.app

import dev.phonebridge.app.ui.components.RelayTextButton
import dev.phonebridge.app.ui.components.RelayButton
import dev.phonebridge.app.ui.components.RelayOutlinedButton
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import dev.phonebridge.app.ui.Tokens

/** The spacing scale of `design/tokens.toml`, by name. */
object Spacing {
    val xs: Dp = Tokens.Space[0]
    val sm: Dp = Tokens.Space[1]
    val md: Dp = Tokens.Space[2]
    val lg: Dp = Tokens.Space[3]
    val xl: Dp = Tokens.Space[4]
    val xxl: Dp = Tokens.Space[5]
}

/** The corner radii of `design/tokens.toml`: small chips, cards, banners, big home card and dialogs. */
object Radius {
    val chip: Dp = Tokens.Radius[2]
    val card: Dp = Tokens.Shape.Card
    val banner: Dp = Tokens.Radius[3]
    val hero: Dp = Tokens.Shape.Sheet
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
    /** False for one that only Back or a button closes. */
    dismissOnClickOutside: Boolean = true,
    content: @Composable () -> Unit,
) {
    val extra = extraText?.takeIf { it.isNotBlank() }
    val buttons = dialogButtons(confirmText, dismissText)
    val main = buttons.filled
    // With no main action the dismiss takes the right-hand slot itself; otherwise it sits left of the main action.
    val leftDismiss = if (main != null) buttons.text else null
    AlertDialog(
        onDismissRequest = onDismissRequest,
        properties = androidx.compose.ui.window.DialogProperties(dismissOnClickOutside = dismissOnClickOutside),
        shape = RoundedCornerShape(Radius.hero),
        title = title?.let { { Text(it, style = MaterialTheme.typography.titleLarge) } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(Spacing.lg)) { content() }
        },
        confirmButton = {
            when {
                main != null && destructive -> RelayButton(
                    onClick = onConfirm,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = MaterialTheme.colorScheme.error,
                        contentColor = MaterialTheme.colorScheme.onError,
                    ),
                ) { Text(main) }
                main != null -> RelayButton(onClick = onConfirm) { Text(main) }
                buttons.text != null -> RelayTextButton(onClick = onDismiss, modifier = safeTapArea()) { Text(buttons.text) }
            }
        },
        // The flow row lays these out left to right before the confirm button: extra, dismiss, then the main action.
        // The dismiss says no (Cancel, No): the only one a covered tap may press below Android 12 ([honoursCoveredTap]).
        dismissButton = if (extra == null && leftDismiss == null) null else {
            {
                if (extra != null) RelayTextButton(onClick = onExtra) { Text(extra) }
                if (leftDismiss != null) RelayTextButton(onClick = onDismiss, modifier = safeTapArea()) { Text(leftDismiss) }
            }
        },
    )
}

/** The line round the consent answers that are not the filled one. */
internal fun consentEdge(s: androidx.compose.material3.ColorScheme) = s.outline

/**
 * The consent prompt shared by camera, screen, control and phone audio: the kind's mark, what is asked for which PC,
 * one line on what that means, then the answers under each other, each as wide and as plain to tap as the next.
 * [onAlways] adds "Always allow", stored for that PC; "Allow once" answers only this request and is never stored (ruling P5).
 */
@Composable
fun ConsentDialog(
    title: String,
    body: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    onAllow: () -> Unit,
    onDeny: () -> Unit,
    onAlways: (() -> Unit)? = null,
) {
    val answers = dev.phonebridge.app.devices.consentAnswers(alwaysOffered = onAlways != null)
    val wide = Modifier.fillMaxWidth().heightIn(min = 48.dp)
    val edge = androidx.compose.foundation.BorderStroke(1.dp, consentEdge(MaterialTheme.colorScheme))
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDeny,
        modifier = Modifier.widthIn(max = 320.dp),
        // These windows open on their own, sometimes under a finger: a stray tap beside one must not answer it.
        properties = androidx.compose.ui.window.DialogProperties(dismissOnClickOutside = false),
        shape = RoundedCornerShape(Radius.hero),
        icon = { dev.phonebridge.app.ui.components.Mark(icon) },
        title = { Text(title, style = MaterialTheme.typography.titleLarge, textAlign = androidx.compose.ui.text.style.TextAlign.Center) },
        text = {
            IgnoreObscuredTouches()
            Text(body, Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), style = MaterialTheme.typography.bodyMedium, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        },
        confirmButton = {
            Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(Spacing.sm)) {
                RelayButton(onClick = onAllow, modifier = wide) { Text(answers[1]) }
                if (onAlways != null) RelayOutlinedButton(onClick = onAlways, modifier = wide, border = edge) { Text(answers[2]) }
                // Deny is the one answer a covered tap may still give below Android 12 ([honoursCoveredTap]).
                RelayOutlinedButton(onClick = onDeny, modifier = safeTapArea().then(wide), border = edge) { Text(answers[0]) }
            }
        },
    )
}

/** Logged once per process: a popup whose window could not be found keeps only the view-level filter. */
@Volatile private var noPopupWindowLogged = false

/** Where each popup window's Safe buttons ([safeTapArea]) are, in that window's coordinates, keyed by its root view. */
private object SafeTaps {
    private val areas = java.util.WeakHashMap<android.view.View, MutableMap<Any, androidx.compose.ui.geometry.Rect>>()

    @Synchronized fun put(root: android.view.View, key: Any, r: androidx.compose.ui.geometry.Rect) {
        areas.getOrPut(root) { HashMap() }[key] = r
    }

    @Synchronized fun remove(root: android.view.View, key: Any) {
        areas[root]?.remove(key)
    }

    @Synchronized fun contains(root: android.view.View, x: Float, y: Float): Boolean =
        areas[root]?.values?.any { it.contains(androidx.compose.ui.geometry.Offset(x, y)) } == true
}

/**
 * The modifier for a button that says no (Cancel, Deny, No): below Android 12 a tap through another app's overlay
 * may still press it ([honoursCoveredTap]), where [IgnoreObscuredTouches] filters the popup. Every other button is
 * a Grant and stays out of reach of a covered tap.
 */
@Composable
fun safeTapArea(): Modifier {
    val root = LocalView.current.rootView
    val key = remember { Any() }
    DisposableEffect(root) { onDispose { SafeTaps.remove(root, key) } }
    return Modifier.onGloballyPositioned { SafeTaps.put(root, key, it.boundsInWindow()) }
}

/**
 * Call inside a dialog's or sheet's content. That popup draws in a window of its own, which the activity's
 * `dispatchTouchEvent` never sees, so its window callback is wrapped in [ObscuredTouchFilter]: a tap that went
 * through, or next to, another app's overlay never sends, picks or answers (the [isObscured] rule, partial cover
 * included). The original callback comes back when the popup goes. `filterTouchesWhenObscured` stays as a second
 * layer from Android 12. Below Android 12 overlays cannot be hidden: the filter alone decides there, so a covered
 * tap on a Safe button ([safeTapArea]: a single finger) still says no, and after a dropped tap one line says why.
 */
@Composable
fun IgnoreObscuredTouches() {
    val view = LocalView.current
    val window = remember(view) {
        generateSequence(view.parent) { it.parent }.filterIsInstance<DialogWindowProvider>().firstOrNull()?.window
    }
    val sdk = android.os.Build.VERSION.SDK_INT
    var covered by remember { mutableStateOf(false) }
    SideEffect {
        // The view-level filter would drop the covered tap on Cancel before the window filter's rule could pass it; it
        // stays wherever no window filter is in place (runs after the DisposableEffect below has installed it).
        val viewLayer = sdk >= android.os.Build.VERSION_CODES.S || window?.callback !is ObscuredTouchFilter
        view.filterTouchesWhenObscured = viewLayer
        view.rootView.filterTouchesWhenObscured = viewLayer
    }
    DisposableEffect(window) {
        // Other apps' overlays are hidden while this popup shows (Android 12+): a dimmer or a floating button
        // would otherwise cover it and every tap on it would be dropped.
        val hides = window != null && android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S
        if (hides) window!!.setHideOverlayWindows(true)
        val before = window?.callback
        val root = view.rootView
        val ours = if (window == null || before == null || before is ObscuredTouchFilter) null else ObscuredTouchFilter(
            before,
            kindAt = { ev -> if (ev != null && ev.pointerCount == 1 && SafeTaps.contains(root, ev.x, ev.y)) TapKind.Safe else TapKind.Grant },
            onDropped = { covered = true },
        )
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
    if (covered && sdk < android.os.Build.VERSION_CODES.S) {
        Text("Another app is covering the screen. Turn it off to answer.", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
    }
}
