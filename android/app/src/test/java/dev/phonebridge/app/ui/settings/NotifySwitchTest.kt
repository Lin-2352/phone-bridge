package dev.phonebridge.app.ui.settings

import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Pcs
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.ui.RelayTheme
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/**
 * Wanted, but Android gives no access yet: nothing reaches the PC, so the switch is not on,
 * the row says why, and "Not now" takes the wish back.
 */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class NotifySwitchTest {
    @get:Rule
    val compose = createComposeRule()

    private val prefs get() = Prefs(ApplicationProvider.getApplicationContext())

    @Before
    fun pairedAndWanted() {
        Bridge.pcs.value = Pcs(listOf(uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        // As the service keeps it at every start and pairing: the list the all-PCs switches write to.
        prefs.rememberPaired(listOf("pc"))
        prefs.notifyToPc = true
    }

    @After
    fun unpair() {
        Bridge.pcs.value = Pcs()
    }

    private fun says() = compose.onAllNodesWithText("Needs notification access", substring = true, useUnmergedTree = true)

    @Test
    fun off_until_android_gives_access_and_can_be_taken_back() {
        // In a column as on the screen: the page is several cards, which would otherwise lie on one another.
        compose.setContent { RelayTheme { androidx.compose.foundation.layout.Column { NotificationsPage() } } }
        compose.onAllNodes(isToggleable()).onFirst().assertIsOff()
        says().onFirst().assertExists()
        compose.onNodeWithText("Not now").performClick()
        compose.waitForIdle()
        assertFalse(prefs.notifyToPc)
        says().fetchSemanticsNodes().let { assert(it.isEmpty()) }
    }

    @Test
    fun a_pcs_own_page_says_the_same() {
        compose.setContent { RelayTheme { androidx.compose.foundation.layout.Column { PcShares("pc") } } }
        compose.onAllNodes(isToggleable())[1].assertIsOff()
        says().onFirst().assertExists()
        compose.onNodeWithText("Not now").performClick()
        compose.waitForIdle()
        assertFalse(prefs.pcFlag("pc", "notifications"))
    }
}
