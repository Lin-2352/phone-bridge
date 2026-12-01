package dev.phonebridge.app.devices

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * G2-G4: the all-PCs switches in Settings ("Let my PC control this phone", "Show my screen on my PC without asking",
 * "Share this phone's audio without asking") read the truth of every paired PC and write it for every paired PC.
 */
class AllPcsSwitchTest {
    private val a = "a".repeat(64)
    private val b = "b".repeat(64)
    private val c = "c".repeat(64)

    private fun always(all: Map<String, Any?>, kind: ConsentKind): Set<String> =
        (all[allowListKey(kind)] as? Set<*>)?.filterIsInstance<String>()?.toSet().orEmpty()

    @Test
    fun on_only_when_every_paired_pc_is_always() {
        for (kind in ALL_PCS_KINDS) {
            val one = mapOf<String, Any?>(allowListKey(kind) to setOf(a))
            assertFalse("$kind: one of two PCs is Always", allPcsOn(one, kind, listOf(a, b)))
            val both = mapOf<String, Any?>(allowListKey(kind) to setOf(a, b))
            assertTrue("$kind: both are Always", allPcsOn(both, kind, listOf(a, b)))
            val gone = mapOf<String, Any?>(allowListKey(kind) to setOf(c))
            assertFalse("$kind: only a PC that is no longer paired is listed", allPcsOn(gone, kind, listOf(a)))
            // No PC paired: an empty list must not read On by itself; only the switch turned on then does.
            assertFalse("$kind: nothing paired, never turned on", allPcsOn(emptyMap(), kind, emptyList()))
            assertTrue("$kind: nothing paired, turned on", allPcsOn(mapOf(pendingKey(kind)!! to true), kind, emptyList()))
            assertFalse("$kind: the flag says nothing once PCs are paired", allPcsOn(mapOf(pendingKey(kind)!! to true), kind, listOf(a)))
        }
    }

    @Test
    fun off_clears_every_paired_pc_even_while_relay_is_off() {
        // Relay is off: the node gives no PC list, the one stored when it last ran stands in.
        val paired = pairedNowOrStored(live = null, stored = setOf(a, b))
        assertEquals(listOf(a, b).toSet(), paired.toSet())
        assertEquals("the node's own list wins while it runs", listOf(c), pairedNowOrStored(live = listOf(c), stored = setOf(a, b)))
        for (kind in ALL_PCS_KINDS) {
            val before = mapOf<String, Any?>(allowListKey(kind) to setOf(a, b), pendingKey(kind)!! to true)
            val after = withAllPcs(before, kind, paired, on = false)
            assertEquals("$kind", emptySet<String>(), always(after, kind))
            assertFalse("$kind reads Off", allPcsOn(after, kind, paired))
            assertNotOn("$kind: the pending flag is off too", after[pendingKey(kind)!!])
        }
    }

    @Test
    fun turning_a_switch_on_sets_every_paired_pc_to_always() {
        val before = mapOf<String, Any?>("$b/never_screen" to true, askedKey(a, ConsentKind.Screen) to true)
        val after = withAllPcs(before, ConsentKind.Screen, listOf(a, b), on = true)
        assertEquals(setOf(a, b), always(after, ConsentKind.Screen))
        assertTrue(allPcsOn(after, ConsentKind.Screen, listOf(a, b)))
        assertNull("an earlier Never for this kind goes", after["$b/never_screen"])
        assertNull("an earlier explicit Ask goes", after[askedKey(a, ConsentKind.Screen)])
    }

    @Test
    fun an_explicit_ask_is_never_healed_back() {
        // Both PCs were Always (the switch read On); the person sets PC a back to "Ask each time" in its permissions.
        val on = mapOf<String, Any?>(allowListKey(ConsentKind.Audio) to setOf(a), "audio_skip_confirm_phone_to_pc" to true)
        val asked = withPcAnswer(on, a, ConsentKind.Audio, Allow.Ask)
        assertEquals(true, asked[askedKey(a, ConsentKind.Audio)])
        assertEquals(emptySet<String>(), always(asked, ConsentKind.Audio))
        // The next service start must not grant it again: nothing is left that a start could fold into it.
        val start = prunedAnswers(asked, listOf(a))
        assertEquals(emptySet<String>(), always(start, ConsentKind.Audio))
        assertNotOn("the switch's flag", start[pendingKey(ConsentKind.Audio)!!])
        // Choosing Always again clears the mark.
        val again = withPcAnswer(asked, a, ConsentKind.Audio, Allow.Always)
        assertNull(again[askedKey(a, ConsentKind.Audio)])
        assertEquals(setOf(a), always(again, ConsentKind.Audio))
    }

    @Test
    fun a_new_pc_starts_at_ask_unless_the_switch_was_set_before_any_pc() {
        val c0 = ConsentKind.Control
        // Ruling P12: Always for the one PC paired before is that PC's own answer; the next PC paired must not
        // inherit it (it would be let in without a question the person ever answered for it).
        val onForAll = mapOf<String, Any?>(allowListKey(c0) to setOf(a))
        val paired = withNewPcs(onForAll, pairedBefore = listOf(a), pairedAfter = listOf(a, b))
        assertEquals(setOf(a), always(paired, c0))
        assertFalse(allPcsOn(paired, c0, listOf(a, b)))
        // Off for one of the PCs before: the new PC starts at "Ask each time".
        val mixed = mapOf<String, Any?>(allowListKey(c0) to setOf(a))
        assertEquals(setOf(a), always(withNewPcs(mixed, listOf(a, c), listOf(a, c, b)), c0))
        // Turned on before any PC was paired: the first PC follows it, and the pending flag is used up.
        val pending = mapOf<String, Any?>(pendingKey(c0)!! to true)
        val first = withNewPcs(pending, emptyList(), listOf(a))
        assertEquals(setOf(a), always(first, c0))
        assertNotOn("used up: the next start must not fold it into every PC", first[pendingKey(c0)!!])
        // Never turned on: nothing is granted.
        assertEquals(emptySet<String>(), always(withNewPcs(emptyMap(), emptyList(), listOf(a)), ConsentKind.Audio))
        // Camera has no all-PCs switch: a new PC always starts at Ask for it.
        val cam = mapOf<String, Any?>(allowListKey(ConsentKind.Camera) to setOf(a))
        assertEquals(setOf(a), always(withNewPcs(cam, listOf(a), listOf(a, b)), ConsentKind.Camera))
    }

    /**
     * Fix round 1, C1: no path gives a PC audio (or control, or screen) Always without that PC's own answer; the only
     * exception (P12) is a switch turned on while no PC was paired, which the first PC paired follows.
     */
    @Test
    fun always_is_never_given_to_a_pc_that_did_not_answer() {
        val s0 = mapOf<String, Any?>("pcs_migrated" to true)
        for (kind in ALL_PCS_KINDS) {
            // Trigger A: A paired, switch On, B paired (Ask), A removed, Relay restarted.
            val s1 = withAllPcs(s0, kind, listOf(a), on = true)
            val s2 = withNewPcs(s1, listOf(a), listOf(a, b))
            val s3 = afterRemoval(s2, listOf(b))
            val s4 = prunedAnswers(s3, listOf(b))
            assertEquals("$kind A", emptySet<String>(), always(s4, kind))
            assertNotOn("$kind A: no flag left that a start could fold into B", s4[pendingKey(kind)!!])
            // Trigger B: A paired, switch On, A removed (or reset), Relay restarted, a new PC paired.
            val t1 = withAllPcs(s0, kind, listOf(a), on = true)
            val t2 = prunedAnswers(afterRemoval(t1, emptyList()), emptyList())
            val t3 = withNewPcs(t2, emptyList(), listOf(c))
            assertEquals("$kind B", emptySet<String>(), always(t3, kind))
            // An older version's flag, still set while PCs are paired, is dropped at the start, never folded later.
            val legacy = prunedAnswers(mapOf(pendingKey(kind)!! to true, allowListKey(kind) to setOf(a)), listOf(a))
            assertNotOn("$kind legacy", legacy[pendingKey(kind)!!])
            // P12's exception survives a start with no PC, and is used up by the first pairing (audio too).
            val pending = prunedAnswers(withAllPcs(s0, kind, emptyList(), on = true), emptyList())
            assertEquals("$kind pending kept", true, pending[pendingKey(kind)!!])
            val first = withNewPcs(pending, emptyList(), listOf(a))
            assertEquals("$kind first PC follows", setOf(a), always(first, kind))
            assertNotOn("$kind used up", first[pendingKey(kind)!!])
        }
    }

    /** Fix round 1, I1: Off only removes access. With no known PC list (a just-updated phone) it clears the whole list. */
    @Test
    fun off_with_no_known_pc_list_clears_the_whole_list() {
        for (kind in ALL_PCS_KINDS) {
            val after = withAllPcs(mapOf(allowListKey(kind) to setOf(a, b)), kind, paired = emptyList(), on = false)
            assertEquals("$kind", emptySet<String>(), always(after, kind))
        }
    }

    /** Fix round 1, minor 2: some PCs Always is its own state, so the switch's line does not say "asks you first". */
    @Test
    fun some_pcs_allowed_is_its_own_state() {
        for (kind in ALL_PCS_KINDS) {
            assertEquals(AllPcsState.Some, allPcsState(mapOf(allowListKey(kind) to setOf(a)), kind, listOf(a, b)))
            assertEquals(AllPcsState.All, allPcsState(mapOf(allowListKey(kind) to setOf(a, b)), kind, listOf(a, b)))
            assertEquals(AllPcsState.None, allPcsState(mapOf(allowListKey(kind) to setOf(c)), kind, listOf(a, b)))
            assertEquals(AllPcsState.None, allPcsState(emptyMap(), kind, emptyList()))
            assertEquals(AllPcsState.All, allPcsState(mapOf(pendingKey(kind)!! to true), kind, emptyList()))
        }
        assertEquals("Some PCs are allowed without asking. See each PC's permissions", SOME_PCS_ALLOWED)
    }

    private fun assertNotOn(why: String, v: Any?) = assertTrue("$why (was $v)", v != true)
}
