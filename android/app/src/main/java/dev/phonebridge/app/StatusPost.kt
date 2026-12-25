package dev.phonebridge.app

/**
 * Whether the status notification is posted again. Android requires it while the service runs (the realme
 * freezes an app without a foreground service), so it cannot go; but it is posted again only when it says
 * something new, and never after the person swiped it away, until [forced] (the service started again, or a
 * share needs the foreground notice). An [important] text (a PC controls this phone: nothing else says so) is shown
 * even after a swipe.
 */
fun statusPostNeeded(lastText: String?, newText: String, dismissed: Boolean, forced: Boolean, important: Boolean = false): Boolean =
    forced || (newText != lastText && (!dismissed || important))

/**
 * Whether the swipe still holds after a status update. A posted title puts the notification back on screen, so the
 * swipe is over: without this, "X is controlling this phone" (posted after a swipe as [statusPostNeeded]'s important
 * text) stayed after control ended, because the ordinary title was never posted again.
 */
fun statusSwipedAfter(posted: Boolean, swiped: Boolean): Boolean = swiped && !posted

/**
 * Every notice that claims something is going on (screen, camera, phone audio, PC audio, a transfer either way). None
 * may outlive the service: a process that died or was refused a restart does none of it. The audio end notice
 * ("Audio stopped") is not one.
 */
val SHARE_NOTICE_IDS: List<Int> = listOf(SCREEN_SHARE_ID, CAMERA_SHARE_ID, AUDIO_SHARE_ID, AUDIO_PLAY_ID, PROGRESS_IN_ID, PROGRESS_OUT_ID)

/**
 * The link is held while the screen is on (ruling P1: no switch; it costs about 0.09% of one core per side, measured
 * 2026-12-01, and nothing with the screen off).
 */
fun linkWanted(screenOn: Boolean, nodeUp: Boolean): Boolean = screenOn && nodeUp
