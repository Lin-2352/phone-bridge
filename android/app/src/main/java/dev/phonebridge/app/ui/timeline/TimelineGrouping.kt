package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.TlEntry
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

private val WEEK = arrayOf("Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun")
private val MONTH = arrayOf("Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec")

/** "Today", "Yesterday", else "Mon 27 Oct" (English names, whatever the device language). */
private fun dayLabel(day: LocalDate, today: LocalDate): String = when (today.toEpochDay() - day.toEpochDay()) {
    0L -> "Today"
    1L -> "Yesterday"
    else -> "${WEEK[day.dayOfWeek.value - 1]} ${day.dayOfMonth} ${MONTH[day.monthValue - 1]}"
}

private fun localDay(at: Long, zone: ZoneId) = Instant.ofEpochMilli(at).atZone(zone).toLocalDate()

/**
 * Runs of one local day, in the given order, labelled as on the PC. The
 * input is newest first, so entries of one day are adjacent and make one
 * group; if the clock went backwards and a day repeats, it simply gets a
 * second header.
 */
fun groupByDay(entries: List<TlEntry>, now: Long, zone: ZoneId): List<Pair<String, List<TlEntry>>> {
    val today = localDay(now, zone)
    val out = ArrayList<Triple<LocalDate, String, MutableList<TlEntry>>>()
    for (e in entries) {
        val day = localDay(e.at, zone)
        val last = out.lastOrNull()
        if (last != null && last.first == day) last.third.add(e) else out.add(Triple(day, dayLabel(day, today), mutableListOf(e)))
    }
    return out.map { it.second to it.third }
}

/** A row's local time, "14:05", or "2:05 PM" when the phone's 12/24-hour setting ([is24]) says 12 (C8.2). */
fun clockText(at: Long, zone: ZoneId, is24: Boolean, locale: Locale): String =
    DateTimeFormatter.ofPattern(if (is24) "HH:mm" else "h:mm a", locale).format(Instant.ofEpochMilli(at).atZone(zone))

/**
 * The time of a row with no day heading above it (Home's "Recent"), COMPONENTS C8.2: "14:05" today,
 * "Yesterday, 14:05", otherwise the date in [locale]'s short format and the time ("20/11/2026, 14:05").
 * [is24] is the device's 12/24-hour setting ("2:05 PM" when false).
 */
fun rowTime(at: Instant, now: Instant, zone: ZoneId, is24: Boolean, locale: Locale): String {
    val t = at.atZone(zone)
    val time = clockText(at.toEpochMilli(), zone, is24, locale)
    return when (now.atZone(zone).toLocalDate().toEpochDay() - t.toLocalDate().toEpochDay()) {
        0L -> time
        1L -> "Yesterday, $time"
        // Older, or ahead of a clock that went back: the date says which day.
        else -> "${DateTimeFormatter.ofLocalizedDate(FormatStyle.SHORT).withLocale(locale).format(t)}, $time"
    }
}

/** What the tab says when there is nothing to list. */
fun emptyText(historyOn: Boolean): String =
    if (historyOn) "Nothing yet. Files and clipboard you send or receive show up here."
    else "History is off. Turn it on to see what you send and receive."

/** The first sentence as a title (without its full stop) and the rest as one quiet line, or null when there is none. */
fun titleAndHint(text: String): Pair<String, String?> {
    val end = text.indexOf(". ")
    return if (end < 0) text to null else text.substring(0, end) to text.substring(end + 2)
}

/*
 * Collapsible day groups. [overrides] holds only what the user chose; everything else follows the default:
 * all days open up to three days, otherwise only Today.
 */
fun isDayExpanded(label: String, isToday: Boolean, groupCount: Int, overrides: Map<String, Boolean>): Boolean =
    overrides[label] ?: (groupCount <= 3 || isToday)

fun toggleDay(overrides: Map<String, Boolean>, label: String, currentlyExpanded: Boolean): Map<String, Boolean> =
    overrides + (label to !currentlyExpanded)

fun setAllDays(labels: List<String>, expanded: Boolean): Map<String, Boolean> = labels.associateWith { expanded }

/** [days] is (label, isToday) in list order. */
fun allDaysExpanded(days: List<Pair<String, Boolean>>, overrides: Map<String, Boolean>): Boolean =
    days.all { (label, today) -> isDayExpanded(label, today, days.size, overrides) }

fun itemCountText(n: Int): String = if (n == 1) "1 item" else "$n items"
