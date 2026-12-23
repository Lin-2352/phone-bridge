package dev.phonebridge.app.ui

/** What the user and the system have asked for. */
data class Modes(
    val reducedTransparency: Boolean = false,
    val reducedMotion: Boolean = false,
    /** Relay's own lite mode: no effects at all. */
    val lite: Boolean = false,
    val highContrast: Boolean = false,
    /** This phone missed too many frames with the blur on: the bars go without it, and movement stays. */
    val blurSlow: Boolean = false,
)

/** Reduced motion from Android's animation duration scale (`Settings.Global.ANIMATOR_DURATION_SCALE`): 0 is animations off. */
fun reducedMotionFrom(animatorScale: Float): Boolean = animatorScale == 0f

/** The spring to animate with, or null to cut: reduced motion replaces travel with a short cross-fade. */
fun springOrCut(s: TokenSpring, modes: Modes): TokenSpring? = if (modes.reducedMotion) null else s
