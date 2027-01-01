package dev.phonebridge.app.ui.timeline

import dev.phonebridge.app.APP_NAME
import dev.phonebridge.app.TlDir
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import dev.phonebridge.app.durationText
import dev.phonebridge.app.sizeText
import java.time.Instant
import java.time.ZoneId

/** Start of every "nothing to open" line for content the timeline deliberately does not store. */
val APP_KEEPS = "$APP_NAME keeps only"

/** What a timeline row can do. A text or link can be used only while it is shown; a picture is never kept. */
enum class EntryAction { Open, ShareAgain, ShowText, CopyText, SendAgain, OpenLink, CopyName, Details, Delete }

/** Whether [text] is one web address, the only kind of text Relay opens. */
fun isWebLink(text: String): Boolean = text.trim().let { t -> t.none(Char::isWhitespace) && (t.startsWith("http://", true) || t.startsWith("https://", true)) }

fun entryActions(e: TlEntry): List<EntryAction> = buildList {
    if (isOpenable(e)) {
        add(EntryAction.Open)
        add(EntryAction.ShareAgain)
    }
    if (e.hidden) add(EntryAction.ShowText)
    e.said?.let {
        add(EntryAction.CopyText)
        add(EntryAction.SendAgain)
        if (isWebLink(it)) add(EntryAction.OpenLink)
    }
    if (e.kind == TlKind.File && !e.name.isNullOrEmpty()) add(EntryAction.CopyName)
    add(EntryAction.Details)
    add(EntryAction.Delete)
}

/** A received file still in the app's private incoming folder: its save to the person's storage failed. */
private fun isUnsaved(uri: String?) = uri != null && uri.startsWith("file://") && "/files/incoming/" in uri

/** The message for tapping a row that cannot open, or null when a tap opens it. */
fun tapHint(e: TlEntry): String? = when {
    isOpenable(e) -> null
    e.hidden -> "Press the eye to show this text."
    e.said != null -> "A message has no file to open. Use Copy."
    e.kind == TlKind.File -> when {
        e.dir == TlDir.ToPc -> "Sent files are not kept here, so they cannot be reopened."
        // The row of a failed save points into the app's own incoming folder, which no other app can see. The
        // line stays true after a later start saves it (that adds a row of its own).
        isUnsaved(e.uri) -> "Saving this file failed. $APP_NAME tries again each time it starts, and adds a new row once it is saved."
        else -> "This file cannot be reopened from here. Find it in your Files app."
    }
    e.kind == TlKind.ClipText -> "$APP_KEEPS the length of copied text, never the text itself."
    e.kind == TlKind.Link -> "$APP_KEEPS the length of a link, never the address."
    e.kind == TlKind.ClipImage -> "$APP_KEEPS the size of a picture, never the picture."
    e.kind == TlKind.Audio -> "$APP_KEEPS who shared audio and for how long, never the audio."
    else -> "$APP_KEEPS the app name of a notification, never its content."
}

/** What a tap on a row does (COMPONENTS C5.2), the same in History and on Home's "Recent". */
enum class TapAction { Open, Details }

/**
 * A tap opens the row only if it is a file Relay kept and [fileExists] still finds it; anything else opens the
 * row's Details. [fileExists] touches storage, so a caller on the main thread runs it off that thread; the default
 * answers from the stored facts alone.
 */
fun tapAction(e: TlEntry, fileExists: (String) -> Boolean = { true }): TapAction {
    val uri = e.uri
    return if (isOpenable(e) && uri != null && fileExists(uri)) TapAction.Open else TapAction.Details
}

/** The Details line for a kept file that is no longer where Relay saved it. */
const val FILE_GONE_TEXT = "This file was moved or deleted, so it cannot be opened."

/** The one line Details shows on why a tap does not open the row, or null when a tap opens it. */
fun cannotOpenText(e: TlEntry, fileExists: (String) -> Boolean = { true }): String? = when {
    tapAction(e, fileExists) == TapAction.Open -> null
    isOpenable(e) -> FILE_GONE_TEXT
    else -> tapHint(e)
}

/**
 * The line Details leads with, the same from a tap and from the row's menu (C5.2): a file Relay kept is looked for
 * first ([fileExists] touches storage, so it runs on [io]), so one that is gone says so; anything else has its rule.
 */
suspend fun detailsWhy(
    e: TlEntry,
    io: kotlin.coroutines.CoroutineContext = kotlinx.coroutines.Dispatchers.IO,
    fileExists: (String) -> Boolean,
): String? = if (!isOpenable(e)) cannotOpenText(e) else kotlinx.coroutines.withContext(io) { cannotOpenText(e, fileExists) }

/**
 * What the Details dialog shows, in order: [why] the row cannot open (when it cannot), then each stored fact as
 * "Label: value". [why] defaults to the rule from the stored facts; a caller that found the file gone or no viewer
 * for it passes that line instead.
 */
fun detailsLines(
    e: TlEntry,
    zone: ZoneId = ZoneId.systemDefault(),
    is24: Boolean,
    locale: java.util.Locale = java.util.Locale.getDefault(),
    why: String? = cannotOpenText(e),
): List<String> =
    listOfNotNull(why) + detailLines(e, zone, is24, locale).map { (label, value) -> "$label$DETAIL_SEPARATOR$value" }

/** Between a fact's label and its value in [detailsLines]; labels never contain it. */
const val DETAIL_SEPARATOR = ": "

private fun kindName(k: TlKind) = when (k) {
    TlKind.File -> "File"
    TlKind.ClipText -> "Copied text"
    TlKind.ClipImage -> "Picture"
    TlKind.Link -> "Link"
    TlKind.Notification -> "Notification"
    TlKind.Audio -> "Audio"
}

/** The stored facts of an entry, label then value, for the Details dialog. Only what the timeline keeps. */
fun detailLines(e: TlEntry, zone: ZoneId, is24: Boolean, locale: java.util.Locale): List<Pair<String, String>> = buildList {
    add("Type" to if (e.kind == TlKind.File) "File" else kindName(e.kind))
    add("Direction" to if (e.dir == TlDir.ToPc) "Sent to ${e.peer}" else "From ${e.peer}")
    val t = Instant.ofEpochMilli(e.at).atZone(zone)
    // The time part is the row's own, so it follows the 12/24-hour setting the same way (C8.2).
    val day = java.time.format.DateTimeFormatter.ofLocalizedDate(java.time.format.FormatStyle.MEDIUM).withLocale(locale).format(t)
    add("When" to "$day, ${clockText(e.at, zone, is24, locale)}")
    e.name?.let { add("Name" to it) }
    e.app?.let { add("App" to it) }
    e.size?.let { add("Size" to sizeText(it)) }
    if (e.width != null && e.height != null) add("Dimensions" to "${e.width} \u00d7 ${e.height}")
    if (e.kind == TlKind.Audio) e.chars?.let { add("Length" to durationText(it.toLong())) }
    else e.chars?.let { add("Characters" to it.toString()) }
}

/** A calendar-day key for remembering which days the user opened or closed; a new day is a new key, whatever its label. */
fun dayKey(at: Long, zone: ZoneId): String = Instant.ofEpochMilli(at).atZone(zone).toLocalDate().toEpochDay().toString()
