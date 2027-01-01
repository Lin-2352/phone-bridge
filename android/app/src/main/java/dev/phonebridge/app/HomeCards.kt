package dev.phonebridge.app

/** The Home quick actions, in grid order (2 x 3). */
enum class Quick { SendFile, SendClipboard, Touchpad, Pair }

/** One quick action; [on] draws it in the accent colour (a live share), [enabled] says whether it can be tapped. */
data class QuickTile(val quick: Quick, val label: String, val on: Boolean, val enabled: Boolean)

/**
 * The quick actions. Sending and the touchpad need a paired PC and a running node; Pair needs the node.
 * Screen, camera and audio are not tiles: they are the row under the PC's name (StartRow), and the live ones also show
 * as session cards (each with its one Stop).
 */
fun quickTiles(running: Boolean, paired: Boolean): List<QuickTile> {
    val linked = running && paired
    return listOf(
        QuickTile(Quick.SendFile, "Send file", false, linked),
        QuickTile(Quick.SendClipboard, "Send clipboard", false, linked),
        QuickTile(Quick.Touchpad, "Touchpad", false, linked),
    ) + (
        // With no PC the hero card already has the Pair button: the same action is not offered twice on Home.
        if (paired) listOf(QuickTile(Quick.Pair, "Pair another PC", false, running)) else emptyList()
    )
}

/** Why a dimmed tile does nothing, for the message when it is tapped. */
fun tileDisabledReason(running: Boolean, paired: Boolean): String =
    if (!running) "Turn on $APP_NAME first" else if (!paired) "Pair a PC first" else ""

/** The PC name on Home's link line; [dim] when it is the remembered name (Relay off or starting), not a live one. */
data class HeroPc(val name: String?, val dim: Boolean)

fun heroPc(linked: String?, stored: String?, running: Boolean, ready: Boolean): HeroPc = when {
    linked != null -> HeroPc(linked, false)
    stored != null && !(running && ready) -> HeroPc(stored, true)
    else -> HeroPc(null, false)
}
