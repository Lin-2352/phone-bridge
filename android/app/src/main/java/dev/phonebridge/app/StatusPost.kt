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

/** The link is held while the screen is on and the person did not turn "Stay connected" off. */
fun linkWanted(screenOn: Boolean, stayConnected: Boolean, nodeUp: Boolean): Boolean =
    screenOn && stayConnected && nodeUp
