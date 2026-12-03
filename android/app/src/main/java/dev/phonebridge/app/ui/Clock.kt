package dev.phonebridge.app.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay

/** How often the shared clock ticks while a screen is on. */
const val NOW_TICK_MS = 5_000L

/**
 * The wall clock Home and History share: it ticks every [NOW_TICK_MS] while the screen is started, and stops with it
 * (no polling in the background). "Last seen 5 min ago" moves on with it, and History's rows move to "Yesterday" after
 * midnight without a restart.
 */
@Composable
fun rememberNow(): State<Long> {
    val now = remember { mutableLongStateOf(System.currentTimeMillis()) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                now.longValue = System.currentTimeMillis()
                delay(NOW_TICK_MS)
            }
        }
    }
    return now
}
