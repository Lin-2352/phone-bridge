package dev.phonebridge.app

/** What needs Android's capture grant (MediaProjection). */
enum class Capture { Screen, PhoneAudio }

/**
 * Android lets an app hold one capture grant, and taking a second ends the first (AOSP
 * MediaProjectionManagerService.startProjectionLocked). So a share that needs one is refused, with this reason,
 * while the other runs, instead of silently ending it. Null: nothing in the way.
 */
fun captureClash(wanted: Capture, screenLive: Boolean, audioCapturing: Boolean): String? = when {
    wanted == Capture.PhoneAudio && screenLive ->
        "Phone audio can't start while this phone's screen is shared: Android lets an app capture one at a time. Stop the screen share first"
    wanted == Capture.Screen && audioCapturing ->
        "The screen can't be shared while phone audio is: Android lets an app capture one at a time. Stop phone audio first"
    else -> null
}

/**
 * Whether taking the grant for [wanted] must first release Instant screen's idle kept capture ([screenArmed]): the
 * new grant ends it anyway, so Relay lets it go knowingly instead of finding it gone.
 */
fun releasesArmedScreen(wanted: Capture, screenArmed: Boolean): Boolean = wanted == Capture.PhoneAudio && screenArmed
