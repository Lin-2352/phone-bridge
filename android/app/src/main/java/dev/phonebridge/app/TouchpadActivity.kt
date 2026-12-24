package dev.phonebridge.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import dev.phonebridge.app.ui.RelayPage
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.ThemeChoice
import dev.phonebridge.app.ui.loadFrom
import dev.phonebridge.app.ui.remote.TouchpadPad

/**
 * Thin host for [TouchpadPad], so existing shortcuts and tiles still open the touchpad full-screen.
 * The pad holds the input session while this activity is started.
 */
class TouchpadActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        ThemeChoice.loadFrom(Prefs(this))
        setContent {
            RelayTheme {
                RelayPage { TouchpadPad("Touchpad", onBack = { finish() }) }
            }
        }
    }
}
