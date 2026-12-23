package dev.phonebridge.app

import android.app.Application
import android.content.Intent
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.ui.TAB_EXTRA
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** While the service Relay asked for is still on its way, the screens say "Starting", not "Relay is off". */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class StartingShownTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    @Before
    fun relay_is_on_but_its_service_is_not_up_yet() {
        val info = android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 }
        shadowOf(app.getSystemService(android.app.ActivityManager::class.java)).setMemoryInfo(info)
        Prefs(app).enabled = true
        Bridge.node = null
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.startingSince = 0L
    }

    @After
    fun forget() {
        Bridge.startingSince = 0L
    }

    private fun shows(text: String) = compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun open(tab: String) {
        Robolectric.buildActivity(MainActivity::class.java, Intent(app, MainActivity::class.java).putExtra(TAB_EXTRA, tab)).setup()
        compose.waitForIdle()
    }

    @Test
    fun home_reads_starting() {
        open("home")
        assertFalse("Relay is on: Home must not call it off", shows("is off"))
        assertTrue(shows("Starting\u2026"))
    }

    @Test
    fun remote_reads_starting() {
        open("remote")
        assertFalse("Relay is on: Remote must not call it off", shows("is off"))
        assertTrue(shows("Starting\u2026"))
    }
}
