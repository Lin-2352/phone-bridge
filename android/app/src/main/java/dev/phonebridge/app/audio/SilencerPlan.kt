package dev.phonebridge.app.audio

/** The Settings row's second line: Android may have refused the silencer on this phone, and then audio is NOT silent. */
fun silenceRowText(silence: Boolean, unsupported: Boolean): String = when {
    silence && unsupported -> "Not supported on this phone: audio plays on the phone and on the PC"
    silence -> "On. Audio plays only on the PC, and this phone's volume bar sets its level. Your own volume comes back when streaming stops"
    else -> "Off. Audio plays on this phone and on the PC"
}

/** Relative steps that give the phone its own volume back. Negative [saved]: no share was running. */
fun stepsBack(current: Int, saved: Int): Int = if (saved < 0) 0 else saved - current

/**
 * The loudest PC level a share starts at: 24 dB below full (6% of full level on the 3 dB steps), so audio that
 * starts loud is never a shock in headphones, and a few presses reach a normal level (owner, 2026-11-15).
 */
const val SHARE_START_MAX_STEP = 8

/**
 * The PC level a muted share starts at: the last one, never above [SHARE_START_MAX_STEP]. A saved 0 would be
 * silence with nothing on screen to explain it, so it starts at the cap.
 */
fun muteShareStartStep(saved: Int): Int =
    if (saved <= 0) SHARE_START_MAX_STEP else clampStep(saved).coerceAtMost(SHARE_START_MAX_STEP)

/**
 * The PC level a share starts at. [oldIndex]: where a version before this left the volume bar, which
 * set the level then, so nothing jumps in the user's headphones; -1 once it has been taken over.
 */
fun shareStartStep(saved: Int, oldIndex: Int, max: Int): Int =
    if (oldIndex > 0) stepForIndex(oldIndex, max).coerceAtMost(SHARE_START_MAX_STEP) else muteShareStartStep(saved)

/** The level to keep for the next share. Silence is for now: the next share comes back at one that was heard. */
fun rememberedStep(saved: Int, step: Int): Int = if (step > 0) step else saved

/** Whether a share keeps the phone silent right now. */
fun silenceWanted(silencePhone: Boolean, silenceEarphones: Boolean, earphonesOn: Boolean): Boolean =
    silencePhone && (silenceEarphones || !earphonesOn)

/** Output devices people wear. A Bluetooth speaker counts too: Android reports it the same way. */
@android.annotation.SuppressLint("InlinedApi") // Only numbers: an older phone just never reports them.
fun isEarphones(type: Int): Boolean = when (type) {
    android.media.AudioDeviceInfo.TYPE_WIRED_HEADSET,
    android.media.AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
    android.media.AudioDeviceInfo.TYPE_USB_HEADSET,
    android.media.AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
    android.media.AudioDeviceInfo.TYPE_BLE_HEADSET,
    android.media.AudioDeviceInfo.TYPE_HEARING_AID,
    -> true
    else -> false
}

/** Android keeps a volume per output, so a saved one is only walked back on the output it came from. */
fun volumeGoesBack(savedOnEarphones: Boolean, earphonesOn: Boolean): Boolean = savedOnEarphones == earphonesOn

/**
 * Whether a volume hold left by a process that died is walked back: only while the stream is still as Relay left it,
 * muted and at the held step. Otherwise someone has set it since, and walking back could make the speaker louder than
 * they chose.
 */
fun staleHoldGoesBack(wasMuted: Boolean, indexAfterUnmute: Int, held: Int): Boolean = wasMuted && indexAfterUnmute == held

/** Whether a stream that is not walked back gets its mute again: it was unmuted only to read its step. */
fun mutesAgain(wasMuted: Boolean, walkedBack: Boolean): Boolean = wasMuted && !walkedBack

/** The most the capture thread waits for an encoded packet: far longer than encoding takes. */
const val ENCODER_WAIT_US = 5_000L

/**
 * How long to wait for the encoder's next packet, in microseconds. A packet that isn't collected when
 * it is ready sits there until the next piece of capture, up to 21 ms later: delay, and a less even
 * stream, for nothing. When no packet can be ready, nothing is waited for.
 */
fun encoderWaitUs(pendingBytes: Long, bytesPerPacket: Long): Long =
    if (pendingBytes >= bytesPerPacket) ENCODER_WAIT_US else 0L

/** Home's card for a share: title and line. */
fun audioShareCard(source: AudioSource, peer: String): Pair<String, String> =
    if (source == AudioSource.MICROPHONE) {
        "Sharing your microphone with $peer" to "Your PC hears this phone's microphone"
    } else {
        "Sharing this phone's audio with $peer" to "What this phone plays goes to your PC"
    }

/**
 * Silencing starts from a queued job, so it may run late. Once the service is gone its final
 * restore has run (or waits for this lock), and silencing now would outlast Relay.
 */
fun speakerMayBegin(serviceUp: Boolean): Boolean = serviceUp
