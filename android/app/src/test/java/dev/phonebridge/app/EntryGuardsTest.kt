package dev.phonebridge.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** What other apps and a PC may make Relay do without the person: each entry point asks, refuses or stays off. */
class EntryGuardsTest {
    private val app = listOf(".", "app").map(::File).first { File(it, "src/main/java").isDirectory }

    private fun source(name: String) = File(app, "src/main/java/dev/phonebridge/app/$name").readText()

    @Test fun the_exported_main_activity_reads_no_test_hooks() {
        val main = source("MainActivity.kt")
        for (extra in listOf("audio_test_tone", "audio_encoder", "audio_net_boost", "pair_code", "confirm", "send_text")) {
            assertFalse("MainActivity reads $extra", "\"$extra\"" in main)
        }
    }

    @Test fun the_test_hooks_are_a_debug_receiver_only_adb_can_reach() {
        val manifest = File(app, "src/debug/AndroidManifest.xml").readText()
        val tag = Regex("""<receiver\s[^>]*android:name="\.TestHookReceiver"[^>]*>""").find(manifest)?.value.orEmpty()
        assertTrue("declared and exported", """android:exported="true"""" in tag)
        assertTrue("only a sender holding DUMP", """android:permission="android.permission.DUMP"""" in tag)
        assertTrue(File(app, "src/debug/java/dev/phonebridge/app/TestHookReceiver.kt").isFile)
        assertFalse("never in the shipped manifest", "TestHookReceiver" in File(app, "src/main/AndroidManifest.xml").readText())
    }

    @Test fun send_to_pc_from_a_text_selection_asks_like_a_share() {
        val src = source("ProcessText.kt")
        assertTrue("the same rule as a share", "shareNeedsConfirm(" in src && "phoneLocked(" in src)
        assertTrue("covered taps are dropped", "isObscured(ev.flags)" in src && "IgnoreObscuredTouches()" in src && "SecureWindow.apply(this)" in src)
        assertTrue("the same dialog", "RelayDialog(" in src)
    }

    @Test fun a_button_that_needs_the_unlock_is_refused_on_a_locked_phone() {
        assertEquals("Unlock your phone to use this button", actionRefusal(authRequired = true, keyguardLocked = true))
        assertEquals(null, actionRefusal(authRequired = true, keyguardLocked = false))
        assertEquals("other replies keep working on a locked phone", null, actionRefusal(authRequired = false, keyguardLocked = true))
        val src = source("NotifyListener.kt")
        assertTrue("the snapshot carries the flag", "isAuthenticationRequired" in src)
        val button = src.substringAfter("PbNotifyActionKind.BUTTON ->").substringBefore("PbNotifyActionKind.REPLY ->")
        val reply = src.substringAfter("PbNotifyActionKind.REPLY ->").substringBefore("PbNotifyActionKind.OPEN ->")
        assertTrue("a button goes through the check", "usable(svc, note, index)" in button)
        assertTrue("a reply goes through the check", "usable(svc, note, index)" in reply)
    }

    @Test fun the_clipboard_tile_never_sends_private_content_while_that_switch_is_off() {
        assertEquals("Not sent: Passwords and codes is off", clipTileRefusal(sensitive = true, sendSensitive = false))
        assertEquals(null, clipTileRefusal(sensitive = true, sendSensitive = true))
        assertEquals(null, clipTileRefusal(sensitive = false, sendSensitive = false))
        assertTrue("the tile asks", "clipTileRefusal(sensitive, " in source("SendClip.kt").substringAfter("class SendClipboardActivity"))
    }

    @Test fun disconnect_everything_cancels_the_recovery_job() {
        val body = source("Disconnect.kt").substringAfter("fun disconnectEverything").substringBefore("\n}\n")
        assertTrue("cancelled at once", "cancelRecovery(ctx)" in body.substringBefore("launch"))
        // A service that was not running is created by the stop request, and its onCreate schedules the job again.
        val stop = source("PbService.kt").substringAfter("if (intent?.action == ACTION_STOP) {").substringBefore("}")
        assertTrue("cancelled by the stop itself", "cancelRecovery(this)" in stop)
    }

    @Test fun screenshots_are_not_watched_while_relay_is_off() {
        assertFalse(screenshotWatchWanted(enabled = false, switchOn = true, access = true))
        assertTrue(screenshotWatchWanted(enabled = true, switchOn = true, access = true))
        assertFalse(screenshotWatchWanted(enabled = true, switchOn = false, access = true))
        assertFalse(screenshotWatchWanted(enabled = true, switchOn = true, access = false))
    }

    @Test fun a_media_store_uri_is_always_asked_about() {
        assertTrue(isMediaAuthority("media"))
        assertTrue("another user's copy of it", isMediaAuthority("0@media"))
        assertFalse(isMediaAuthority("com.example.media"))
        assertFalse(isMediaAuthority("com.android.providers.media.documents"))
        assertFalse(isMediaAuthority(null))
        assertTrue(
            "the share asks whatever the switch says",
            Regex("""uris\.any \{ isMediaAuthority\(it\.authority\) \}""").containsMatchIn(source("EntryPoints.kt")),
        )
    }
}
