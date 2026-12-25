package dev.phonebridge.app.ui.timeline

import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.platform.testTag
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.clipTextEntry
import dev.phonebridge.app.fileEntry
import java.io.File
import java.time.Instant
import java.time.ZoneId
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The History task review's minors (3.3): one "file gone" text, Details from the menu, the row's time, midnight, 12/24 hour. */
class HistoryMinorsTest {
    private val root: File = listOf("src/main/java", "app/src/main/java").map(::File).first { it.isDirectory }
    private val ui = File(root, "dev/phonebridge/app/ui")
    private fun src(path: String) = File(ui, path).readText().replace("\r\n", "\n")

    private val at = 1_800_000_000_000L
    private val received = fileEntry("PC", TlDir.ToPhone, "a.pdf", 10, "content://x/1", at)

    /** #1: the phone says it one way, the PC's way, from one constant. */
    @Test fun the_file_gone_text_is_one_constant() {
        assertEquals("This file was moved or deleted, so it cannot be opened.", FILE_GONE_TEXT)
        val sources = root.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
        assertTrue("no sources under $root", sources.isNotEmpty())
        val literal = Regex("\"[^\"]*moved or deleted[^\"]*\"", RegexOption.IGNORE_CASE)
        val hits = sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                if (literal.containsMatchIn(line) && "const val FILE_GONE_TEXT" !in line) "${f.name}:${i + 1}" else null
            }
        }
        assertEquals("a second wording of the file-gone text", emptyList<String>(), hits)
    }

    /** #2: Details opened from the row menu for a kept file that is gone leads with the why line, as a tap does. */
    @Test fun details_from_the_menu_lead_with_why() = runBlocking {
        assertEquals(FILE_GONE_TEXT, detailsWhy(received, Dispatchers.Unconfined) { false })
        assertEquals(null, detailsWhy(received, Dispatchers.Unconfined) { true })
        val text = clipTextEntry("PC", "hello", at = at)
        assertEquals(tapHint(text), detailsWhy(text, Dispatchers.Unconfined) { error("nothing to look for") })
        // The menu's Details goes through the same check, not the stored facts alone.
        val row = src("timeline/HistoryRow.kt")
        // The handler's branch, not the menu label ("Details").
        val branch = row.lines().single { "EntryAction.Details ->" in it && "\"Details\"" !in it }
        assertTrue("menu Details skips the file check: $branch", "checkedDetails(" in branch)
        assertTrue("the checked path asks detailsWhy", Regex("""fun checkedDetails\([^)]*\)[^\n]*\n(?:[^\n]*\n){0,8}[^\n]*detailsWhy\(""").containsMatchIn(row))
    }

    /** #3: the title gets the room; the time never wraps (it sits on the detail line, one line, no wrap). */
    @Test fun the_row_time_never_squeezes_the_title() {
        val row = src("timeline/HistoryRow.kt")
        val title = row.indexOf("Text(summary(e)")
        val peer = row.indexOf("e.peer,")
        val time = row.indexOf("Text(time")
        assertTrue("title, peer and time found", title >= 0 && peer >= 0 && time >= 0)
        assertTrue("the time sits on the detail line, after the PC name", time > peer && peer > title)
        // Inside the text column (which has the weight), not beside it where it is measured first and takes the room.
        val column = row.indexOf("Column(Modifier.weight(1f)")
        assertTrue("the text column found", column in 0 until title)
        var depth = 0
        var close = -1
        for (i in row.indexOf('{', column) until row.length) {
            if (row[i] == '{') depth++
            if (row[i] == '}' && --depth == 0) { close = i; break }
        }
        assertTrue("the time is beside the text column, not in it", time < close)
        val timeCall = row.substring(time, row.indexOf("\n", row.indexOf(")", time)).coerceAtLeast(time))
        assertTrue("time never wraps: $timeCall", "softWrap = false" in timeCall && "maxLines = 1" in timeCall)
    }

    /** #4: History's "Today" moves to "Yesterday" at midnight from the same ticking clock Home uses. */
    @Test fun history_and_home_share_one_clock() {
        for (screen in listOf("home/HomeTab.kt", "timeline/TimelineTab.kt")) {
            val t = src(screen)
            assertTrue("$screen reads the shared clock", "rememberNow(" in t)
            assertTrue("$screen reads the wall clock itself", "System.currentTimeMillis()" !in t && "Instant.now()" !in t)
        }
        assertTrue("the row reads the wall clock itself", "Instant.now()" !in src("timeline/HistoryRow.kt"))
    }

    /** Fix 1: Details' "When" follows the 12/24-hour setting too, so it agrees with the row (C8.2). */
    @Test fun details_when_follows_the_12_24_hour_setting() {
        val zone = ZoneId.of("Asia/Kolkata")
        val e = clipTextEntry("PC", "hello", at = Instant.parse("2026-11-02T10:00:00Z").toEpochMilli()) // 15:30 local
        assertEquals("Nov 2, 2026, 15:30", detailLines(e, zone, is24 = true, locale = Locale.US).toMap()["When"])
        assertEquals("Nov 2, 2026, 3:30 PM", detailLines(e, zone, is24 = false, locale = Locale.US).toMap()["When"])
        assertTrue("When: Nov 2, 2026, 3:30 PM" in detailsLines(e, zone, is24 = false, locale = Locale.US))
        // The row's time and the Details time are one format.
        assertTrue(detailLines(e, zone, false, Locale.US).toMap()["When"]!!.endsWith(clockText(e.at, zone, false, Locale.US)))
        // EntryDetails passes the phone's setting.
        assertTrue(Regex("""detailsLines\([^\n]*is24\s*=\s*DateFormat\.is24HourFormat\(""").containsMatchIn(src("timeline/HistoryRow.kt")))
    }

    /** #5: History and Home both follow the phone's 12/24-hour setting (C8.2). */
    @Test fun row_times_follow_the_12_24_hour_setting() {
        val zone = ZoneId.of("Asia/Kolkata")
        val t = Instant.parse("2026-11-02T10:00:00Z").toEpochMilli() // 15:30 local
        assertEquals("15:30", clockText(t, zone, is24 = true, locale = Locale.US))
        assertEquals("3:30 PM", clockText(t, zone, is24 = false, locale = Locale.US))
        assertEquals("00:05", clockText(Instant.parse("2026-11-01T18:35:00Z").toEpochMilli(), zone, is24 = true, locale = Locale.US))
        assertEquals("12:05 AM", clockText(Instant.parse("2026-11-01T18:35:00Z").toEpochMilli(), zone, is24 = false, locale = Locale.US))
        // Home's today rows and History's rows are one format.
        assertEquals(rowTime(Instant.ofEpochMilli(t), Instant.ofEpochMilli(t), zone, false, Locale.US), clockText(t, zone, false, Locale.US))
    }

    /** Amber is for warnings: no kind of thing in History is one. */
    @Test fun no_kind_is_marked_in_amber() {
        val amber = dev.phonebridge.app.TlKind.entries.filter { kindTint(it) in listOf(dev.phonebridge.app.ui.components.RelayTint.Attention, dev.phonebridge.app.ui.components.RelayTint.Warning) }
        assertEquals(emptyList<dev.phonebridge.app.TlKind>(), amber)
    }

    /** One icon for each file type, in both looks. */
    @Test fun a_photo_file_has_the_picture_icon_in_both_looks() {
        val photo = fileEntry("PC", TlDir.ToPhone, "a.jpg", 10, "content://x/2", at)
        assertEquals(kindIcon(dev.phonebridge.app.TlKind.ClipImage), entryIcon(photo))
        assertEquals(kindIcon(dev.phonebridge.app.TlKind.File), entryIcon(received))
        assertTrue("IconBadge(entryIcon(e)" in src("timeline/HistoryRow.kt"))
        assertTrue("Icon(entryIcon(e)" in src("timeline/Thumb.kt"))
    }
}

/** History's rows are as high as Transfers'. */
@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
@org.robolectric.annotation.ConscryptMode(org.robolectric.annotation.ConscryptMode.Mode.OFF)
@org.robolectric.annotation.Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class HistoryRowHeightTest {
    @get:org.junit.Rule
    val compose = androidx.compose.ui.test.junit4.createComposeRule()

    @Test fun a_history_row_is_72_dp_as_a_transfer_is() {
        compose.setContent {
            dev.phonebridge.app.ui.RelayTheme {
                androidx.compose.foundation.layout.Column {
                    EntryRow(fileEntry("PC", TlDir.ToPhone, "a.pdf", 10, "content://x/1"), ZoneId.of("UTC"), onTap = {}, onAction = {}, modifier = androidx.compose.ui.Modifier.testTag("row"))
                }
            }
        }
        compose.onNodeWithTag("row").assertHeightIsEqualTo(72.dp)
    }
}
