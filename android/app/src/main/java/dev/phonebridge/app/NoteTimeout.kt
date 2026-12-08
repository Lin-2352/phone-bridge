package dev.phonebridge.app

import android.app.Notification
import android.content.Context

/** The unit picked for how long Relay's information notes stay. */
enum class NoteUnit(val ms: Long) { Seconds(1_000L), Minutes(60_000L) }

private const val NOTE_MIN_MS = 10_000L
private const val NOTE_MAX_MS = 3_600_000L

/** How long an information note stays; null while the switch is off (it stays until swiped). */
fun infoTimeoutMs(on: Boolean, amount: Int, unit: NoteUnit): Long? =
    if (on) (amount.toLong() * unit.ms).coerceIn(NOTE_MIN_MS, NOTE_MAX_MS) else null

/** The number typed in the time field; anything without a usable number keeps [fallback]. */
fun noteAmount(typed: String, fallback: Int): Int = typed.filter(Char::isDigit).toIntOrNull() ?: fallback

/** [ms] in words, in minutes when it is a whole number of them. */
fun noteTimeText(ms: Long): String {
    val (n, word) = if (ms >= 60_000L && ms % 60_000L == 0L) ms / 60_000L to "minute" else ms / 1_000L to "second"
    return "$n $word" + if (n == 1L) "" else "s"
}

/** For every note that only informs: its full text expands, and it goes by itself if the owner asked for that. */
fun Notification.Builder.infoNote(ctx: Context, text: CharSequence, expanded: CharSequence = text): Notification.Builder {
    setContentText(text).setStyle(Notification.BigTextStyle().bigText(expanded)).setAutoCancel(true)
    val prefs = Prefs(ctx)
    infoTimeoutMs(prefs.noteTimeoutOn, prefs.noteTimeoutAmount, prefs.noteTimeoutUnit)?.let { setTimeoutAfter(it) }
    return this
}
