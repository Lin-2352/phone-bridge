package dev.phonebridge.app.audio

/**
 * How long a phone-to-PC capture is kept after its link died, so the PC's retry resumes it without asking Android
 * again (the capture permission works once). Must equal pb-ffi's AUDIO_RESUME_GRACE (150 s), which is longer than
 * the PC's 120 s of retries because each side's 45 s watchdog fires on its own clock.
 */
const val AUDIO_GRACE_MS = 150_000L

/** The format of the kept capture: a resume must ask for the same one. */
data class KeptFormat(val sampleRate: Int, val channels: Int)

/** Whether an ended phone-to-PC share keeps its capture for the PC's retry: only after a dead link. */
fun keepsCapture(cause: EndCause, capturing: Boolean): Boolean = cause == EndCause.LINK_DOWN && capturing

/** A resume needs a kept capture of the same format, from a PC not set to Never meanwhile. */
fun resumeAllowed(blockedByNever: Boolean, kept: KeptFormat?, sampleRate: Int, channels: Int): Boolean =
    !blockedByNever && canResume(kept, sampleRate, channels)

/** Whether the PC's resume request can take the kept capture. */
fun canResume(kept: KeptFormat?, sampleRate: Int, channels: Int): Boolean =
    kept != null && kept.sampleRate == sampleRate && kept.channels == channels

/**
 * Hands one captured frame to [sink]. A send that fails because the session already ended ([closed]; it closed a
 * moment before the phone heard why) drops that sink and returns false instead of throwing: a throw from the capture
 * callback ends the capture, and after a dead link the capture must stay for the PC's retry. Any other failure is
 * rethrown and ends the capture, as before. No sink: nothing is sent. Inline: it runs for every captured frame.
 */
inline fun <S> forwardFrame(sink: S?, send: (S) -> Unit, closed: (S) -> Boolean, drop: (S) -> Unit): Boolean {
    if (sink == null) return false
    try {
        send(sink)
        return true
    } catch (e: Exception) {
        if (!closed(sink)) throw e
        drop(sink)
        return false
    }
}

/** What the PC's resume request gets from the kept capture. */
enum class ResumeStep { Accept, RefuseAndRelease }

/**
 * Accept only what the kept capture can serve. Every other request is refused AND releases the capture: the PC's
 * retries would fail the same way, and the phone would stay muted and capturing until the grace ran out.
 */
fun resumeStep(blockedByNever: Boolean, kept: KeptFormat?, sampleRate: Int, channels: Int, encoderReady: Boolean): ResumeStep =
    if (encoderReady && resumeAllowed(blockedByNever, kept, sampleRate, channels)) ResumeStep.Accept else ResumeStep.RefuseAndRelease

/** The wake and Wi-Fi locks are held while any direction runs or a capture waits for the PC's retry. */
fun audioLocksNeeded(sharing: Boolean, playing: Boolean, kept: Boolean): Boolean = sharing || playing || kept

/**
 * A fresh (not resumed) request while a capture is held for a PC whose link died: only that PC replaces it. Another
 * PC is told the phone is busy, so the share the person agreed to is not ended by a request they never answered.
 */
fun freshRequestTakesHold(heldForId: String?, requesterId: String): Boolean =
    heldForId == null || (requesterId.isNotEmpty() && heldForId == requesterId)
