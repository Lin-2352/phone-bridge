package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.TlDir
import dev.phonebridge.app.clipImageEntry
import dev.phonebridge.app.clipTextEntry
import dev.phonebridge.app.fileEntry
import dev.phonebridge.app.linkEntry
import dev.phonebridge.app.notificationEntry
import java.io.File
import java.time.ZoneId
import java.time.ZoneOffset
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class EntryActionsTest {
    private val at = 1_800_000_000_000L
    private val received = fileEntry("PC", TlDir.ToPhone, "a.pdf", 10, "content://x/1", at)
    private val oldReceived = fileEntry("PC", TlDir.ToPhone, "b.pdf", 10, "file:///x/b.pdf", at)
    private val sent = fileEntry("PC", TlDir.ToPc, "c.pdf", 10, null, at)

    @Test fun a_received_file_can_be_opened_shared_again_copied_detailed_and_deleted() {
        assertEquals(
            listOf(EntryAction.Open, EntryAction.ShareAgain, EntryAction.CopyName, EntryAction.Details, EntryAction.Delete),
            entryActions(received),
        )
        assertNull(tapHint(received))
    }

    @Test fun a_sent_file_keeps_only_name_details_and_delete() {
        assertEquals(listOf(EntryAction.CopyName, EntryAction.Details, EntryAction.Delete), entryActions(sent))
        assertEquals("Sent files are not kept here, so they cannot be reopened.", tapHint(sent))
    }

    @Test fun a_file_with_an_old_style_uri_says_why() {
        assertEquals(listOf(EntryAction.CopyName, EntryAction.Details, EntryAction.Delete), entryActions(oldReceived))
        assertTrue(tapHint(oldReceived)!!.contains("cannot be reopened"))
    }

    /** A file whose save failed is kept in the app's private folder, which no Files app shows (Part 12, B5). */
    @Test fun a_file_whose_save_failed_does_not_send_people_to_the_files_app() {
        val kept = fileEntry("PC", TlDir.ToPhone, "d.pdf", 10, "file:///data/user/0/dev.phonebridge.app/files/incoming/d.pdf", at)
        val why = tapHint(kept)!!
        assertTrue(why, why.contains("Saving this file failed"))
        assertTrue(why, why.contains("tries again"))
        assertTrue(why, !why.contains("Files app"))
    }

    @Test fun text_links_pictures_and_notifications_keep_no_content_so_only_details_and_delete() {
        val kept = listOf(
            clipTextEntry("PC", "hello", at = at) to "text",
            linkEntry("PC", "https://x.y", at = at) to "link",
            clipImageEntry("PC", TlDir.ToPc, 100, 2 to 2, at) to "picture",
            notificationEntry("PC", "Mail", at) to "notification",
        )
        for ((e, what) in kept) {
            assertEquals(listOf(EntryAction.Details, EntryAction.Delete), entryActions(e))
            assertTrue("$what: ${tapHint(e)}", tapHint(e)!!.startsWith("$APP_KEEPS"))
        }
        assertTrue(tapHint(kept[0].first)!!.contains("text"))
        assertTrue(tapHint(kept[1].first)!!.contains("link"))
    }

    @Test fun details_list_what_is_stored_and_nothing_else() {
        val zone = ZoneOffset.UTC
        val d = detailLines(received, zone, true, Locale.UK).toMap()
        assertEquals("File", d["Type"])
        assertEquals("From PC", d["Direction"])
        assertEquals("a.pdf", d["Name"])
        assertEquals("10 B", d["Size"])
        assertTrue(d.containsKey("When"))
        val t = detailLines(clipTextEntry("PC", "hello", at = at), zone, true, Locale.UK).toMap()
        assertEquals("5", t["Characters"])
        assertEquals("Sent to PC", t["Direction"])
        assertTrue(t.keys.none { it == "Name" || it == "Text" })
    }

    // COMPONENTS C5.2: a tap opens a file Relay kept that is still there; anything else opens Details.
    private val notKept = listOf(
        clipTextEntry("PC", "hello", at = at),
        linkEntry("PC", "https://x.y", at = at),
        clipImageEntry("PC", TlDir.ToPc, 100, 2 to 2, at),
        notificationEntry("PC", "Mail", at),
        sent,
        oldReceived,
    )

    @Test fun a_row_that_cannot_open_asks_for_details() {
        for (e in notKept) assertEquals("$e", TapAction.Details, tapAction(e))
        // A kept file that was moved or deleted since cannot open either.
        assertEquals(TapAction.Details, tapAction(received) { false })
    }

    @Test fun a_received_file_opens() {
        assertEquals(TapAction.Open, tapAction(received))
        assertEquals(TapAction.Open, tapAction(received) { it == "content://x/1" })
    }

    @Test fun details_say_why_it_cannot_open() {
        for (e in notKept) {
            val hint = tapHint(e)!!
            assertTrue("$e: ${detailsLines(e, is24 = true)}", hint in detailsLines(e, is24 = true))
        }
        assertTrue(cannotOpenText(received, fileExists = { false })!! in detailsLines(received, is24 = true, why = cannotOpenText(received) { false }))
        assertTrue(cannotOpenText(received) { false }!!.contains("moved or deleted"))
        // A row that opens has no "why" line, only its facts.
        assertEquals(null, cannotOpenText(received))
        assertEquals(detailLines(received, ZoneOffset.UTC, true, Locale.UK).map { (k, v) -> "$k: $v" }, detailsLines(received, ZoneOffset.UTC, is24 = true, locale = Locale.UK))
        assertTrue(detailsLines(sent, ZoneOffset.UTC, is24 = true, locale = Locale.UK).containsAll(detailLines(sent, ZoneOffset.UTC, true, Locale.UK).map { (k, v) -> "$k: $v" }))
    }

    @Test fun home_recent_and_history_decide_a_tap_the_same_way() {
        // One rule: what tapAction says is what both lists do, and the "why" line follows from it.
        for (e in notKept + received) {
            assertEquals("$e", tapAction(e) == TapAction.Details, cannotOpenText(e) != null)
        }
        // Both screens hand a tap to the one shared handler, which decides with tapAction; neither decides alone.
        val root = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
        val dir = File(root, "dev/phonebridge/app/ui")
        val shared = File(dir, "timeline/HistoryRow.kt").readText()
        assertTrue("the shared handler decides with tapAction", Regex("""\btapAction\(""").containsMatchIn(shared))
        for (screen in listOf("home/HomeTab.kt", "timeline/TimelineTab.kt")) {
            val text = File(dir, screen).readText()
            assertTrue("$screen uses the shared row", Regex("""\bEntryRow\(""").containsMatchIn(text))
            assertTrue("$screen uses the shared tap handler", text.contains("rememberEntryHandler("))
            assertTrue("$screen decides a tap on its own", !text.contains("isOpenable(") && !Regex("""\btapHint\(""").containsMatchIn(text))
        }
    }

    @Test fun a_day_key_changes_at_midnight_not_with_the_label() {
        val zone = ZoneId.of("UTC")
        val d1 = 1_700_000_000_000L // some day
        val sameDay = d1 + 60_000
        val nextDay = d1 + 24 * 3600_000L
        assertEquals(dayKey(d1, zone), dayKey(sameDay, zone))
        assertTrue(dayKey(d1, zone) != dayKey(nextDay, zone))
    }
}
