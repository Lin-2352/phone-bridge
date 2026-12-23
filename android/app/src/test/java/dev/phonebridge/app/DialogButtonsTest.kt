package dev.phonebridge.app

import dev.phonebridge.app.devices.Allow
import dev.phonebridge.app.ui.settings.PermissionChoice
import dev.phonebridge.app.ui.settings.permissionAfterTap
import dev.phonebridge.app.ui.settings.permissionChoices
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** COMPONENTS C2.3 and C2.6: which buttons a dialog draws, and that its content scrolls. */
class DialogButtonsTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
    private fun src(path: String) = File(root, "dev/phonebridge/app/$path").readText().replace("\r\n", "\n")

    @Test fun a_blank_label_draws_no_button() {
        assertEquals(DialogButtons(filled = null, text = "Cancel"), dialogButtons("", "Cancel"))
        assertEquals(DialogButtons(filled = null, text = null), dialogButtons("  ", null))
        assertEquals(DialogButtons(filled = "Done", text = null), dialogButtons("Done", ""))
        assertEquals(DialogButtons(filled = "Save", text = "Cancel"), dialogButtons("Save", "Cancel"))
    }

    @Test fun a_progress_dialog_has_no_filled_cancel() {
        // A dialog whose only action is to stop waiting: "Cancel" is a text button, never the filled main action.
        assertEquals(DialogButtons(filled = null, text = "Cancel"), dialogButtons(null, "Cancel"))
        // The pairing progress dialog goes through the rule: no RelayDialog anywhere passes "Cancel" as its main action.
        val sources = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        assertTrue(sources.isNotEmpty())
        val hits = sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line -> if (Regex("""confirmText\s*=\s*"Cancel"""").containsMatchIn(line)) "${f.name}:${i + 1}" else null }
        }
        assertEquals("a filled Cancel", emptyList<String>(), hits)
        val main = src("MainActivity.kt")
        val progress = main.substring(main.indexOf("private fun PairingProgress("))
        assertTrue("the progress dialog's Cancel still cancels", Regex("""onDismiss\s*=\s*\{\s*PairingFlow\.cancel\(\)""").containsMatchIn(progress))
    }

    /** C2.6: content longer than the window scrolls inside the dialog (the per-PC permissions list could not). */
    @Test fun dialog_content_scrolls() {
        val ui = src("Ui.kt")
        val body = ui.substring(ui.indexOf("fun RelayDialog("), ui.indexOf("fun ConsentDialog("))
        assertTrue("RelayDialog's content does not scroll", "verticalScroll(" in body)
        // No Settings dialog draws a button with an empty label (one had a blank dismiss).
        val settings = listOf("PcPages", "PhonePages", "SharePages", "NotifyBlockRow").joinToString("\n") { src("ui/settings/$it.kt") }
        assertTrue("blank button label", !Regex("""(confirm|dismiss|extra)Text\s*=\s*""""").containsMatchIn(settings))
    }

    /** The per-PC permission rows show their three answers, the one in effect chosen; a tap sets, never cycles. */
    @Test fun a_permission_row_shows_its_three_choices() {
        for (cur in Allow.entries) {
            val c = permissionChoices(cur)
            assertEquals(listOf("Ask", "Always", "Never"), c.map(PermissionChoice::label))
            assertEquals(listOf(Allow.Ask, Allow.Always, Allow.Never), c.map(PermissionChoice::allow))
            assertEquals(listOf(cur), c.filter(PermissionChoice::selected).map(PermissionChoice::allow))
        }
        assertEquals(Allow.Never, permissionAfterTap(Allow.Ask, Allow.Never))
        assertEquals(Allow.Ask, permissionAfterTap(Allow.Always, Allow.Ask))
        assertEquals("tapping the chosen one changes nothing", null, permissionAfterTap(Allow.Always, Allow.Always))
    }

    /** The paired-PC row: the name gets the room; what can be done with the PC is on its page. */
    @Test fun the_paired_pc_name_is_not_squeezed() {
        val settings = src("ui/settings/PcPages.kt")
        val start = settings.indexOf("pcs.peers.forEachIndexed")
        val end = settings.indexOf("\"Pair a new PC\"")
        assertTrue("paired PC rows found", start in 0 until end)
        val row = settings.substring(start, end)
        assertTrue("trailing buttons squeeze the name", "Button(" !in row)
        assertTrue("the row leads to the PC's page", "onPc(p.id)" in row)
        assertTrue("the name is one line, cut with an ellipsis", "titleMaxLines = 1" in row)
    }
}
