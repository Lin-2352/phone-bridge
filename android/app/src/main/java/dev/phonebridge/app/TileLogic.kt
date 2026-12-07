package dev.phonebridge.app

import dev.phonebridge.app.ui.home.pcStatus

/** What a tap on the Phone Bridge tile does. */
enum class TileClick { StartViaActivity, StartDirect, Stop, OpenReset }

/**
 * Unlocked, turning on never relies on a background service start: some
 * systems (realme) refuse it silently and nothing runs, so the tile goes
 * through an invisible activity, which counts as foreground and may start
 * it. On the lock screen the tap must not ask for a fingerprint first, so
 * it starts the service directly.
 */
fun tileClick(shownOn: Boolean, locked: Boolean, identityLost: Boolean = false): TileClick = when {
    shownOn -> TileClick.Stop
    // A start can only fail until the person resets: Relay opens on the reset instead.
    identityLost -> TileClick.OpenReset
    locked -> TileClick.StartDirect
    else -> TileClick.StartViaActivity
}

/**
 * When a tile showing "Starting…" must paint again by itself (ms from [nowMs], uptime clock), or null when it is not
 * starting or the start already lapsed: a start that never comes up sends no event, and the tile must not keep
 * saying "Starting…" while the shade stays open (P8 item 5).
 */
fun startingRepaintMs(startingSince: Long, nowMs: Long): Long? {
    if (startingSince == 0L) return null
    val left = startingSince + STARTING_SHOWN_MS - nowMs
    return if (left > 0L) left + 100L else null
}

/** The tile's second line, from what is really running. */
fun tileSubtitle(
    wished: Boolean, running: Boolean, starting: Boolean, linked: String?,
    link: LinkState? = null, identityLost: Boolean = false, nodeReady: Boolean = true,
): String = when {
    // The service stopped on purpose and a start would only fail again: send the person to the reset, not to a tap.
    identityLost -> "Reset in $APP_NAME"
    // The PC name only while it is really in contact. The last-seen time is on Home only.
    // The service runs but its node is not up yet: Starting, as every other surface says.
    running && !nodeReady -> "Starting\u2026"
    // Relay's on/off switch (ruling P2): the link is the notification's to say.
    running -> "On"
    starting -> "Starting\u2026"
    // Wanted on, but Android killed it: say so; a tap starts it again.
    wished -> "Stopped. Tap to start"
    else -> "Off"
}
