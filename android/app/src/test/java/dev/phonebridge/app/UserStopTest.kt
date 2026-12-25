package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
@ConscryptMode(ConscryptMode.Mode.OFF)
class UserStopTest {
    private val byUser = ExitRecord(timestamp = 100, byUserRequest = true)

    @Test fun firstRunOnlyRemembersWhereHistoryStarts() {
        val v = userStopVerdict(0, listOf(byUser))
        assertFalse(v.stopped)
        assertEquals(100L, v.newSeen)
    }

    @Test fun newUserStopIsHonoured() {
        val v = userStopVerdict(50, listOf(byUser))
        assertTrue(v.stopped)
        assertEquals(100L, v.newSeen)
    }

    @Test fun oldStopAlreadySeenIsIgnored() {
        assertFalse(userStopVerdict(100, listOf(byUser)).stopped)
    }

    @Test fun otherExitReasonsAreIgnored() {
        assertFalse(userStopVerdict(50, listOf(ExitRecord(100, false))).stopped)
    }

    @Test fun noHistoryChangesNothing() {
        val v = userStopVerdict(70, emptyList())
        assertFalse(v.stopped)
        assertEquals(70L, v.newSeen)
    }

    /** A fresh install has no exit records: the first Stop after it must still be newer than the mark. */
    @Test fun the_first_stop_on_a_fresh_install_is_honoured() {
        val ctx = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        honourUserStop(ctx)
        val mark = Prefs(ctx).lastExitSeen
        assertTrue("mark $mark", mark > 0)
        assertTrue(userStopVerdict(mark, listOf(ExitRecord(mark + 1, byUserRequest = true))).stopped)
    }

    @Test fun startingConsumesTheRecordSoItIsNotReadAsNew() {
        // User stopped it (ts 100); later the user turns it on again: that stop is now history.
        val consumed = userStopVerdict(50, listOf(byUser)).newSeen
        assertFalse(userStopVerdict(consumed, listOf(byUser)).stopped)
    }
}
