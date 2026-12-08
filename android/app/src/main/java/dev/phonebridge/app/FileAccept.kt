package dev.phonebridge.app

/** The stored switch "Ask to unlock before accepting a file". */
const val ASK_UNLOCK_FILES_KEY = "ask_unlock_files"

/** Off unless the file says on: an old file without the key, or a wrongly typed value, keeps today's behaviour. */
fun askUnlockForFilesOn(all: Map<String, *>): Boolean = all[ASK_UNLOCK_FILES_KEY] == true

/**
 * Whether Accept on a file offer's notification opens the unlock question instead of answering. It does when the
 * person turned the switch on, and only while Relay's unlock gate is on (the switch is shown only then).
 */
fun acceptNeedsUnlock(gateOn: Boolean, askForFiles: Boolean): Boolean = gateOn && askForFiles
