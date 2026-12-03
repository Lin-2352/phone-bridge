package dev.phonebridge.app.ui

/** What the lite decision looks at. */
data class LiteSignals(
    /** The manual lite switch. */
    val forced: Boolean,
    /** ActivityManager.isLowRamDevice. */
    val lowRam: Boolean,
    /** MemoryInfo.totalMem in bytes. */
    val totalMemBytes: Long,
    /** Build.VERSION.SDK_INT. */
    val sdk: Int,
    /** PowerManager.isPowerSaveMode. */
    val powerSave: Boolean,
    /** The animator duration scale; 0 means animations are off. */
    val animatorScale: Float,
    /** The frame budget tripped (FrameBudget). */
    val slowFrames: Boolean,
)

/** Why lite mode is on, in the order the checks run. */
enum class LiteReason { Forced, LowRam, SmallMemory, OldAndroid, BatterySaver, AnimationsOff, SlowFrames }

/** The first reason that turns lite on, or null when full effects are on. */
fun liteReason(s: LiteSignals): LiteReason? = when {
    s.forced -> LiteReason.Forced
    s.lowRam -> LiteReason.LowRam
    s.totalMemBytes < 3L shl 30 -> LiteReason.SmallMemory
    s.sdk < 31 -> LiteReason.OldAndroid
    s.powerSave -> LiteReason.BatterySaver
    s.animatorScale == 0f -> LiteReason.AnimationsOff
    s.slowFrames -> LiteReason.SlowFrames
    else -> null
}

/** What the Lite mode switch shows: on or off, whether it can be flipped, and its second line. */
data class LiteSwitch(val checked: Boolean, val enabled: Boolean, val supporting: String)

/**
 * The switch shows the state in effect (COMPONENTS C10.2): when something other than the switch turns Lite on
 * (battery saver, animations off, a small or old phone, slow frames) it reads on, is disabled, and says why. The
 * manual choice is kept as it was and shows again once that reason goes.
 */
fun liteSwitch(manual: Boolean, signals: LiteSignals): LiteSwitch {
    val forcedBy = liteReason(signals.copy(forced = false))
        ?: return LiteSwitch(checked = manual, enabled = true, supporting = "No blur and no idle animation")
    val why = when (forcedBy) {
        LiteReason.BatterySaver -> "On while battery saver is on"
        LiteReason.AnimationsOff -> "On while animations are off"
        LiteReason.LowRam -> "On because this phone is low on memory"
        LiteReason.SmallMemory -> "On because this phone has little memory"
        LiteReason.OldAndroid -> "On because Android is older than 12"
        LiteReason.SlowFrames -> "On because effects were slow on this phone"
        LiteReason.Forced -> "On" // not reached: forced is cleared above
    }
    return LiteSwitch(checked = true, enabled = false, supporting = why)
}

/** The line under the lite switch: the reason it is on by itself, or "Off". */
fun liteText(reason: LiteReason?): String = when (reason) {
    null -> "Off"
    LiteReason.Forced -> "On: you turned it on"
    LiteReason.LowRam -> "On: this phone is low on memory"
    LiteReason.SmallMemory -> "On: this phone has little memory"
    LiteReason.OldAndroid -> "On: Android is older than 12"
    LiteReason.BatterySaver -> "On: battery saver"
    LiteReason.AnimationsOff -> "On: animations are off"
    LiteReason.SlowFrames -> "On: effects were slow on this phone"
}
