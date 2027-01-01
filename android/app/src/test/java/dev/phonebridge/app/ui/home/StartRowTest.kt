package dev.phonebridge.app.ui.home

import android.content.Context
import android.os.Looper
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.LinkState
import dev.phonebridge.app.PcLink
import dev.phonebridge.app.ui.RelayTheme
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
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbInput
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer
import uniffi.pb_ffi.PbStart

private val ALL = listOf("Phone audio", "PC audio", "Screen", "Camera", "Lock PC")

/** The row of starts under the PC's name: lit from what really runs, and gone for a PC that cannot be asked. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34], qualifiers = "w412dp-h900dp-xhdpi")
class StartRowTest {
    @get:Rule
    val compose = createComposeRule()
    private val ctx: Context = ApplicationProvider.getApplicationContext()
    private val calls = java.util.Collections.synchronizedList(ArrayList<String>())
    private var caps = setOf("start-here", "lock-pc")
    private var refuse = false
    private val sessions = mutableStateOf<List<LiveSession>>(emptyList())

    @Before
    fun a_connected_pc() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("a1", "Desk PC", "f1"))
            override fun peerSupports(peerId: String, capability: String) = capability in caps
            override suspend fun startHere(peerId: String, what: PbStart) {
                calls += "start $what"
                if (refuse) throw PbException.Failed("declined")
            }
            override suspend fun lockPc(peerId: String) { calls += "lock" }
            override suspend fun startInput(peerId: String): PbInput {
                if (refuse) throw PbException.Failed("declined")
                return object : PbInput(NoHandle) {
                    override fun key(scancode: UShort, pressed: Boolean): Boolean { calls += "key $scancode $pressed"; return true }
                    override fun destroy() { calls += "end" }
                }
            }
        }
        Bridge.pcsChanged(ctx)
        Bridge.running.value = true
        Bridge.nodeReady.value = true
        link(LinkState.Connected)
    }

    @After
    fun forget() {
        PhoneStarts.clear()
        Bridge.node = null
        Bridge.pcsChanged(ctx)
        Bridge.running.value = false
        Bridge.nodeReady.value = false
        Bridge.links.value = emptyMap()
    }

    private fun link(state: LinkState) {
        Bridge.links.value = mapOf("a1" to PcLink(state))
    }

    private fun session(kind: SessionKind, pc: String = "a1") = LiveSession(kind, "Desk PC", waiting = false, peerId = pc) { calls += "stop $kind" }

    private fun show() = compose.setContent { RelayTheme { StartRow(sessions.value) } }

    private fun count(text: String) = compose.onAllNodes(androidx.compose.ui.test.hasText(text, substring = true)).fetchSemanticsNodes().size

    private fun tap(label: String) {
        compose.onNodeWithText(label).performClick()
        shadowOf(Looper.getMainLooper()).idle()
        compose.waitForIdle()
    }

    private fun awaitCall(call: String) = compose.waitUntil(5_000) { shadowOf(Looper.getMainLooper()).idle(); call in calls }

    @Test fun a_connected_pc_shows_the_five_and_a_tap_starts_or_stops_what_really_runs() {
        show()
        ALL.forEach { assertEquals(it, 1, count(it)) }
        tap("Screen")
        awaitCall("start SCREEN")
        sessions.value = listOf(session(SessionKind.Screen))
        compose.waitForIdle()
        tap("Screen")
        assertEquals(listOf("start SCREEN", "stop Screen"), calls.toList())
        // Stopped from either side: the session is gone, and the next tap starts again.
        sessions.value = emptyList()
        compose.waitForIdle()
        tap("Screen")
        compose.waitUntil(5_000) { calls.count { it == "start SCREEN" } == 2 }
    }

    @Test fun a_share_with_another_pc_neither_lights_nor_stops_from_this_row() {
        sessions.value = listOf(session(SessionKind.Screen, pc = "b2"))
        show()
        tap("Screen")
        awaitCall("start SCREEN")
        assertEquals(listOf("start SCREEN"), calls.toList())
    }

    @Test fun a_no_on_the_pc_ends_the_wait_and_says_so() {
        show()
        tap("PC audio")
        awaitCall("start PC_AUDIO")
        PhoneStarts.refused("a1", "Desk PC")
        compose.waitForIdle()
        assertEquals(0, count("Waiting for a yes"))
        assertEquals(1, count("Desk PC did not say yes"))
    }

    @Test fun a_lost_link_leaves_only_what_still_runs() {
        sessions.value = listOf(session(SessionKind.Camera))
        link(LinkState.Away)
        show()
        assertEquals(1, count("Camera"))
        listOf("Phone audio", "PC audio", "Screen", "Lock PC").forEach { assertEquals(it, 0, count(it)) }
        sessions.value = emptyList()
        compose.waitForIdle()
        assertEquals(0, count("Camera"))
    }

    @Test fun an_older_pc_shows_no_buttons_and_says_where_to_start() {
        caps = emptySet()
        show()
        ALL.forEach { assertEquals(it, 0, count(it)) }
        assertEquals(1, count("Start screen, camera and audio on Desk PC"))
    }

    @Test fun pc_audio_waits_for_the_pc_and_never_reads_as_playing() {
        show()
        tap("PC audio")
        awaitCall("start PC_AUDIO")
        assertEquals(1, count("Waiting for a yes on Desk PC"))
        assertEquals(1, count("Play PC audio without asking"))
        assertEquals(0, count("Playing"))
        // Another PC's sound is not the answer.
        PhoneStarts.pcAudioAnswered("b2")
        compose.waitForIdle()
        assertEquals(1, count("Waiting for a yes"))
        PhoneStarts.pcAudioAnswered("a1")
        compose.waitForIdle()
        assertEquals(0, count("Waiting for a yes"))
    }

    @Test fun a_refused_start_says_so_and_stops_waiting() {
        refuse = true
        show()
        tap("PC audio")
        compose.waitUntil(5_000) { shadowOf(Looper.getMainLooper()).idle(); count("Desk PC can't start that now") == 1 }
        assertEquals(0, count("Waiting for a yes"))
    }

    @Test fun lock_says_what_the_pc_answered() {
        show()
        tap("Lock PC")
        compose.waitUntil(5_000) { shadowOf(Looper.getMainLooper()).idle(); count("Desk PC locked") == 1 }
    }

    @Test fun play_pause_is_one_key_press_in_a_session_that_ends_after_it() {
        show()
        PhoneStarts.playPause("a1", "Desk PC")
        awaitCall("end")
        assertEquals(listOf("key 57378 true", "key 57378 false", "end"), calls.toList())
        refuse = true
        PhoneStarts.playPause("a1", "Desk PC")
        compose.waitUntil(5_000) { shadowOf(Looper.getMainLooper()).idle(); count("Let my phone control this PC") == 1 }
    }

    @Test fun at_a_usual_width_the_five_share_one_line() {
        show()
        assertEquals(1, ALL.map { compose.onNodeWithText(it).fetchSemanticsNode().boundsInRoot.top }.distinct().size)
    }

    @Test
    @Config(qualifiers = "w320dp-h800dp-xhdpi", fontScale = 2f)
    fun at_narrow_width_and_large_text_every_button_wraps_into_view_and_is_48_dp_high() {
        show()
        ALL.forEach {
            compose.onNodeWithText(it).assertIsDisplayed().assertHeightIsAtLeast(48.dp).assertWidthIsAtLeast(48.dp)
        }
    }
}
