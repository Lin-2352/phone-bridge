package dev.phonebridge.app.devices

import android.content.Context
import android.os.Build
import android.provider.Settings

/** What the PC calls this phone: the name in Android's settings, or the model code when there is none. */
fun phoneName(context: Context): String = phoneName(
    runCatching { Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME) }.getOrNull(),
    Build.MODEL,
)

internal fun phoneName(chosen: String?, model: String?): String =
    chosen?.trim()?.ifEmpty { null } ?: model?.trim()?.ifEmpty { null } ?: "Android"
