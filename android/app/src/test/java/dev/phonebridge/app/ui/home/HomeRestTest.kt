package dev.phonebridge.app.ui.home

import android.content.Context
import android.os.Looper
import androidx.compose.runtime.Recomposer
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.PcLink
import dev.phonebridge.app.ui.RelayNavHost
import dev.phonebridge.app.ui.RelayTheme
import dev.phonebridge.app.ui.Tab
import dev.phonebridge.app.ui.ThemeChoice
import java.util.concurrent.atomic.AtomicInteger
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import org.robolectric.annotation.GraphicsMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** Home at rest does nothing: its clock redraws only a text that changed, and the node is never asked while drawing. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class HomeRestTest {
    @get:Rule
    val compose = createComposeRule()
    private val ctx: Context = ApplicationProvider.getApplicationContext()
    private val asked = AtomicInteger()
    private val checked = AtomicInteger()

    @Before
    fun a_paired_pc() {
        val info = android.app.ActivityManager.MemoryInfo().apply { totalMem = 8L shl 30 }
        shadowOf(ctx.getSystemService(android.app.ActivityManager::class.java)).setMemoryInfo(info)
        Bridge.node = object : PbNode(NoHandle) {
            private fun count() { if (Looper.myLooper() == Looper.getMainLooper()) asked.incrementAndGet() }
            override fun peers(): List<PbPeer> { count(); return listOf(PbPeer("a1", "Studio PC", "4f2a 91c0")) }
            override fun peerChanged(peerId: String): Boolean { count(); return false }
            override fun controlRefusedAt(): ULong { count(); if (Looper.myLooper() == Looper.getMainLooper()) checked.incrementAndGet(); return 0uL }
        }
        Bridge.pcsChanged(ctx)
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        compose.mainClock.autoAdvance = false
    }

    @After
    fun forget() {
        Bridge.node = null
        Bridge.pcsChanged(ctx)
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.links.value = emptyMap()
        Bridge.lastSeen.longValue = 0L
        ThemeChoice.look.intValue = 0
    }

    private fun changes() = Recomposer.runningRecomposers.value.sumOf { it.changeCount }

    private fun open(look: Int) {
        ThemeChoice.look.intValue = look
        compose.setContent { RelayTheme { RelayNavHost(Tab.Home) } }
        compose.mainClock.advanceTimeBy(3_000)
        compose.waitForIdle()
    }

    private fun rests(look: Int) {
        Bridge.links.value = mapOf("a1" to PcLink(LinkState.Connected))
        open(look)
        asked.set(0)
        val before = changes()
        compose.mainClock.advanceTimeBy(60_000)
        assertEquals("Home was composed again while nothing changed", before, changes())
        assertEquals("the node was asked on the drawing thread", 0, asked.get())
    }

    @Test
    fun the_relay_home_rests() = rests(look = 1)

    @Test
    fun the_native_home_rests() = rests(look = 0)

    /** The other half: "last seen" still moves on. */
    @Test
    fun last_seen_moves_on() {
        Bridge.links.value = mapOf("a1" to PcLink(LinkState.Away))
        Bridge.lastSeen.longValue = System.currentTimeMillis() - 7 * 60_000L
        open(look = 1)
        compose.onNodeWithText("last seen 7 min ago", substring = true).assertExists()
        Bridge.lastSeen.longValue = System.currentTimeMillis() - 9 * 60_000L
        compose.mainClock.advanceTimeBy(6_000)
        compose.onNodeWithText("last seen 9 min ago", substring = true).assertExists()
    }

    /** P8: the keyboard's movement moves the message box without composing the page again each frame. */
    @Test
    fun the_keyboard_moves_home_without_composing_it_again() {
        Bridge.links.value = mapOf("a1" to PcLink(LinkState.Connected))
        ThemeChoice.look.intValue = 1
        lateinit var view: android.view.View
        compose.setContent {
            view = androidx.compose.ui.platform.LocalView.current
            RelayTheme { RelayNavHost(Tab.Home) }
        }
        compose.mainClock.advanceTimeBy(3_000)
        fun keyboard(px: Int) {
            compose.runOnUiThread {
                androidx.core.view.ViewCompat.dispatchApplyWindowInsets(
                    view,
                    androidx.core.view.WindowInsetsCompat.Builder()
                        .setInsets(androidx.core.view.WindowInsetsCompat.Type.ime(), androidx.core.graphics.Insets.of(0, 0, 0, px))
                        .build(),
                )
                androidx.compose.runtime.snapshots.Snapshot.sendApplyNotifications()
            }
            compose.mainClock.advanceTimeBy(500)
        }
        fun boxTop() = compose.onNode(androidx.compose.ui.test.hasSetTextAction()).fetchSemanticsNode().boundsInRoot.top
        keyboard(400)
        val top = boxTop()
        val before = changes()
        keyboard(500)
        keyboard(600)
        org.junit.Assert.assertTrue("the box rides on the keyboard: $top then ${boxTop()}", boxTop() < top - 100)
        assertEquals("Home was composed again while the keyboard moved", before, changes())
    }

    /** P9: what Home asks the person to fix is read away from the drawing thread, the first time too. */
    @Test
    fun the_first_check_of_home_is_not_on_the_drawing_thread() {
        Bridge.links.value = mapOf("a1" to PcLink(LinkState.Connected))
        open(look = 1)
        assertEquals(0, checked.get())
    }
}
