package dev.phonebridge.app.security

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * THREAT_MODEL and DECISIONS promise that confirming a pairing asks for the unlock gate ([Guarded.ConfirmPairing]).
 * The gate is off in debug builds, so no prompt can be driven here: this reads the wiring of the phone's
 * "Yes, it matches" button instead. (The debug-only test hook that confirms from an intent is not that button.)
 */
class PairingGateTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }

    @Test fun confirming_a_pairing_asks_for_the_unlock() {
        val lines = File(root, "dev/phonebridge/app/MainActivity.kt").readLines()
        val button = lines.indexOfFirst { it.contains("confirmText = \"Yes, it matches\"") }
        assertTrue("the code comparison's \"Yes, it matches\" button", button >= 0)
        // The next code line after the label (comments skipped).
        val onConfirm = lines.drop(button + 1).map { it.trimStart() }.filterNot { it.startsWith("//") }.take(1)
            .firstOrNull { it.startsWith("onConfirm =") }
        assertTrue("its onConfirm follows the label", onConfirm != null)
        assertTrue("\"Yes, it matches\" goes through the unlock: $onConfirm", onConfirm!!.contains("gated(Guarded.ConfirmPairing"))
    }
}
