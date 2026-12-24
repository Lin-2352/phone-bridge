package dev.phonebridge.app.ui

import android.app.ActivityManager
import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Radius
import dev.phonebridge.app.ui.components.LensSource
import dev.phonebridge.app.ui.components.LocalLit
import dev.phonebridge.app.ui.components.LocalWall
import dev.phonebridge.app.ui.components.Mood
import dev.phonebridge.app.ui.components.Part
import dev.phonebridge.app.ui.components.RelayTopBar
import dev.phonebridge.app.ui.components.Tier
import dev.phonebridge.app.ui.components.glassOn
import dev.phonebridge.app.ui.components.lensSource
import dev.phonebridge.app.ui.components.pane
import dev.phonebridge.app.ui.components.rememberWall
import dev.phonebridge.app.ui.components.shadows
import dev.phonebridge.app.ui.components.wallpaper
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode

/** The glass as it is drawn: what the numbers in [FrostTest] cannot show. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class GlassTest {
    @get:Rule val compose = createComposeRule()

    /** The test phone's 0 bytes of memory would draw every screen in Lite mode. */
    @Before
    fun enough_memory() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.getSystemService(ActivityManager::class.java)).setMemoryInfo(ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 })
        ThemeChoice.look.intValue = 1
        ThemeChoice.liteForced.value = false
    }

    private fun onWallpaper(content: @Composable () -> Unit) = compose.setContent {
        RelayTheme {
            val wall = rememberWall(Mood.On, isDark())
            CompositionLocalProvider(LocalLit provides true, LocalWall provides wall) {
                Box(Modifier.fillMaxSize().wallpaper(wall)) { content() }
            }
        }
    }

    /** A day in History is one card although each row draws its own piece of it. */
    @Test
    fun the_edge_of_a_card_does_not_change_where_two_rows_meet() {
        ThemeChoice.mode.intValue = 2
        lateinit var view: View
        onWallpaper {
            view = LocalView.current
            Column(Modifier.padding(24.dp)) {
                for ((part, high) in listOf(Part.Top to 56.dp, Part.Middle to 64.dp, Part.Bottom to 64.dp)) Box(Modifier.size(300.dp, high).pane(Radius.hero, part = part))
            }
        }
        // Two pixels to a dp: the card's outermost column on each side, just above and just below each seam.
        compose.waitForIdle()
        val seen = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(seen)) }
        for (seam in listOf(48 + 112, 48 + 112 + 128)) for (x in listOf(48, 48 + 599)) {
            val (above, below) = Color(seen.getPixel(x, seam - 2)) to Color(seen.getPixel(x, seam + 1))
            val step = maxOf(abs(above.red - below.red), abs(above.green - below.green), abs(above.blue - below.blue))
            assertTrue("at $x, $seam: $above, then $below", step < 0.02f)
        }
    }

    /** The tab bar folds away under a keyboard, a little lower in every frame. */
    @Test
    fun a_pane_that_folds_away_keeps_one_shadow_picture() {
        val high = mutableStateOf(64.dp)
        lateinit var view: View
        onWallpaper {
            view = LocalView.current
            Box(Modifier.padding(24.dp).size(300.dp, high.value).pane(Radius.hero, Tier.Floating))
        }
        fun draw(): Int {
            compose.waitForIdle()
            compose.runOnUiThread { view.draw(Canvas(Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888))) }
            return shadows.size
        }
        val kept = draw()
        for (h in 56 downTo 8 step 8) {
            high.value = h.dp
            assertEquals("$h dp high", kept, draw())
        }
    }

    /** A menu opens at the end of the place its button stands in: in the whole head that is the wrong side of the page. */
    @Test
    fun the_buttons_of_a_head_have_a_place_of_their_own() {
        var wide = 0
        onWallpaper { RelayTopBar("History") { Box(Modifier.size(48.dp).onGloballyPositioned { wide = it.parentLayoutCoordinates!!.size.width }) } }
        compose.waitForIdle()
        assertEquals("two pixels to a dp", 96, wide)
    }

    /** The row says "No blur": Lite mode has the plain look, with no wallpaper and solid cards. */
    @Test
    fun lite_mode_has_no_glass() {
        var glass: Boolean? = null
        compose.setContent { RelayTheme { RelayPage { glass = glassOn() } } }
        compose.waitForIdle()
        assertEquals(true, glass)
        ThemeChoice.liteForced.value = true
        compose.waitForIdle()
        assertEquals("in Lite mode", false, glass)
        ThemeChoice.liteForced.value = false
    }

    /** While one page goes and the next comes both are there; the one that goes must not take the other from the bar. */
    @Test
    fun the_bar_keeps_the_page_that_came() {
        val source = LensSource()
        val old = mutableStateOf(true)
        val new = mutableStateOf(false)
        onWallpaper {
            if (old.value) Box(Modifier.size(100.dp).lensSource(source))
            if (new.value) Box(Modifier.size(100.dp).lensSource(source))
        }
        compose.waitForIdle()
        assertNotNull(source.page)
        new.value = true
        compose.waitForIdle()
        old.value = false
        compose.waitForIdle()
        assertNotNull("the page that came is still under the bar", source.page)
    }
}
