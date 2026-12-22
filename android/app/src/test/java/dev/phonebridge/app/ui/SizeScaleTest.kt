package dev.phonebridge.app.ui

import dev.phonebridge.app.Radius
import dev.phonebridge.app.Spacing
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

/** One size scale: gaps and corners are named from `design/tokens.toml`, never typed as a number. */
class SizeScaleTest {
    @Test fun the_names_are_the_tokens() {
        assertEquals(Tokens.Space, listOf(Spacing.xs, Spacing.sm, Spacing.md, Spacing.lg, Spacing.xl, Spacing.xxl))
        assertEquals(
            listOf(Tokens.Radius[2], Tokens.Shape.Card, Tokens.Radius[3], Tokens.Shape.Sheet),
            listOf(Radius.chip, Radius.card, Radius.banner, Radius.hero),
        )
    }

    /** Off the scale when this test was written, and approved in the pictures. Take one out when it goes; add none. */
    private val known = mapOf(
        "Blocks.kt" to listOf(72),
        "CombinedHome.kt" to listOf(2, 6, 6, 8, 10, 14, 14),
        "HomeTab.kt" to listOf(2, 14, 20),
        "LinkIndicator.kt" to listOf(6, 14),
        "Quick.kt" to listOf(14, 20, 32, 72),
        "RelayWidget.kt" to listOf(6),
        "TouchpadPad.kt" to listOf(6),
    )

    @Test fun no_new_gap_or_corner_is_typed_as_a_number() {
        val call = Regex("""\b(padding|spacedBy|PaddingValues|RoundedCornerShape|pane|glass|frostRim)\(""")
        val number = Regex("""(?<![\w.])(\d+)\.dp\b""")
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val found = root.walkTopDown().filter { it.extension == "kt" && it.name != "Tokens.kt" }.map { f ->
            val text = f.readText()
            var end = 0
            f.name to call.findAll(text).filter { it.range.last >= end }.flatMap { m ->
                var depth = 0
                end = (m.range.last until text.length).first { i ->
                    if (text[i] == '(') depth++ else if (text[i] == ')') depth--
                    depth == 0
                }
                number.findAll(text.substring(m.range.last, end)).map { it.groupValues[1].toInt() }.filter { it != 0 }.toList()
            }.toList()
        }.groupBy({ it.first }, { it.second }).mapValues { it.value.flatten().sorted() }.filterValues { it.isNotEmpty() }
        assertEquals(known, found.toSortedMap())
    }
}
