package dev.phonebridge.app

import dev.phonebridge.app.devices.Allow

/** `ScreenState.control` values (pb-protocol `SCREEN_CONTROL_*`): what the PC window may expect from touch and keys. */
const val SCREEN_CONTROL_AVAILABLE = 1
const val SCREEN_CONTROL_SERVICE_OFF = 2
const val SCREEN_CONTROL_NOT_ALLOWED = 3
const val SCREEN_CONTROL_PAUSED = 4

/**
 * What to tell the PC window about touch. A PC set to Never for control is view only whatever else is true
 * (the PC can only ask); then Relay control being off; then a pause (phone locked, or a prompt of Relay's showing).
 */
fun screenControlState(controlPerm: Allow, serviceOn: Boolean, inputPaused: Boolean): Int = when {
    controlPerm == Allow.Never -> SCREEN_CONTROL_NOT_ALLOWED
    !serviceOn -> SCREEN_CONTROL_SERVICE_OFF
    inputPaused -> SCREEN_CONTROL_PAUSED
    else -> SCREEN_CONTROL_AVAILABLE
}

/** Touch, keys and Dim from the PC window are dropped unless the state is available or only paused (the pause drops them itself). */
fun screenInputDropped(state: Int): Boolean = state == SCREEN_CONTROL_NOT_ALLOWED || state == SCREEN_CONTROL_SERVICE_OFF

/** Touch from the PC window can work (no pause counted): what the share notice and the consent text may promise. */
fun screenTouchUsable(controlPerm: Allow, serviceOn: Boolean): Boolean =
    screenControlState(controlPerm, serviceOn, inputPaused = false) == SCREEN_CONTROL_AVAILABLE
