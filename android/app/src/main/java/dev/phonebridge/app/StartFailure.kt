package dev.phonebridge.app

import uniffi.pb_ffi.PbException

/** What a failed node start means for the next step (M3.7, B5). */
enum class StartFailure { RETRY, KEYSTORE_RESET }

/** The Keystore key no longer opens the sealed identity: it was reset (a new lock screen, a restore). */
private val KEY_GONE = listOf("AEADBadTagException", "sealed blob too short", "32-byte seed")

/**
 * Only an identity the Keystore can no longer open asks for a reset. A Keystore that is merely busy (for
 * example a `KeyStoreException` early after boot) keeps retrying: a reset there would throw pairings away.
 */
fun startFailure(e: Throwable): StartFailure =
    if (e is PbException.IdentityUnreadable && KEY_GONE.any { e.reason.contains(it) }) StartFailure.KEYSTORE_RESET else StartFailure.RETRY

/** Whether the recovery job should start Relay again: never while its identity is lost, or it would fail forever. */
fun shouldRecover(enabled: Boolean, running: Boolean, identityLost: Boolean): Boolean = enabled && !running && !identityLost

/**
 * The lost-identity flag after a start: [failure] is null when the node started. A node that opened its
 * identity proves the flag wrong (for example one left by a start that failed while a reset ran).
 */
fun identityLostAfter(was: Boolean, failure: StartFailure?): Boolean = when (failure) {
    null -> false
    StartFailure.KEYSTORE_RESET -> true
    StartFailure.RETRY -> was
}

/** Whether opening the app or sharing to it starts Relay: not while its identity is lost, as that start can only fail again. */
fun startsOnOpen(enabled: Boolean, identityLost: Boolean): Boolean = enabled && !identityLost

/**
 * A tap on one of Relay's surfaces needs the service, which Android may have stopped: it starts again.
 * Null when it may run, else why not. Call it from a visible window only.
 */
fun wakeForTap(ctx: android.content.Context): String? {
    honourUserStop(ctx)
    val prefs = Prefs(ctx)
    if (!prefs.enabled) return "$APP_NAME is off. Turn it on from its Quick Settings tile"
    if (!startsOnOpen(enabled = true, identityLost = prefs.identityLost)) return "$APP_NAME can't open its keys. Open $APP_NAME to reset it"
    ctx.startForegroundService(android.content.Intent(ctx, PbService::class.java))
    Bridge.noteStarting()
    return null
}

/** The line under Settings' master switch. */
fun relayRowLine(running: Boolean, identityLost: Boolean, starting: Boolean = false): String = when {
    starting -> "Starting\u2026"
    running -> "On: your PC can reach this phone. Quick Settings tile turns it off"
    identityLost -> "Off: $APP_NAME can't open its keys. Reset and pair again from Home"
    else -> "Off: your PC cannot reach this phone"
}
