package dev.phonebridge.app.ui.timeline

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import dev.phonebridge.app.Texts
import dev.phonebridge.app.Timeline
import dev.phonebridge.app.TlEntry

/** The history as a screen may show it ([dev.phonebridge.app.ShownTexts.screen]). Every screen reads it through this. */
@Composable
fun shownEntries(): List<TlEntry> {
    val stored by Timeline.entries.collectAsState()
    // With "Show message text" on, the texts are opened off the UI thread and then shown.
    LaunchedEffect(stored, Texts.all) {
        if (!Texts.all) return@LaunchedEffect
        Texts.fill(stored.filter(Texts::closed).mapNotNull { e -> Timeline.openText(e)?.let { e to it } })
    }
    val shown by remember(stored) { derivedStateOf { stored.map(Texts::screen) } }
    return shown
}
