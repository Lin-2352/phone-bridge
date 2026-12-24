package dev.phonebridge.app.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** M4.3: the rule the motion tokens come with. */
class TokenRulesTest {
    @Test fun reduced_motion_cuts_springs() {
        val s = Tokens.Springs.Standard
        assertNull(springOrCut(s, Modes(reducedMotion = true)))
        assertEquals(s, springOrCut(s, Modes()))
    }

    /** Owner, 2026-12-24: boxy and round mixed. A pane's corner comes from [paneCorner], never the squarer one alone. */
    @Test fun every_pane_has_the_looks_corner() {
        val root = listOf("src/main/java", "app/src/main/java").map { java.io.File(it) }.first { it.isDirectory }
        val squarer = root.walkTopDown().filter { it.extension == "kt" }.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line -> "${f.name}:${i + 1}".takeIf { "pane(Radius.card)" in line } }
        }.toList()
        assertEquals("panes with a corner of their own", emptyList<String>(), squarer)
    }

    @Test fun effects_springs_never_overshoot() {
        assertEquals(true, Tokens.Springs.Effects.dampingRatio >= 1f)
    }
}
