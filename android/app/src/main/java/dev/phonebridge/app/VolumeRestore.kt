package dev.phonebridge.app

/** What to do about the volume a share held (muted or stepped down). */
enum class VolumeAction { RestoreNow, Defer, Nothing }

/** Android 17 (API 37) hardens background audio: volume calls fail silently without a visible window or foreground service. */
private const val AUDIO_HARDENING_SDK = 37

/**
 * Restore at once where Android lets it work; otherwise remember it for the next service start or
 * app open, where it does work (A8).
 */
fun volumeRestoreAction(sdkInt: Int, inForegroundService: Boolean, pending: Boolean): VolumeAction = when {
    !pending -> VolumeAction.Nothing
    inForegroundService || sdkInt < AUDIO_HARDENING_SDK -> VolumeAction.RestoreNow
    else -> VolumeAction.Defer
}

/**
 * A restore with no service of ours around (a Stop pressed on a notification the dead process left behind, or a
 * service start Android refused): a live share keeps the phone muted on purpose and is left alone; otherwise as
 * [volumeRestoreAction] with no foreground service.
 */
fun outsideServiceVolumeAction(sdkInt: Int, shareLive: Boolean): VolumeAction =
    if (shareLive) VolumeAction.Nothing else volumeRestoreAction(sdkInt, inForegroundService = false, pending = true)
