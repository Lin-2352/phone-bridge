package dev.phonebridge.app

import dev.phonebridge.app.devices.ConsentKind

/**
 * Question notifications take ids from here up: clear of every other id the app posts (fixed ones 1 to 16, events
 * 100 to 139, notices 200 to 249 and 260, send retries 300 to 319).
 */
private const val ASK_NOTE_BASE = 1_000
private const val ASK_NOTE_SPAN = 100_000

/**
 * The notification id of one question (e7): one per request, so a second question of the same kind from another
 * PC gets its own notification instead of replacing the first, and answering or expiry cancels exactly that one.
 */
fun askNoteId(kind: ConsentKind, requestId: ULong): Int =
    ASK_NOTE_BASE + kind.ordinal * ASK_NOTE_SPAN + (requestId % ASK_NOTE_SPAN.toULong()).toInt()

/** True for an id [askNoteId] hands out: a new process drops the questions a killed one left on screen. */
fun isAskNoteId(id: Int): Boolean = id >= ASK_NOTE_BASE && id < ASK_NOTE_BASE + ConsentKind.entries.size * ASK_NOTE_SPAN

/**
 * The PendingIntent request code of one of a question's buttons ([slot] 0 to 3). Android tells PendingIntents apart
 * by request code, not by extras, so a fixed code would let the second question's extras overwrite the first's.
 */
fun askPendingCode(noteId: Int, slot: Int): Int = noteId * 4 + slot
