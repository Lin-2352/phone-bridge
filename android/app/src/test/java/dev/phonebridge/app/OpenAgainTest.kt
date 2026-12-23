package dev.phonebridge.app

import android.content.Intent
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** Bug 6: "Open Relay to try again" did nothing while the app was still in memory. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class OpenAgainTest {
    private val app = RuntimeEnvironment.getApplication()

    @org.junit.Before fun overlays() = shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")

    @After fun clean() { Bridge.running.value = false }

    private fun started() = generateSequence { shadowOf(app).nextStartedService }.count { it.component?.className == PbService::class.java.name }

    @Test fun coming_back_to_the_app_starts_relay_again() {
        ActivityScenario.launch<MainActivity>(Intent(app, MainActivity::class.java)).use { s ->
            assertEquals(1, started())
            s.moveToState(Lifecycle.State.CREATED)
            s.moveToState(Lifecycle.State.RESUMED)
            assertEquals("it had stopped", 1, started())
            Bridge.running.value = true
            s.moveToState(Lifecycle.State.CREATED)
            s.moveToState(Lifecycle.State.RESUMED)
            assertEquals("it runs", 0, started())
        }
    }
}
