package dev.phonebridge.app.ui

/** How a floating bar is drawn: over a blurred copy of what is under it, on painted frost, or as an opaque panel. */
enum class BlurMode { Blur, Scrim, Opaque }

/**
 * Blur needs Android 12 (API 31), not lite mode, and a phone that is quick enough for it. Reduced transparency and
 * high contrast always draw opaque panels, on every API level.
 */
fun blurMode(sdk: Int, modes: Modes): BlurMode = when {
    modes.reducedTransparency || modes.highContrast -> BlurMode.Opaque
    modes.lite || modes.blurSlow || sdk < 31 -> BlurMode.Scrim
    else -> BlurMode.Blur
}

/** Frames further apart than this are not one movement: a still screen redraws now and then, from a cold start. */
private const val IN_MOTION_NS = 100_000_000L

/**
 * Watches the frames of a screen in motion while a bar is blurred. It trips once more than `overRatio` of the last
 * `window` of them missed their own deadline; one slow frame never trips it, and frames on a resting screen are not
 * counted. When it trips, the app draws its bars without the blur.
 */
class FrameBudget(private val window: Int = 120, private val overRatio: Float = 0.25f) {
    private val recent = BooleanArray(window)
    private var next = 0
    private var filled = 0
    private var slow = 0
    private var lastAt = -IN_MOTION_NS - 1

    /** Records the frame for the refresh at [atNs], which took [tookNs] of the [allowedNs] it had; true when the budget is over. */
    fun onFrame(atNs: Long, tookNs: Long, allowedNs: Long): Boolean {
        val alone = atNs - lastAt > IN_MOTION_NS
        lastAt = atNs
        if (alone) return false
        val isSlow = tookNs > allowedNs
        if (filled == window) {
            if (recent[next]) slow--
        } else {
            filled++
        }
        recent[next] = isSlow
        if (isSlow) slow++
        next = (next + 1) % window
        return filled == window && slow > window * overRatio
    }
}
