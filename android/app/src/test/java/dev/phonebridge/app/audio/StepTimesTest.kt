package dev.phonebridge.app.audio

import org.junit.Assert.assertEquals
import org.junit.Test

/** The share's 10 s log line names the slowest level and send step, so a stall can be placed. */
class StepTimesTest {
    @Test fun the_largest_time_of_each_step_is_reported_once() {
        val t = StepTimes()
        t.note(StepTimes.Step.LEVEL, 40)
        t.note(StepTimes.Step.LEVEL, 900)
        t.note(StepTimes.Step.SEND, 51_000)
        assertEquals("level_max_us=900 send_max_us=51000", t.take())
        assertEquals("level_max_us=0 send_max_us=0", t.take())
    }
}
