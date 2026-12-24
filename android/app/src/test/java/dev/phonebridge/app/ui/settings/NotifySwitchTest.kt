package dev.phonebridge.app.ui.settings

import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onFirst
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.Pcs
import dev.phonebridge.app.ui.RelayTheme
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** The switch says what happens: without notification access nothing reaches the PC, so it is not on. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class NotifySwitchTest {
    @get:Rule
    val compose = createComposeRule()

    @After
    fun unpair() {
        Bridge.pcs.value = Pcs()
    }

    @Test
    fun off_until_android_gives_access() {
        Bridge.pcs.value = Pcs(listOf(uniffi.pb_ffi.PbPeer("pc", "Studio PC", "4f2a 91c0")), mapOf("pc" to "Studio PC"), "pc")
        compose.setContent { RelayTheme { NotificationsPage() } }
        compose.onAllNodes(isToggleable()).onFirst().assertIsOff()
    }

    @Test
    fun a_pcs_own_page_says_the_same() {
        compose.setContent { RelayTheme { androidx.compose.foundation.layout.Column { PcShares("pc") } } }
        compose.onAllNodes(isToggleable())[1].assertIsOff()
    }
}
