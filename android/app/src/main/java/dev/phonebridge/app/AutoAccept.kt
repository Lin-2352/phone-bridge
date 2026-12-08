package dev.phonebridge.app

import android.app.KeyguardManager
import android.content.Context

/** "Always allow" (control, screen, camera, audio) never applies while the phone is locked (S4). */
fun shouldAutoAccept(alwaysAllowed: Boolean, keyguardLocked: Boolean): Boolean = alwaysAllowed && !keyguardLocked

/** Remote input reaches the phone only while it is unlocked and none of Relay's prompts is on screen. */
fun inputAllowed(keyguardLocked: Boolean, consentActive: Boolean): Boolean = !keyguardLocked && !consentActive

/**
 * Whether the notification's "Allow once" opens the question instead of answering. Before Android 12 an action can't
 * require the device unlock; with Relay's unlock gate on, the answer must pass that gate, which only the question has.
 */
fun allowActionOpensActivity(sdkInt: Int, gateOn: Boolean): Boolean = sdkInt < 31 || gateOn

/** Whether a notification button may answer: a yes never passes the unlock gate, however old the notification is. */
fun actionMayAnswer(accept: Boolean, gateOn: Boolean): Boolean = !accept || !gateOn

fun Context.keyguardLocked(): Boolean = getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == true
