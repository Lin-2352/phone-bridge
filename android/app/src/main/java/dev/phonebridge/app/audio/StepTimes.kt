package dev.phonebridge.app.audio

/**
 * The slowest level step and the slowest hand-over to Relay's library in the share's last log window, in
 * microseconds. Written and read on the capture thread only; logging, no behaviour.
 */
class StepTimes {
    enum class Step { LEVEL, SEND }

    private val max = LongArray(Step.entries.size)

    fun note(step: Step, us: Long) {
        if (us > max[step.ordinal]) max[step.ordinal] = us
    }

    /** The window's line, and a fresh window. */
    fun take(): String {
        val line = "level_max_us=${max[Step.LEVEL.ordinal]} send_max_us=${max[Step.SEND.ordinal]}"
        max.fill(0)
        return line
    }
}
