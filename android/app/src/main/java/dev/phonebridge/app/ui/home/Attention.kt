package dev.phonebridge.app.ui.home

import android.app.NotificationManager
import android.content.Context
import android.os.PowerManager
import dev.phonebridge.app.LanRoute
import dev.phonebridge.app.WhyNot
import dev.phonebridge.app.whyNotConnected
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.ClipImages
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.hasNotifyAccess
import dev.phonebridge.app.notifyAccessMissing
import dev.phonebridge.app.screenshotAccessMissing
import dev.phonebridge.app.ui.NOW_TICK_MS
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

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
fun needs(notifyAccess: Boolean, screenshotsOn: Boolean, photosGranted: Boolean, controlOn: Boolean, controlWaiting: Boolean, pcForgot: Boolean, appNotificationsOn: Boolean, identityLost: Boolean = false, vpnOn: Boolean = false, pcPaired: Boolean = true, relayOn: Boolean = true): List<Need> = buildList {
    // Nothing else works until the identity is reset.
    if (identityLost) add(Need.IdentityLost)
    // Asked only while there is a PC to send them to and Relay is on.
    if (!notifyAccess && pcPaired && relayOn) add(Need.NotificationAccess)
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

/** What the card of problems lists, and why there is no connection (null: nothing to say). */
internal data class HomeNeeds(val list: List<Need>, val why: WhyNot?)

/**
 * What Home asks the person to fix, read off the drawing thread as Home is built and every few seconds while it shows.
 * An unchanged answer redraws nothing.
 */
@Composable
internal fun rememberNeeds(resumed: Int, paired: Boolean, connected: Boolean, pcName: String?): HomeNeeds {
    val ctx = LocalContext.current
    val pcPaired = Bridge.pcs.value.peers.isNotEmpty()
    val relayOn = Bridge.shownOn()
    val link = Bridge.links.value[Bridge.pcs.value.defaultId.orEmpty()]?.state
    var found by remember { mutableStateOf(HomeNeeds(emptyList(), null)) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle, resumed, paired, connected, pcPaired, relayOn, link, pcName) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                found = withContext(Dispatchers.IO) {
                    val list = readNeeds(ctx, paired, connected, pcPaired, relayOn)
                    val saver = ctx.getSystemService(PowerManager::class.java)?.isPowerSaveMode == true
                    val why = if (Need.IdentityLost in list) null else whyNotConnected(relayOn, pcName != null, link, LanRoute.fact, saver)
                    // The VPN is said once: by the card that answers the question.
                    HomeNeeds(if (why == WhyNot.Vpn) list - Need.VpnOn else list, why)
                }
                delay(NOW_TICK_MS)
            }
        }
    }
    return found
}

private fun readNeeds(ctx: Context, paired: Boolean, connected: Boolean, pcPaired: Boolean, relayOn: Boolean): List<Need> {
    val prefs = Prefs(ctx)
    val node = Bridge.node
    // Running, not only turned on: Android can leave it enabled but stopped.
    val controlOn = ControlService.instance != null
    // A node shut down meanwhile throws: then nothing is waiting or forgotten.
    val refusedAt = node?.let { runCatching { it.controlRefusedAt().toLong() }.getOrNull() } ?: 0L
    val forgot = node?.let { n -> runCatching { n.peers().any { n.peerChanged(it.id) } }.getOrNull() } == true
    return needs(
        notifyAccess = !notifyAccessMissing(prefs.notifyToPc, hasNotifyAccess(ctx)),
        screenshotsOn = prefs.shareScreenshots,
        photosGranted = ClipImages.hasImageAccess(ctx),
        controlOn = controlOn,
        controlWaiting = controlWaiting(refusedAt, System.currentTimeMillis(), controlOn),
        pcForgot = forgot,
        appNotificationsOn = ctx.getSystemService(NotificationManager::class.java).areNotificationsEnabled(),
        identityLost = prefs.identityLost,
        pcPaired = pcPaired,
        relayOn = relayOn,
        vpnOn = vpnHint(dev.phonebridge.app.LanRoute.fact == dev.phonebridge.app.LanFact.VpnBlocked, paired, connected) != null,
    )
}

/**
 * The hero card's status line under the PC's name. The link is worded only by LinkText.kt (C9.5), as on the
 * notification, tile, widget and PC; this adds only how long ago the PC was last in contact ([lastSeenMs] 0: never
 * known, so nothing is said about it).
 */
fun pcStatus(link: dev.phonebridge.app.LinkState?, lastSeenMs: Long, nowMs: Long, net: dev.phonebridge.app.LanFact = dev.phonebridge.app.LanFact.Ok, via: String? = null): String =
    dev.phonebridge.app.linkStatus(link, net, if (lastSeenMs > 0L) ago(lastSeenMs, nowMs) else null, via)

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
