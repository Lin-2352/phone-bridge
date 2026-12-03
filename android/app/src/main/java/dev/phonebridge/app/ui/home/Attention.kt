package dev.phonebridge.app.ui.home

import dev.phonebridge.app.screenshotAccessMissing

/** One problem the Home "Needs attention" card lists, each with its own fix. */
enum class Need { IdentityLost, NotificationAccess, PhotosPermission, ControlOff, PcForgotPhone, AppNotificationsOff, VpnOn }

/**
 * A PC asked to control this phone and was refused because Relay control was not running
 * ([refusedAtMs] from the FFI's `controlRefusedAt()`, 0 for never). It counts as waiting for [windowMs]
 * (the PC user is likely still there), and not at all once control runs. A refusal "in the future"
 * (the clock moved back) does not count, so it cannot stick.
 */
fun controlWaiting(refusedAtMs: Long, nowMs: Long, controlOn: Boolean, windowMs: Long = 120_000): Boolean =
    !controlOn && refusedAtMs > 0 && nowMs - refusedAtMs in 0..windowMs

/**
 * What the "Needs attention" card lists, in its fixed priority order (empty hides the card).
 * [notifyAccess] already means "granted, or not needed" (notifications to the PC are off).
 * Photos matter only while screenshots are shared; Control only while a PC's request waits (off alone is
 * normal: it switches itself off after every session). [appNotificationsOn] is the app's own notifications.
 */
fun needs(notifyAccess: Boolean, screenshotsOn: Boolean, photosGranted: Boolean, controlOn: Boolean, controlWaiting: Boolean, pcForgot: Boolean, appNotificationsOn: Boolean, identityLost: Boolean = false, vpnOn: Boolean = false): List<Need> = buildList {
    // Nothing else works until the identity is reset.
    if (identityLost) add(Need.IdentityLost)
    if (!notifyAccess) add(Need.NotificationAccess)
    if (screenshotAccessMissing(screenshotsOn, photosGranted)) add(Need.PhotosPermission)
    if (controlWaiting && !controlOn) add(Need.ControlOff)
    if (pcForgot) add(Need.PcForgotPhone)
    if (!appNotificationsOn) add(Need.AppNotificationsOff)
    // Last: only a hint. A split-tunnel VPN may still let the LAN through.
    if (vpnOn) add(Need.VpnOn)
}

/**
 * The VPN card's body, or null when there is nothing to say (Part 9, ruling P16): shown while a VPN is measured to
 * swallow Relay's traffic ([blocked], `LanRoute.fact`) and the PC is not [connected]. It used to wait for a send from
 * this phone to fail, so a link that could not connect never showed it. A VPN that lets the LAN through shows nothing.
 */
fun vpnHint(blocked: Boolean, paired: Boolean, connected: Boolean): String? =
    if (blocked && paired && !connected) {
        "A VPN on this phone is sending Relay's traffic away from your Wi-Fi. Reconnect the VPN now that you are on " +
            "Wi-Fi, allow LAN connections (or exclude Relay) in the VPN app, or turn the VPN off."
    } else null

/**
 * The hero card's status line under the PC's name. The link is worded only by LinkText.kt (C9.5), as on the
 * notification, tile, widget and PC; this adds only how long ago the PC was last in contact ([lastSeenMs] 0: never
 * known, so nothing is said about it).
 */
fun pcStatus(link: dev.phonebridge.app.LinkState?, lastSeenMs: Long, nowMs: Long, net: dev.phonebridge.app.LanFact = dev.phonebridge.app.LanFact.Ok): String =
    dev.phonebridge.app.linkStatus(link, net, if (lastSeenMs > 0L) ago(lastSeenMs, nowMs) else null)

private fun ago(atMs: Long, nowMs: Long): String {
    val d = (nowMs - atMs).coerceAtLeast(0L) / 1000
    return when {
        d < 60 -> "just now"
        d < 3600 -> "${d / 60} min ago"
        d < 86_400 -> "${d / 3600} h ago"
        d < 2 * 86_400 -> "yesterday"
        else -> "${d / 86_400} days ago"
    }
}
