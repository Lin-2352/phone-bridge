package dev.phonebridge.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** With the keys lost a start can only fail: every "Turn on" opens Relay, where the reset is, instead. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class IdentityLostSwitchTest {
    private val app = RuntimeEnvironment.getApplication()

    @Test fun turning_on_opens_relay_and_starts_nothing() {
        Prefs(app).enabled = false
        Prefs(app).identityLost = true
        setBridgeEnabled(app, true)
        assertFalse(Prefs(app).enabled)
        assertEquals(null, shadowOf(app).nextStartedService)
        assertEquals(MainActivity::class.java.name, shadowOf(app).nextStartedActivity.component?.className)
        Prefs(app).identityLost = false
    }
}
