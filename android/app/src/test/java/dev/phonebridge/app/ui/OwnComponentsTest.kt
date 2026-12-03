package dev.phonebridge.app.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * COMPONENTS C1.3: every popup on the phone is Relay's own. The stock Material parts may be called only inside
 * the Relay wrapper that restyles them, so an old-style bar or menu cannot come back by accident.
 */
class OwnComponentsTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }

    private val sources: List<File> by lazy {
        root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList().also { assertTrue("no Kotlin sources under $root", it.isNotEmpty()) }
    }

    /** Files (name and line) that call [name]( directly, not as part of a longer name such as RelaySnackbarHost(. */
    private fun callsOf(name: String): List<Pair<File, Int>> {
        val call = Regex("(?<![A-Za-z0-9_])$name\\(")
        return sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                val code = line.substringBefore("//")
                if (call.containsMatchIn(code)) f to i + 1 else null
            }
        }
    }

    private fun onlyInside(name: String, wrapper: String) {
        val calls = callsOf(name)
        assertTrue("$wrapper must itself call $name(", calls.any { it.first.name == wrapper })
        val outside = calls.filter { it.first.name != wrapper }.map { (f, line) -> "${f.path}:$line" }
        assertEquals("stock $name( outside $wrapper", emptyList<String>(), outside)
    }

    @Test fun no_stock_snackbar_host_outside_the_relay_one() = onlyInside("SnackbarHost", "RelaySnackbar.kt")

    @Test fun no_stock_dropdown_menu_outside_the_relay_one() = onlyInside("DropdownMenu", "RelayMenu.kt")
}
