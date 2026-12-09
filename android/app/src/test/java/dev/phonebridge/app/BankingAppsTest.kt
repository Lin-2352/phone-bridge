package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** "Make way for banking apps": what Relay can switch off itself, and what only the person can. */
class BankingAppsTest {
    @Test
    fun names_everything_relay_has_on_that_banks_object_to() {
        assertEquals(
            listOf("$APP_NAME control", "Keep Control on between sessions", "Volume keys in every app", "Send copies right away"),
            relayThingsOn(control = true, keepControl = true, volumeKeys = true, copiesRightAway = true),
        )
        assertEquals(emptyList<String>(), relayThingsOn(false, false, false, false))
    }

    @Test
    fun says_what_only_you_can_switch_off() {
        assertEquals(
            listOf("USB debugging", "Developer options", "Display over other apps for $APP_NAME"),
            phoneThingsOn(usbDebugging = true, developerOptions = true, overlay = true),
        )
        assertEquals(emptyList<String>(), phoneThingsOn(false, false, false))
    }

    @Test
    fun the_row_never_promises_a_bank_will_open() {
        for (relay in listOf(emptyList(), listOf("$APP_NAME control"))) {
            for (phone in listOf(emptyList(), listOf("USB debugging"))) {
                val line = bankingLine(relay, phone)
                assertTrue(line, "will open" !in line)
            }
        }
        assertEquals("Nothing of $APP_NAME's is on that banking apps usually object to", bankingLine(emptyList(), emptyList()))
        assertEquals(
            "On now: $APP_NAME control. Tap to switch it off. Only you can switch off: USB debugging",
            bankingLine(listOf("$APP_NAME control"), listOf("USB debugging")),
        )
        assertEquals(
            "On now: $APP_NAME control, Send copies right away. Tap to switch them off",
            bankingLine(listOf("$APP_NAME control", "Send copies right away"), emptyList()),
        )
        assertEquals(
            "Nothing of $APP_NAME's is on that banking apps usually object to. Only you can switch off: USB debugging",
            bankingLine(emptyList(), listOf("USB debugging")),
        )
    }

    /** The switch it turns off on the same page must say so at once. */
    @Test
    fun the_switch_beside_the_row_follows_it() {
        val src = listOf("src/main/java", "app/src/main/java").map { java.io.File(it, "dev/phonebridge/app/ui/settings/SettingsTab.kt") }
            .first { it.isFile }.readText()
        assertTrue("BankingAppsRow(onSwitchedOff = { touchPush = false })" in src)
        assertTrue("onSwitchedOff()" in src)
    }
}
