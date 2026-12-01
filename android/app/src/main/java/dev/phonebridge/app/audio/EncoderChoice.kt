package dev.phonebridge.app.audio

/** What turns a phone to PC share into Opus. */
enum class ShareEncoderKind {
    /** Relay's own encoder, on the capture thread (`PbAudioOut.sendPcm`). */
    NATIVE,

    /** Android's encoder, which runs in the media process (`OpusEncoder`); PCM if it cannot start either. */
    MEDIACODEC,
}

/**
 * Relay's own encoder unless a debug build asked for Android's ([requested] "mediacodec", for
 * comparing the two) or Relay's cannot take this format ([nativeOk]). Android's encoder answers
 * through another process, and on a busy phone its packets came in bunches the PC heard as gaps.
 */
fun pickShareEncoder(requested: String?, nativeOk: Boolean): ShareEncoderKind =
    if (nativeOk && requested != "mediacodec") ShareEncoderKind.NATIVE else ShareEncoderKind.MEDIACODEC
