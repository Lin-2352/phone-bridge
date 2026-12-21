package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import java.time.Instant
import java.time.ZoneId
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TimelineGroupingTest {
    private fun ms(iso: String) = Instant.parse(iso).toEpochMilli()
    private fun e(at: Long) = TlEntry(TlKind.ClipText, TlDir.ToPc, "p", at, chars = 1)
    private fun labels(g: List<Pair<String, List<TlEntry>>>) = g.map { it.first }

    @Test fun groups_today_yesterday_and_dates() {
        val zone = ZoneId.of("Asia/Kolkata") // +05:30
        val now = ms("2026-11-02T10:00:00Z") // 15:30 on Mon 2 Nov
        val list = listOf(
            e(ms("2026-11-02T09:00:00Z")),
            e(ms("2026-11-01T20:00:00Z")), // 01:30 on 2 Nov local: still Today
            e(ms("2026-11-01T17:00:00Z")), // 22:30 on 1 Nov: Yesterday
            e(ms("2026-10-27T05:00:00Z")),
            e(ms("2026-10-27T04:00:00Z")),
        )
        val g = groupByDay(list, now, zone)
        assertEquals(listOf("Today", "Yesterday", "Tue 27 Oct"), labels(g))
        assertEquals(listOf(2, 1, 2), g.map { it.second.size })
        // Order inside a group is the input order.
        assertEquals(list.take(2), g[0].second)
    }

    @Test fun late_evening_utc_is_next_local_day() {
        val now = ms("2026-11-02T12:00:00Z")
        val inUtc = groupByDay(listOf(e(ms("2026-11-01T23:30:00Z"))), now, ZoneId.of("UTC"))
        assertEquals(listOf("Yesterday"), labels(inUtc))
        val inTokyo = groupByDay(listOf(e(ms("2026-11-01T23:30:00Z"))), now, ZoneId.of("Asia/Tokyo")) // 08:30 on 2 Nov
        assertEquals(listOf("Today"), labels(inTokyo))
        val inLa = groupByDay(listOf(e(ms("2026-11-02T03:00:00Z"))), now, ZoneId.of("America/Los_Angeles")) // 20:00 on 1 Nov
        assertEquals(listOf("Yesterday"), labels(inLa))
    }

    @Test fun older_dates_use_short_english_names_and_single_digit_days() {
        val now = ms("2026-11-02T12:00:00Z")
        val g = groupByDay(listOf(e(ms("2026-10-02T12:00:00Z")), e(ms("2026-01-04T12:00:00Z"))), now, ZoneId.of("UTC"))
        assertEquals(listOf("Fri 2 Oct", "Sun 4 Jan"), labels(g))
    }

    @Test fun empty_input_and_a_repeating_day_do_not_crash() {
        val now = ms("2026-11-02T12:00:00Z")
        assertTrue(groupByDay(emptyList(), now, ZoneId.of("UTC")).isEmpty())
        // Out of order (clock went backwards): a duplicate header, no crash.
        val g = groupByDay(
            listOf(e(ms("2026-11-02T01:00:00Z")), e(ms("2026-11-01T01:00:00Z")), e(ms("2026-11-02T02:00:00Z"))),
            now, ZoneId.of("UTC"),
        )
        assertEquals(listOf("Today", "Yesterday", "Today"), labels(g))
    }

    @Test fun clock_is_hh_mm_in_the_zone() {
        assertEquals("15:30", clockText(ms("2026-11-02T10:00:00Z"), ZoneId.of("Asia/Kolkata"), true, java.util.Locale.UK))
        assertEquals("05:07", clockText(ms("2026-11-02T05:07:00Z"), ZoneId.of("UTC"), true, java.util.Locale.UK))
    }

    @Test fun empty_history_shows_empty_state_text() {
        assertEquals("History is off. Turn it on to see what you send and receive.", emptyText(false))
        assertEquals("Nothing yet. Files and clipboard you send or receive show up here.", emptyText(true))
    }

    @Test fun an_empty_history_splits_into_a_title_and_a_hint() {
        // The Relay look sets the first sentence large and the rest as one quiet line; the words do not change.
        assertEquals("History is off" to "Turn it on to see what you send and receive.", titleAndHint(emptyText(false)))
        assertEquals("Nothing yet" to "Files and clipboard you send or receive show up here.", titleAndHint(emptyText(true)))
        assertEquals("One sentence only" to null, titleAndHint("One sentence only"))
    }

    @Test fun same_entries_regroup_when_now_crosses_midnight() {
        val zone = ZoneId.of("Asia/Kolkata")
        val list = listOf(e(ms("2026-11-02T10:00:00Z"))) // 15:30 on 2 Nov
        assertEquals(listOf("Today"), labels(groupByDay(list, ms("2026-11-02T18:00:00Z"), zone))) // 23:30
        assertEquals(listOf("Yesterday"), labels(groupByDay(list, ms("2026-11-02T18:30:00Z"), zone))) // 00:00 on 3 Nov
        // A time zone change moves the same instant to another day.
        assertEquals(listOf("Today"), labels(groupByDay(list, ms("2026-11-02T18:30:00Z"), ZoneId.of("America/New_York"))))
    }

    // COMPONENTS C8.2: a row with no day heading above it (Home's "Recent") says which day it is from.
    private val kolkata = ZoneId.of("Asia/Kolkata") // +05:30
    private val now = Instant.parse("2026-11-28T10:00:00Z") // 15:30 on Sat 28 Nov

    @Test fun a_row_from_today_shows_only_the_time() {
        assertEquals("14:05", rowTime(Instant.parse("2026-11-28T08:35:00Z"), now, kolkata, true, java.util.Locale.UK))
        // 00:10 local is still today, though it is the day before in UTC.
        assertEquals("00:10", rowTime(Instant.parse("2026-11-27T18:40:00Z"), now, kolkata, true, java.util.Locale.UK))
    }

    @Test fun a_row_from_yesterday_says_yesterday() {
        assertEquals("Yesterday, 14:05", rowTime(Instant.parse("2026-11-27T08:35:00Z"), now, kolkata, true, java.util.Locale.UK))
    }

    @Test fun an_older_row_shows_its_date() {
        val at = Instant.parse("2026-11-20T08:35:00Z")
        assertEquals("20/11/2026, 14:05", rowTime(at, now, kolkata, true, java.util.Locale.UK))
        // The date follows the device's format, not one fixed order.
        assertEquals("11/20/26, 14:05", rowTime(at, now, kolkata, true, java.util.Locale.US))
    }

    @Test fun twelve_hour_setting_is_followed() {
        assertEquals("2:05 PM", rowTime(Instant.parse("2026-11-28T08:35:00Z"), now, kolkata, false, java.util.Locale.US))
        assertEquals("Yesterday, 12:10 AM", rowTime(Instant.parse("2026-11-26T18:40:00Z"), now, kolkata, false, java.util.Locale.US))
        assertEquals("11/20/26, 9:05 AM", rowTime(Instant.parse("2026-11-20T03:35:00Z"), now, kolkata, false, java.util.Locale.US))
    }
}
