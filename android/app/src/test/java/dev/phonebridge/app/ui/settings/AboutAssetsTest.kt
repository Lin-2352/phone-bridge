package dev.phonebridge.app.ui.settings

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AboutAssetsTest {
    private fun root(path: String) = listOf("", "app/", "../", "../../").map { File(it + path) }.first { it.exists() }
    private val assets get() = root("src/main/assets")

    @Test fun every_about_text_is_in_the_app() {
        AboutText.entries.forEach { assertTrue(it.asset, File(assets, it.asset).readText().isNotBlank()) }
    }

    /** gen-notice.py writes the list; the copy the app shows must not fall behind it. */
    @Test fun the_licences_are_the_generated_list() {
        val listed = root("docs/THIRD_PARTY_RUST.md").readLines().filter { it.startsWith("| ") && !it.startsWith("| Crate") }
            .map { row -> row.trim('|').split('|').map(String::trim).let { "${it[0]} ${it[1]}: ${it[2]}" } }
        val shown = File(assets, "licences.txt").readLines().toSet()
        assertEquals(emptyList<String>(), listed.filterNot { it in shown })
    }
}
