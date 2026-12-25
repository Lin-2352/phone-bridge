package dev.phonebridge.app.ui.pairing

import android.content.Intent
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.MainActivity
import dev.phonebridge.app.Prefs
import kotlinx.coroutines.CompletableDeferred
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** Pairing carries on when the window it began in is made anew, and turns Relay on when it has to. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class PairingFlowTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val app = RuntimeEnvironment.getApplication()

    @org.junit.Before fun overlays() = org.robolectric.Shadows.shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")

    /** A start another test asked for (a tap starts the service) must not read as this one's. */
    @org.junit.Before fun no_start_pending() { Bridge.startingSince = 0L }

    @After fun clean() {
        PairingFlow.cancel()
        PairingFlow.phase.value = PairPhase.Idle
        PairingFlow.added.value = null
        Bridge.sas.value = null
        Bridge.node = null
        Bridge.running.value = false
        Bridge.startingSince = 0
    }

    @Test fun turning_the_phone_does_not_drop_the_answer() {
        val onPc = CompletableDeferred<String>()
        var paired = emptyList<PbPeer>()
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = paired
            override fun setClipboardPeers(peers: List<String>) {}
            override fun setClipboardSync(on: Boolean) {}
            override fun setNotifyPeers(peers: List<String>) {}
            override fun setAutoAcceptPeers(peers: List<String>) {}
            override suspend fun confirmPairing(accept: Boolean): String = onPc.await()
        }
        Bridge.sas.value = "482913"
        ActivityScenario.launch<MainActivity>(Intent(app, MainActivity::class.java)).use { s ->
            compose.onNodeWithText("Yes, it matches").performClick()
            compose.waitUntil { PairingFlow.phase.value == PairPhase.Confirming }
            s.recreate()
            paired = listOf(PbPeer("pc", "Studio", "f1"))
            onPc.complete("Studio")
            compose.waitUntil(5_000) { PairingFlow.phase.value == PairPhase.Idle }
            compose.waitUntil(5_000) { Bridge.pcs.value.peers.map { it.id } == listOf("pc") }
            // A new PC starts with everything off, and the phone asks what to share.
            compose.waitUntil(5_000) { compose.onAllNodesWithText("Paired with Studio").fetchSemanticsNodes().isNotEmpty() }
            assertFalse(Prefs(app).pcFlag("pc", "clipboard_sync"))
            compose.onNodeWithText("Show phone notifications").performClick()
            assertTrue(Prefs(app).pcFlag("pc", "notifications"))
            compose.onNodeWithText("Done").performClick()
            compose.waitUntil(5_000) { PairingFlow.added.value == null }
        }
    }

    @Test fun a_second_tap_on_the_answer_does_nothing() {
        var asked = 0
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = emptyList<PbPeer>()
            override suspend fun confirmPairing(accept: Boolean): String { asked++; throw uniffi.pb_ffi.PbException.Failed("no pairing") }
        }
        Bridge.sas.value = "482913"
        kotlinx.coroutines.runBlocking { PairingFlow.confirm(app, false); PairingFlow.confirm(app, true) }
        org.junit.Assert.assertEquals(1, asked)
        org.junit.Assert.assertEquals(PairPhase.Idle, PairingFlow.phase.value)
    }

    @Test fun turning_the_phone_keeps_the_page_for_a_pasted_code() {
        fun mode(a: dev.phonebridge.app.ScanActivity) = a.javaClass.getDeclaredMethod("getMode").apply { isAccessible = true }.invoke(a)!!.toString()
        ActivityScenario.launch(dev.phonebridge.app.ScanActivity::class.java).use { s ->
            s.onActivity { it.javaClass.getDeclaredMethod("pasteInstead").apply { isAccessible = true }.invoke(it) }
            compose.onNodeWithText("Starts with pb1:").performTextInput("pb1:half")
            s.recreate()
            s.onActivity { org.junit.Assert.assertEquals("Paste", mode(it)) }
            compose.onNodeWithText("pb1:half").assertExists()
        }
    }

    @Test fun a_scan_with_relay_off_turns_it_on() {
        Prefs(app).enabled = false
        PairingFlow.start(app, "pb1:x")
        assertTrue(Prefs(app).enabled)
        assertTrue(PairingFlow.phase.value is PairPhase.Joining)
    }

    /** P11: Back calls the waiting off. */
    @Test fun back_cancels_the_wait_for_the_pc() {
        PairingFlow.phase.value = PairPhase.Joining(android.os.SystemClock.elapsedRealtime())
        ActivityScenario.launch<MainActivity>(Intent(app, MainActivity::class.java)).use {
            compose.waitUntil(5_000) { compose.onAllNodesWithText("Pairing with your PC…").fetchSemanticsNodes().isNotEmpty() }
            compose.runOnUiThread { (org.robolectric.shadows.ShadowDialog.getLatestDialog() as androidx.activity.ComponentDialog).onBackPressedDispatcher.onBackPressed() }
            compose.waitUntil(5_000) { PairingFlow.phase.value == PairPhase.Idle }
        }
    }
}
