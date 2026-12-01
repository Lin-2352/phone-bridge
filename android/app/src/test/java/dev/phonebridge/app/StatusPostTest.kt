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

    @Test fun the_link_is_held_only_while_someone_can_see_the_phone() {
        assertTrue(linkWanted(screenOn = true, stayConnected = true, nodeUp = true))
        assertFalse(linkWanted(screenOn = false, stayConnected = true, nodeUp = true))
        assertFalse(linkWanted(screenOn = true, stayConnected = false, nodeUp = true))
        assertFalse(linkWanted(screenOn = true, stayConnected = true, nodeUp = false))
    }
}
