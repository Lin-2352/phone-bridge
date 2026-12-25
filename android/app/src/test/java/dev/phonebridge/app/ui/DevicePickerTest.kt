package dev.phonebridge.app.ui

import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.assertIsDisplayed
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.pb_ffi.PbPeer

class DevicePickerTest {
    private fun peer(id: String, name: String, fp: String = "ABCD1234") = PbPeer(id, name, fp)

    @Test
    fun default_comes_first() {
        val rows = pickerRows(
            peers = listOf(peer("a", "Alpha"), peer("b", "Bravo")),
            live = setOf("a", "b"),
            defaultId = "b",
        )
        assertEquals("b", rows.first().id)
        assertTrue(rows.first().isDefault)
    }

    @Test
    fun live_before_offline() {
        val rows = pickerRows(
            peers = listOf(peer("a", "Alpha"), peer("b", "Bravo")),
            live = setOf("b"),
            defaultId = null,
        )
        assertEquals(listOf("b", "a"), rows.map { it.id })
    }

    @Test
    fun ties_sort_by_name_ignoring_case() {
        val rows = pickerRows(
            peers = listOf(peer("1", "bravo"), peer("2", "Alpha"), peer("3", "charlie")),
            live = emptySet(),
            defaultId = null,
        )
        assertEquals(listOf("Alpha", "bravo", "charlie"), rows.map { it.label })
    }

    @Test
    fun duplicate_names_get_a_fingerprint_suffix() {
        val rows = pickerRows(
            peers = listOf(peer("1", "Pixel", "1A2B3C4D"), peer("2", "Pixel", "9Z8Y7X6W")),
            live = emptySet(),
            defaultId = null,
        )
        assertEquals(setOf("Pixel (1A2B)", "Pixel (9Z8Y)"), rows.map { it.label }.toSet())
    }

    @Test
    fun nicknames_label_the_rows_when_given() {
        val rows = pickerRows(
            peers = listOf(peer("a", "Alpha"), peer("b", "Bravo")),
            live = emptySet(),
            defaultId = null,
            names = mapOf("a" to "Desk"),
        )
        assertEquals(listOf("Bravo", "Desk"), rows.map { it.label })
    }

    @Test
    fun a_pc_that_is_away_never_says_when_it_was_last_seen() {
        val rows = pickerRows(
            peers = listOf(peer("a", "Alpha")),
            live = emptySet(),
            defaultId = null,
        )
        assertEquals("Not connected", rows.single().status)
    }
}

/** P12: more PCs than the screen holds, at large text. */
@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
@org.robolectric.annotation.ConscryptMode(org.robolectric.annotation.ConscryptMode.Mode.OFF)
@org.robolectric.annotation.Config(sdk = [34], qualifiers = "w412dp-h700dp-xhdpi")
class DevicePickerScrollTest {
    @get:org.junit.Rule
    val compose = androidx.compose.ui.test.junit4.createComposeRule()

    @Test
    fun the_last_pc_can_be_scrolled_to() {
        val rows = (1..14).map { PickerRow("$it", "PC $it", live = false, status = "Not connected", isDefault = false) }
        val app = androidx.test.core.app.ApplicationProvider.getApplicationContext<android.app.Application>()
        org.robolectric.Shadows.shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        compose.setContent {
            val density = androidx.compose.ui.platform.LocalDensity.current.density
            androidx.compose.runtime.CompositionLocalProvider(androidx.compose.ui.platform.LocalDensity provides androidx.compose.ui.unit.Density(density, 2f)) {
                RelayTheme { DevicePickerSheet(rows, onPick = {}, onDismiss = {}) }
            }
        }
        compose.onNodeWithText("PC 14").performScrollTo().assertIsDisplayed()
    }
}
