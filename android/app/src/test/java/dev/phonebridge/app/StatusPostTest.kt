package dev.phonebridge.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Part 6, issue 4: the status notification must not keep coming back. */
class StatusPostTest {
    @Test fun the_same_text_is_not_posted_again() {
        assertFalse(statusPostNeeded("Connected to DESK", "Connected to DESK", dismissed = false, forced = false))
        assertTrue(statusPostNeeded("Connected to DESK", "DESK is away", dismissed = false, forced = false))
        assertTrue(statusPostNeeded(null, "Paired with DESK", dismissed = false, forced = false))
    }

    @Test fun a_swipe_holds_until_the_service_or_a_share_needs_it() {
        assertFalse(statusPostNeeded("Connected to DESK", "DESK is away", dismissed = true, forced = false))
        assertTrue(statusPostNeeded("Connected to DESK", "DESK is away", dismissed = true, forced = true))
    }

    /** Audit d6: "X is controlling this phone" is shown even after a swipe: nothing else on the phone says so. */
    @Test fun a_controller_is_shown_even_after_a_swipe() {
        assertTrue(statusPostNeeded("Connected to DESK", "DESK is controlling this phone", dismissed = true, forced = false, important = true))
        assertFalse(statusPostNeeded("DESK is controlling this phone", "DESK is controlling this phone", dismissed = true, forced = false, important = true))
    }

    /** P8 item 1: after a swipe, the controller's title is posted; when control ends the ordinary title must follow. */
    @Test fun a_post_after_a_swipe_ends_the_swipe() {
        var last: String? = "Connected to DESK"
        var swiped = true
        val control = "DESK is controlling this phone"
        val posted = statusPostNeeded(last, control, swiped, forced = false, important = true)
        assertTrue(posted)
        last = control
        swiped = statusSwipedAfter(posted, swiped)
        assertTrue(statusPostNeeded(last, "Connected to DESK", swiped, forced = false))
        // Nothing posted: the swipe still holds.
        assertTrue(statusSwipedAfter(posted = false, swiped = true))
        assertFalse(statusSwipedAfter(posted = false, swiped = false))
    }

    /** P8 item 3: every share notice goes with the service; the end notice that says what happened stays. */
    @Test fun every_share_notice_is_cleared() {
        for (id in listOf(SCREEN_SHARE_ID, CAMERA_SHARE_ID, AUDIO_SHARE_ID, AUDIO_PLAY_ID)) {
            assertTrue("share notice $id", id in SHARE_NOTICE_IDS)
        }
        // A killed Relay must not leave "Sending…" or "Receiving…" behind.
        for (id in listOf(PROGRESS_IN_ID, PROGRESS_OUT_ID)) assertTrue("progress notice $id", id in SHARE_NOTICE_IDS)
        assertFalse(AUDIO_NOTICE_ID in SHARE_NOTICE_IDS)
        assertFalse(STOPPED_ID in SHARE_NOTICE_IDS)
    }

    @Test fun the_link_is_held_only_while_someone_can_see_the_phone() {
        // Ruling P1: no switch; connected means the two can reach each other while someone can look.
        assertTrue(linkWanted(screenOn = true, nodeUp = true))
        assertFalse(linkWanted(screenOn = false, nodeUp = true))
        assertFalse(linkWanted(screenOn = true, nodeUp = false))
    }
}
