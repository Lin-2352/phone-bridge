package dev.phonebridge.app

/** The phone's settings groups; declaration order is display order. */
enum class Group { Connection, Clipboard, Files, Notifications, Screen, Camera, Audio, Appearance, Security, Background, About }

/** The page's title, on the page and in the list. */
fun groupTitle(g: Group): String = when (g) {
    Group.Connection -> "Paired PCs"
    Group.Screen -> "Screen and control"
    else -> g.name
}

/** One setting as search sees it: the page it lives on, its title and its one-line description. */
data class SettingEntry(val group: Group, val title: String, val subtitle: String)

/** Every individual setting, in page order; mirrors the rows on the pages. */
val settingEntries: List<SettingEntry> = listOf(
    SettingEntry(Group.Connection, "Paired PCs", "What each one may do, its name, the default, and removing one"),
    SettingEntry(Group.Connection, "Lock PC", "On a PC's page: lock its screen, where that PC allows it"),
    SettingEntry(Group.Connection, "Ring my phone", "On a PC's page: let it sound the alarm to find the phone"),
    SettingEntry(Group.Connection, "Pair a new PC", "Scan the QR code shown on your PC"),
    SettingEntry(Group.Connection, "When a PC removes this phone", "Remove the PC here too"),
    SettingEntry(Group.Clipboard, "Share clipboard", "Share what you copy with your paired PC"),
    SettingEntry(Group.Clipboard, "Allow clipboard requests from PC", "Let a paired PC ask for this phone's clipboard"),
    SettingEntry(Group.Clipboard, "Send copies right away", "A copy reaches your PC in about a second"),
    SettingEntry(Group.Clipboard, "Passwords and codes", "Whether text marked sensitive is sent"),
    SettingEntry(Group.Clipboard, "Share copied images", "Put pictures copied on your PC on this phone's clipboard"),
    SettingEntry(Group.Clipboard, "Send new screenshots to PC", "Each screenshot you take is copied to your PC's clipboard"),
    SettingEntry(Group.Clipboard, "Show message text", "Off shows the length, with an eye to read it"),
    SettingEntry(Group.Clipboard, "Keep message text for", "Until closed, 7 days, 30 days or forever"),
    SettingEntry(Group.Files, "Accept from my devices automatically", "Only paired devices can send"),
    SettingEntry(Group.Files, "Send without confirming", "Files and text you share to a PC go straight there"),
    SettingEntry(Group.Files, "Save files to", "Choose the folder for received files"),
    SettingEntry(Group.Notifications, "Notifications on PC", "Show this phone's notifications on your PC"),
    SettingEntry(Group.Notifications, "Apps on your PC", "Choose which apps may show notifications on your PC; banking apps are blocked by default"),
    SettingEntry(Group.Notifications, "Remove information notifications automatically", "Received files, links and other $APP_NAME notes that only tell you something"),
    SettingEntry(Group.Notifications, "Hide the status notification", "Open the notification's Android settings"),
    SettingEntry(Group.Screen, "Let my PC control this phone", "Use the PC's mouse and keyboard here; needs Accessibility permission"),
    SettingEntry(Group.Screen, "Keep Control on between sessions", "Don't switch Relay control off after each session"),
    SettingEntry(Group.Screen, "Instant screen", "Skip Android's prompt after the first share"),
    SettingEntry(Group.Screen, "Show my screen on my PC without asking", "Skip the question before your screen is shared"),
    SettingEntry(Group.Camera, "Who may use the camera", "Ask, always or never, for each PC"),
    SettingEntry(Group.Audio, "Start from the PC with nothing to tap", "Display over other apps, so the PC can start phone audio without a tap"),
    SettingEntry(Group.Audio, "Silence this phone while streaming", "Its speaker stays quiet while its audio plays on your PC"),
    SettingEntry(Group.Audio, "Silence earphones too", "Connected earphones stay silent as well"),
    SettingEntry(Group.Audio, "Volume keys in every app", "Set the PC's level in YouTube and Instagram too, through $APP_NAME control"),
    SettingEntry(Group.Audio, "Share this phone's audio without asking", "Skips only $APP_NAME's question; Android's capture prompt and the microphone question always appear"),
    SettingEntry(Group.Appearance, "Add quick tile", "Turn $APP_NAME on or off from Quick Settings"),
    SettingEntry(Group.Appearance, "Add widget", "Send from the home screen"),
    SettingEntry(Group.Appearance, "Look", "Wallpaper colours (Android 12 and later) or Relay colours"),
    SettingEntry(Group.Appearance, "Lite mode", "No blur and no idle animation; turns on by itself when the phone needs it"),
    SettingEntry(Group.Appearance, "Theme", "System, Light or Dark"),
    SettingEntry(Group.Security, "Ask for unlock before sensitive actions", "Allowing, always-allow and pairing ask for your fingerprint or screen lock"),
    SettingEntry(Group.Security, "Ask to unlock before accepting a file", "Accept on a file's notification asks for your fingerprint or screen lock; needs the unlock above"),
    SettingEntry(Group.Security, "Make way for banking apps", "Switch off what $APP_NAME has on that banking apps often refuse"),
    SettingEntry(Group.Security, "Disconnect everything", "Close every connection, stop every share and turn every always allow off"),
    SettingEntry(Group.Background, APP_NAME, "Turn it on or off; off means your PC cannot reach this phone"),
    SettingEntry(Group.Background, "Your phone's background settings", "Your phone maker's settings that keep $APP_NAME running"),
    SettingEntry(Group.Background, "Keep running in background", "Let Android bring $APP_NAME back when memory is low"),
    SettingEntry(Group.About, "Keep logs", "Technical notes about connections and transfers, never your content"),
    SettingEntry(Group.About, "Log size", "How much space the daily logs use"),
    SettingEntry(Group.About, "Export logs", "Share a zip of the daily logs"),
    SettingEntry(Group.About, "Clear all logs", "Delete every daily log on this phone"),
    SettingEntry(Group.About, "Check for updates", "Look for a newer release of $APP_NAME"),
    SettingEntry(Group.About, "What's new", "What changed in this version"),
    SettingEntry(Group.About, "Help", "Pairing, connecting and sending"),
    SettingEntry(Group.About, "Licences", "The open source parts inside $APP_NAME"),
    SettingEntry(Group.About, "Report a problem", "Opens the project's issue page"),
)

/** Settings whose title or subtitle contains [query] (case-insensitive); a blank query matches nothing. */
fun searchSettings(query: String, entries: List<SettingEntry> = settingEntries): List<SettingEntry> {
    val q = query.trim()
    if (q.isEmpty()) return emptyList()
    return entries.filter { it.title.contains(q, ignoreCase = true) || it.subtitle.contains(q, ignoreCase = true) }
}

/** Whether the home screen should warn that phone notifications cannot reach the PC (switch on, Android access missing). */
fun notifyAccessMissing(notifyToPc: Boolean, access: Boolean): Boolean = notifyToPc && !access

/**
 * Where the settings screen is: the list ([page] null, optionally filtered by [query]), one group's page, or the page of
 * the paired PC [pc] above it. [sought] is the row a search hit leads to, by its title. [back] gives the previous place,
 * or null when Back should leave settings.
 */
data class SettingsNav(val page: Group? = null, val query: String = "", val pc: String? = null, val sought: String? = null) {
    val depth: Int get() = if (pc != null) 2 else if (page != null) 1 else 0

    fun open(g: Group, title: String? = null) = copy(page = g, pc = null, sought = title)
    fun back(): SettingsNav? = when {
        pc != null -> copy(pc = null)
        page != null -> copy(page = null, sought = null)
        query.isNotEmpty() -> copy(query = "")
        else -> null
    }
}

/** What the live one-line status of each group is built from; plain values so it is testable. */
data class StatusInput(
    val pairedNames: List<String> = emptyList(),
    val cameraAllowedCount: Int = 0,
    val controlAllowed: Boolean = false,
    val controlServiceOn: Boolean = false,
    val audioSkipAsk: Boolean = false,
    val notifyOn: Boolean = false,
    val notifyAccess: Boolean = false,
    val saveLabel: String = "",
    val themeName: String = "System",
    val clipboardAll: Boolean = false,
    val clipboardAny: Boolean = false,
    val unlock: Boolean = false,
    val running: Boolean = false,
    val unrestricted: Boolean = false,
    val version: String = "",
)

/** The live one-line status shown under a group's entry; falls back to nothing blank. */
fun statusLine(g: Group, s: StatusInput): String = when (g) {
    Group.Connection -> when (s.pairedNames.size) {
        0 -> "No PC paired"
        1 -> "Paired with ${s.pairedNames[0]}"
        else -> "Paired with ${s.pairedNames[0]} and ${s.pairedNames.size - 1} more"
    }
    Group.Camera -> if (s.cameraAllowedCount == 0) "Ask each time" else "${s.cameraAllowedCount} ${if (s.cameraAllowedCount == 1) "PC" else "PCs"} always allowed"
    Group.Screen -> when {
        !s.controlServiceOn -> "Control needs accessibility permission"
        s.controlAllowed -> "PC control allowed"
        else -> "PC control asks first"
    }
    Group.Audio -> if (s.audioSkipAsk) "Phone audio starts without $APP_NAME's question" else "Phone audio asks first"
    Group.Notifications -> when {
        !s.notifyOn -> "Off"
        !s.notifyAccess -> "On, needs notification access"
        else -> "On, showing on your PC"
    }
    Group.Files -> "Saving to ${s.saveLabel}"
    Group.Clipboard -> when {
        s.pairedNames.isEmpty() || !s.clipboardAny -> "Off"
        s.clipboardAll -> "Shared with your PC"
        else -> "On for some PCs"
    }
    Group.Appearance -> if (s.themeName == "System") "Light or dark with the system" else s.themeName
    Group.Security -> if (s.unlock) "Asks for your unlock" else "No unlock asked"
    Group.Background -> when {
        !s.running -> "$APP_NAME is off"
        s.unrestricted -> "$APP_NAME is on"
        else -> "$APP_NAME is on, but Android may stop it"
    }
    Group.About -> "Version ${s.version}"
}

/** Settings rows that act on a tap (no switch): each one either runs at once or asks first. */
enum class RowId { DisconnectEverything, ClearAllLogs, ExportLogs }

/** What a tap on a row does: run it, or ask first in a dialog (C2.4: a destructive action is always confirmed). */
sealed interface RowAction {
    data object Run : RowAction

    data class Confirm(val title: String, val body: String, val confirmText: String, val destructive: Boolean) : RowAction
}

/** The one rule for those rows. [logSize] is the size Clear all logs names (e.g. "1.2 MB"). */
fun rowAction(id: RowId, logSize: String = ""): RowAction = when (id) {
    RowId.DisconnectEverything -> RowAction.Confirm(
        title = "Disconnect everything?",
        body = "Every PC is disconnected, every share stops, every \"always allow\" is turned off and $APP_NAME stays off until you turn it on again.",
        confirmText = "Disconnect",
        destructive = true,
    )
    RowId.ClearAllLogs -> RowAction.Confirm(
        title = "Clear all logs?",
        body = "This deletes $logSize of logs from this phone. Nothing else is affected.",
        confirmText = "Clear",
        destructive = true,
    )
    RowId.ExportLogs -> RowAction.Run
}
