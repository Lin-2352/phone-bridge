package dev.phonebridge.app

/**
 * Banking apps refuse to open while an accessibility service is on, so the
 * control service switches itself off once a PC session that used it is over.
 * Never right after the user turned it on (no session yet), and never while
 * the PC still controls the phone or shares its screen. The user may keep it on
 * ([Prefs.keepControlOn]); remote input still pauses while the phone is locked.
 */
/** How long the service may stay on with no PC session before it switches itself off again. */
const val CONTROL_IDLE_OFF_MS = 120_000L

/**
 * The service has been on for [CONTROL_IDLE_OFF_MS] and no session has used it: switched on and never used, or put
 * back by Android after a session (the fresh service has seen none, so [shouldSwitchOff] never fires for it). Left
 * on, it would block banking apps for good. A session that ran is the other rule's business.
 */
fun shouldSwitchOffIdle(keepOn: Boolean, sessionSeen: Boolean, controlledBy: String?, sharingWith: String?, holdingVolumeKeys: Boolean = false): Boolean =
    !keepOn && !sessionSeen && controlledBy == null && sharingWith == null && !holdingVolumeKeys

fun shouldSwitchOff(keepOn: Boolean, sessionSeen: Boolean, controlledBy: String?, sharingWith: String?, holdingVolumeKeys: Boolean = false): Boolean =
    !keepOn && sessionSeen && controlledBy == null && sharingWith == null && !holdingVolumeKeys
