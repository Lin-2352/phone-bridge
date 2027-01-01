package dev.phonebridge.app.widget

import dev.phonebridge.app.LinkState
import dev.phonebridge.app.relayStatus

/**
 * The widget's status line: the shared [relayStatus] on one line. [running] means the service runs and
 * its node is up; [starting] the service runs but the node is not up yet.
 */
fun widgetLabel(running: Boolean, pcName: String?, link: LinkState?, starting: Boolean = false): String =
    relayStatus(running || starting, running, pcName, link).line

/** Three buttons of 48 dp with their gaps need 160 dp; narrower, the default PC is picked inside Relay. */
fun chooserIsButton(widthDp: Float, several: Boolean): Boolean = several && widthDp >= 160

/** "Turn off" is one more 48 dp button, beside the chooser if there is one; narrower, the tile and Relay turn it off. */
fun offIsButton(widthDp: Float, several: Boolean): Boolean = widthDp >= if (chooserIsButton(widthDp, several)) 212 else 160

/** The widget's line, as this process knows it now. */
fun widgetLine(ctx: android.content.Context): String = dev.phonebridge.app.Bridge.status(ctx).line

/** The peer of a screen or camera share for the "Connected" answer: none while it only waits for a resume after a dead link. */
fun inContact(peer: String?, waitingForResume: Boolean): String? = if (waitingForResume) null else peer

/**
 * The widget's "connected" colour (M8): it follows the default PC's own link, as its text does, so another PC's
 * session never colours a line that names the default PC.
 */
fun widgetHighlighted(running: Boolean, defaultLink: LinkState?): Boolean = running && defaultLink == LinkState.Connected

/**
 * Whether the widget's staleness alarm is armed (P8 item 2). Anything drawn while Relay runs (Connected, Connecting,
 * Not connected, Waiting) is wrong once the process dies without onDestroy; "Relay is off" is what a fresh process
 * draws anyway, so only then is there nothing to correct.
 */
fun widgetStaleAlarm(running: Boolean): Boolean = running

/**
 * Connected as Home means it (ui/home/HomeTab.kt `live`, worded "Connected" by `pcStatus`): only while
 * the PC really has a session open with this phone, or controls it, or sees its screen or camera.
 */
fun widgetConnected(running: Boolean, pc: String?, sessions: Int, controlledBy: String?, screenTo: String?, cameraTo: String?, audioWith: String? = null): Boolean =
    running && pc != null && (sessions > 0 || controlledBy != null || screenTo != null || cameraTo != null || audioWith != null)
