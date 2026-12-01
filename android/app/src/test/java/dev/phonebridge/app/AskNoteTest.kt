package dev.phonebridge.app

import dev.phonebridge.app.devices.ConsentKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** e7: one notification per question, so a second PC's question of the same kind never replaces the first. */
class AskNoteTest {
    @Test fun each_request_gets_its_own_notification() {
        assertNotEquals(askNoteId(ConsentKind.Screen, 7u), askNoteId(ConsentKind.Screen, 8u))
        assertNotEquals("the same request id of another kind", askNoteId(ConsentKind.Screen, 7u), askNoteId(ConsentKind.Camera, 7u))
        assertEquals("the same request finds its notification again", askNoteId(ConsentKind.Audio, 42u), askNoteId(ConsentKind.Audio, 42u))
    }

    @Test fun question_ids_never_meet_the_fixed_or_reused_ids() {
        for (kind in ConsentKind.entries) {
            for (req in listOf(0uL, 1uL, 39uL, 99_999uL, 100_000uL, ULong.MAX_VALUE)) {
                val id = askNoteId(kind, req)
                assertTrue("$kind $req -> $id", id > 139)
                assertTrue(isAskNoteId(id))
            }
        }
        // Every other id the app posts: fixed ones (1 to 16), events (100 to 139), notifyInfo (200 to 249), the
        // notification-access notice (260) and send retries (300 to 319).
        for (fixed in (1..16) + (100..139) + (200..249) + 260 + (300..319)) assertFalse("$fixed", isAskNoteId(fixed))
    }

    @Test fun each_button_of_each_question_has_its_own_pending_intent() {
        val a = askNoteId(ConsentKind.Control, 1u)
        val b = askNoteId(ConsentKind.Control, 2u)
        val codes = listOf(a, b).flatMap { n -> (0..3).map { askPendingCode(n, it) } }
        assertEquals(codes.size, codes.toSet().size)
    }
}
