package dev.phonebridge.app.ui.settings

import android.app.Application
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.BridgeTileService
import dev.phonebridge.app.Prefs
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.widget.RelayWidgetReceiver
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode

/** "Add quick tile" and "Add widget" are offered only while that thing is not there yet. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class AddRowsTest {
    @get:Rule
    val compose = createComposeRule()

    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    private fun rows(title: String, count: Int) = compose.onAllNodesWithText(title, useUnmergedTree = true).assertCountEquals(count)

    private fun show() = compose.setContent { RelayTheme { Column { AddRows() } } }

    @Test
    fun android_says_when_the_tile_comes_and_goes() {
        val tile = Robolectric.buildService(BridgeTileService::class.java).create().get()
        assertFalse(Prefs(app).tileAdded)
        tile.onTileAdded()
        assertTrue(Prefs(app).tileAdded)
        tile.onTileRemoved()
        assertFalse(Prefs(app).tileAdded)
        // A tile added before Relay noted it: it listens, so it is there.
        tile.onStartListening()
        assertTrue(Prefs(app).tileAdded)
    }

    @Test
    fun the_tile_is_offered_while_it_is_not_there() {
        show()
        rows("Add quick tile", 1)
    }

    @Test
    fun a_tile_that_is_there_is_not_offered() {
        Prefs(app).tileAdded = true
        show()
        rows("Add quick tile", 0)
    }

    @Test
    @Config(sdk = [30])
    fun android_12_and_older_cannot_be_asked_for_a_tile() {
        show()
        rows("Add quick tile", 0)
    }

    @Test
    fun a_widget_that_is_there_is_not_offered() {
        val manager = AppWidgetManager.getInstance(app)
        shadowOf(manager).setRequestPinAppWidgetSupported(true)
        val widget = ComponentName(app, RelayWidgetReceiver::class.java)
        shadowOf(manager).addBoundWidget(7, android.appwidget.AppWidgetProviderInfo().apply { provider = widget })
        assertEquals(listOf(7), manager.getAppWidgetIds(widget).toList())
        show()
        rows("Add widget", 0)
    }

    @Test
    fun the_widget_is_offered_while_there_is_none() {
        shadowOf(AppWidgetManager.getInstance(app)).setRequestPinAppWidgetSupported(true)
        show()
        rows("Add widget", 1)
    }

    @Test
    fun search_leaves_out_a_row_that_is_not_drawn() {
        shadowOf(AppWidgetManager.getInstance(app)).setRequestPinAppWidgetSupported(true)
        assertEquals(emptySet<String>(), hiddenAddRows(app))
        Prefs(app).tileAdded = true
        assertEquals(setOf("Add quick tile"), hiddenAddRows(app))
    }
}
