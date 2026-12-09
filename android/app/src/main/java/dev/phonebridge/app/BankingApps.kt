package dev.phonebridge.app

/*
 * "Make way for banking apps". Banks decide for themselves what they refuse to run beside; Relay hides nothing from
 * them. This only switches off what Relay itself has on that they commonly object to, and names what the person
 * would have to switch off in Android's own settings.
 */

fun relayThingsOn(control: Boolean, keepControl: Boolean, volumeKeys: Boolean, copiesRightAway: Boolean): List<String> =
    listOfNotNull(
        "$APP_NAME control".takeIf { control },
        "Keep Control on between sessions".takeIf { keepControl },
        "Volume keys in every app".takeIf { volumeKeys },
        "Send copies right away".takeIf { copiesRightAway },
    )

fun phoneThingsOn(usbDebugging: Boolean, developerOptions: Boolean, overlay: Boolean): List<String> =
    listOfNotNull(
        "USB debugging".takeIf { usbDebugging },
        "Developer options".takeIf { developerOptions },
        "Display over other apps for $APP_NAME".takeIf { overlay },
    )

fun bankingLine(relay: List<String>, phone: List<String>): String {
    val ours = when (relay.size) {
        0 -> "Nothing of $APP_NAME's is on that banking apps usually object to"
        1 -> "On now: ${relay[0]}. Tap to switch it off"
        else -> "On now: ${relay.joinToString()}. Tap to switch them off"
    }
    return if (phone.isEmpty()) ours else "$ours. Only you can switch off: ${phone.joinToString()}"
}
