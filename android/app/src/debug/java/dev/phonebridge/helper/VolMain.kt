package dev.phonebridge.helper

import android.media.AudioPlaybackConfiguration
import android.os.IBinder

/**
 * Debug only, a throwaway spike and not a feature: run as the shell user, can each player's own volume be set?
 * `CLASSPATH=<Relay's apk> app_process / dev.phonebridge.helper.VolMain list | set <piid> <0..1>`
 * The shell user may list every player with its handle (MODIFY_AUDIO_ROUTING); a normal app gets a list without
 * them. Android multiplies the app's own volume by the value set here, for that player only, until the app makes a
 * new player. Prints numbers and kinds (uids), never an app's name.
 */
object VolMain {
    @JvmStatic
    fun main(args: Array<String>) {
        val binder = Class.forName("android.os.ServiceManager").getMethod("getService", String::class.java).invoke(null, "audio")
        val audio = Class.forName("android.media.IAudioService\$Stub").getMethod("asInterface", IBinder::class.java).invoke(null, binder)!!
        @Suppress("UNCHECKED_CAST")
        val players = audio.javaClass.getMethod("getActivePlaybackConfigurations").invoke(audio) as List<AudioPlaybackConfiguration>
        when (args.getOrNull(0)) {
            "list" -> players.forEach { println(it.toString().replace(Regex("(tags|bundle)=\\S*"), "")) }
            "set" -> {
                val piid = args[1].toInt()
                val vol = args[2].toFloat().coerceIn(0f, 1f)
                val player = players.firstOrNull { it.javaClass.getMethod("getPlayerInterfaceId").invoke(it) == piid }
                val handle = player?.javaClass?.getMethod("getPlayerProxy")?.invoke(player)
                if (handle == null) {
                    println("no handle for piid=$piid (player found: ${player != null})")
                } else {
                    handle.javaClass.getMethod("setVolume", Float::class.javaPrimitiveType).invoke(handle, vol)
                    println("set piid=$piid vol=$vol")
                }
            }
            else -> println("usage: list | set <piid> <0..1>")
        }
    }
}
