package dev.phonebridge.app

/** The Home quick actions, in grid order (2 x 3). */
enum class Quick { SendFile, SendClipboard, Touchpad, Pair }

/** One quick action; [on] draws it in the accent colour (a live share), [enabled] says whether it can be tapped. */
data class QuickTile(val quick: Quick, val label: String, val on: Boolean, val enabled: Boolean)

/**
 * The quick actions. Sending and the touchpad need a paired PC and a running node; Pair needs the node.
 * Screen, camera and audio start from the PC, so they are not tiles: [startFromPcRows] lists them in one card, and the
 * live ones show as session cards (each with its one Stop).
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

const val START_FROM_PC_TITLE = "Start these from your PC"

/** One thing only the PC can start, and what it takes. */
data class StartFromPcRow(val title: String, val condition: String)

/** The one Home card that replaces the four tiles that could only say "start it from your PC". */
fun startFromPcRows(): List<StartFromPcRow> = listOf(
    StartFromPcRow("Phone screen", "Choose Screen in $APP_NAME on your PC, then allow it here"),
    StartFromPcRow("Phone as camera", "Choose Camera in $APP_NAME on your PC, then allow it here"),
    StartFromPcRow("Phone audio", "Choose Phone audio in $APP_NAME on your PC"),
    StartFromPcRow("PC audio on phone", "Choose PC audio in $APP_NAME on your PC"),
)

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
