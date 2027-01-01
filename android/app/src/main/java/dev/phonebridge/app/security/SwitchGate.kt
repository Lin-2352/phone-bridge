package dev.phonebridge.app.security

import android.content.Context
import androidx.fragment.app.FragmentActivity

/** The switches that need the unlock when turned on, wherever they are shown (Settings, the Quick panel, a PC's permissions). */
enum class SwitchKey { ShareClipboard, AcceptAutomatically, PasswordsAndCodes, LetPcControl, ShowScreenWithoutAsking, ShareAudioWithoutAsking, SendWithoutConfirm, RingPhone }

/**
 * The one rule for these switches: turning one on asks for the unlock, turning any off never does (it only takes
 * access away). Settings and the Quick panel both go through it, so neither can skip the unlock the other asks for.
 */
fun gateFor(key: SwitchKey, turningOn: Boolean): Guarded? {
    if (!turningOn) return null
    return when (key) {
        // What you copy reaches a PC without a question: an "always allow" (Settings has asked this since the gate came in).
        SwitchKey.ShareClipboard -> Guarded.AlwaysAllow
        // Files from a paired PC land without a question.
        SwitchKey.AcceptAutomatically -> Guarded.AutoAccept
        // Text an app marked sensitive (passwords, codes) leaves the phone: at least as much as Share clipboard.
        SwitchKey.PasswordsAndCodes -> Guarded.AlwaysAllow
        // Each makes every paired PC "Always allow" for control, screen or audio.
        SwitchKey.LetPcControl -> Guarded.AlwaysAllow
        SwitchKey.ShowScreenWithoutAsking -> Guarded.AlwaysAllow
        SwitchKey.ShareAudioWithoutAsking -> Guarded.AlwaysAllow
        // Whatever is shared to a PC leaves without the "Send to PC?" question.
        SwitchKey.SendWithoutConfirm -> Guarded.AlwaysAllow
        // A PC may then make noise here with nobody asked.
        SwitchKey.RingPhone -> Guarded.AlwaysAllow
    }
}

/** What the unlock prompt says the switch is for. */
fun switchReason(key: SwitchKey): String = when (key) {
    SwitchKey.ShareClipboard -> "Share clipboard"
    SwitchKey.AcceptAutomatically -> "Accept files automatically"
    SwitchKey.PasswordsAndCodes -> "Share passwords and codes"
    SwitchKey.LetPcControl -> "Let my PC control this phone"
    SwitchKey.ShowScreenWithoutAsking -> "Show my screen on my PC without asking"
    SwitchKey.ShareAudioWithoutAsking -> "Share audio without asking"
    SwitchKey.SendWithoutConfirm -> "Send without confirming"
    SwitchKey.RingPhone -> "Ring my phone"
}

/**
 * Flips a gated switch: [apply] (the stored value, the node and the switch on screen) runs only once [gateFor] lets it
 * through. A cancelled, failed or abandoned unlock runs nothing, so neither the switch nor the stored value moves.
 */
fun Context.flipSwitch(key: SwitchKey, on: Boolean, apply: () -> Unit) {
    val guard = gateFor(key, on) ?: return apply()
    // No window to ask from: a switch that needs the unlock stays as it was rather than turning on unasked.
    val activity = fragmentActivity() ?: return
    activity.gated(guard, switchReason(key), block = apply)
}

/** The activity behind a (possibly wrapped) context, or null. */
internal fun Context.fragmentActivity(): FragmentActivity? {
    var c: Context? = this
    while (c != null) {
        if (c is FragmentActivity) return c
        c = (c as? android.content.ContextWrapper)?.baseContext
    }
    return null
}
