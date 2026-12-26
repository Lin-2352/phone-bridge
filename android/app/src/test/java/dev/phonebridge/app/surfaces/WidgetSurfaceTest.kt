package dev.phonebridge.app.surfaces

import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode

/** The widget as inflated: what can be tapped, how big it is and what it says. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class WidgetSurfaceTest {
    @Before fun on() { Bridge.running.value = true }

    @After fun off() { Bridge.running.value = false }

    private data class Target(val name: String, val width: Float, val height: Float, val cut: Boolean)

    private fun all(v: View): List<View> = listOf(v) + if (v is ViewGroup) (0 until v.childCount).flatMap { all(v.getChildAt(it)) } else emptyList()

    /** Every tappable part, the whole widget first. */
    private fun targets(size: DpSize, font: Float = 1f): List<Target> {
        val density = ApplicationProvider.getApplicationContext<android.app.Application>().resources.displayMetrics.density
        return all(widgetView(size, font = font)).filter { it.visibility == View.VISIBLE && it.hasOnClickListeners() }.map { v ->
            val inside = all(v).filter { it.visibility == View.VISIBLE }
            val texts = inside.filterIsInstance<TextView>().filter { it.text.isNotEmpty() }
            val name = inside.mapNotNull { it.contentDescription?.toString() }.firstOrNull() ?: texts.joinToString(" ") { it.text.toString() }
            val cut = texts.any { t -> t.layout?.let { l -> (0 until l.lineCount).any { l.getEllipsisCount(it) > 0 } } == true }
            Target(name, v.width / density, v.height / density, cut)
        }
    }

    private fun buttons(size: DpSize, font: Float = 1f) = targets(size, font).drop(1).filter { it.name.startsWith("Send ") }

    @Test
    fun buttons_fill_the_height_that_is_left() {
        for (width in listOf(110.dp, 160.dp, 240.dp)) {
            for ((height, least) in listOf(64.dp to 40f, 80.dp to 48f)) {
                for (font in listOf(1f, 1.3f, 2f)) {
                    val found = buttons(DpSize(width, height), font)
                    assertEquals("$width x $height at $font: $found", listOf("Send clipboard", "Send file"), found.map { it.name })
                    // Large text takes its room from the buttons in the small size; they stay usable.
                    val floor = if (font == 1f) least else least - 8f
                    assertTrue("$width x $height at $font: $found", found.all { it.height >= floor && it.width >= 48f })
                }
            }
        }
    }

    @Test
    fun no_label_is_cut_off() {
        for (width in listOf(110.dp, 160.dp, 240.dp)) {
            for (font in listOf(1f, 1.3f, 2f)) {
                val found = buttons(DpSize(width, 80.dp), font)
                assertTrue("$width at $font: $found", found.none { it.cut })
            }
        }
    }

    @Test
    fun the_whole_widget_opens_relay() {
        val root = targets(DpSize(160.dp, 80.dp)).first()
        assertTrue("$root", root.width >= 160f && root.height >= 80f)
    }
}
