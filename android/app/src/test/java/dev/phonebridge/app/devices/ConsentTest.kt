package dev.phonebridge.app.devices

import dev.phonebridge.app.AudioShare
import dev.phonebridge.app.Bridge
import dev.phonebridge.app.CameraShare
import dev.phonebridge.app.ControlService
import dev.phonebridge.app.ScreenAsk
import dev.phonebridge.app.ScreenShare
import dev.phonebridge.app.audio.AudioDirection
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import android.os.Looper
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ConsentTest {
    /** The same for control: the session kept only the PC's name. */
    @Test fun never_after_a_rename_ends_control() {
        val app = RuntimeEnvironment.getApplication()
        var stopped = 0
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("a", "Desk PC", "f1"))
            override fun stopControl() { stopped++ }
        }
        val service = Robolectric.buildService(ControlService::class.java).get()
        fun idle() = shadowOf(Looper.getMainLooper()).idle()
        try {
            service.onControl(true, "Old name", "a")
            idle()
            Bridge.answer(app, PbPeer("b", "Old name", "f2"), ConsentKind.Control, Allow.Never)
            assertEquals("another PC's Never, whatever it is called", 0, stopped)
            Bridge.answer(app, PbPeer("a", "Desk PC", "f1"), ConsentKind.Control, Allow.Never)
            assertEquals(1, stopped)
        } finally {
            service.onControl(false, "Old name", "a")
            idle()
            Bridge.node = null
        }
    }

    /** Names were compared, so a share begun before a rename went on after *Never*. */
    @Test fun never_after_a_rename_ends_the_share() {
        val app = RuntimeEnvironment.getApplication()
        fun running() {
            ScreenShare.ask = ScreenAsk(1uL, "Old name", 1920, false, false, emptyList(), peerId = "a")
            ScreenShare.sharingWith.value = "Old name"
            CameraShare.usedById = "a"
            CameraShare.usedBy.value = "Old name"
            AudioShare.peerIdOf[AudioDirection.PHONE_TO_PC.ordinal] = "a"
            AudioShare.sharingWith.value = "Old name"
        }
        fun never(id: String, kind: ConsentKind) = Bridge.answer(app, PbPeer(id, "Desk PC", "f1"), kind, Allow.Never)
        try {
            running()
            for (kind in listOf(ConsentKind.Screen, ConsentKind.Camera, ConsentKind.Audio)) never("b", kind)
            assertEquals("another PC's Never", "Old name", ScreenShare.sharingWith.value)
            assertEquals("Old name", CameraShare.usedBy.value)
            assertEquals("Old name", AudioShare.sharingWith.value)
            never("a", ConsentKind.Screen)
            never("a", ConsentKind.Camera)
            never("a", ConsentKind.Audio)
            assertEquals(null, ScreenShare.sharingWith.value)
            assertEquals(null, CameraShare.usedBy.value)
            assertEquals(null, AudioShare.sharingWith.value)
        } finally {
            ScreenShare.ask = null
            ScreenShare.sharingWith.value = null
            CameraShare.usedById = ""
            CameraShare.usedBy.value = null
            AudioShare.peerIdOf[AudioDirection.PHONE_TO_PC.ordinal] = null
            AudioShare.sharingWith.value = null
        }
    }

    @Test
    fun never_denies_without_asking() {
        assertEquals(ConsentStep.AutoDeny, consentStep(Allow.Never, keyguardLocked = false))
        assertEquals("also while locked", ConsentStep.AutoDeny, consentStep(Allow.Never, keyguardLocked = true))
    }

    @Test
    fun always_still_asks_while_locked() {
        assertEquals(ConsentStep.AutoAllow, consentStep(Allow.Always, keyguardLocked = false))
        assertEquals(ConsentStep.Ask, consentStep(Allow.Always, keyguardLocked = true))
    }

    @Test
    fun repeated_never_blocks_do_not_flood_the_timeline() {
        assertEquals(true, shouldNotifyBlock(null, 1_000L))
        assertEquals(false, shouldNotifyBlock(1_000L, 30_000L))
        assertEquals(true, shouldNotifyBlock(1_000L, 61_000L))
        assertEquals("a clock that went back shows it again", true, shouldNotifyBlock(100_000L, 5_000L))
    }

    @Test
    fun ask_asks() {
        assertEquals(ConsentStep.Ask, consentStep(Allow.Ask, keyguardLocked = false))
        assertEquals(ConsentStep.Ask, consentStep(Allow.Ask, keyguardLocked = true))
    }

    /** Ruling P5: Deny, Allow once (never stored) and, when the PC is known, Always allow. */
    @Test
    fun every_question_offers_deny_allow_once_and_always() {
        assertEquals(listOf("Deny", "Allow once", "Always allow"), consentAnswers(alwaysOffered = true))
        assertEquals("an unknown PC cannot be remembered", listOf("Deny", "Allow once"), consentAnswers(alwaysOffered = false))
    }

    /** G7: "Always" chosen in Relay's question is stored only after Android's capture prompt said yes. */
    @Test
    fun always_is_stored_only_after_androids_prompt_said_yes() {
        assertEquals(true, alwaysStoredNow(chosenAlways = true, androidPromptOk = true))
        assertEquals("a cancelled Android prompt stores nothing", false, alwaysStoredNow(chosenAlways = true, androidPromptOk = false))
        assertEquals(false, alwaysStoredNow(chosenAlways = false, androidPromptOk = true))
    }

    /** Fix round 1, I2: a second control request never takes over the question the person is answering. */
    @Test
    fun a_second_request_never_replaces_the_one_shown() {
        assertEquals(SecondAsk.Show, secondAsk(openId = null, incomingId = 7L))
        assertEquals("the same request again", SecondAsk.Same, secondAsk(openId = 7L, incomingId = 7L))
        assertEquals("another PC's request", SecondAsk.Busy, secondAsk(openId = 7L, incomingId = 8L))
    }

    @Test
    fun clipboard_goes_only_to_pcs_with_sync_on() {
        val all = mapOf<String, Any?>("a/clipboard_sync" to true, "b/clipboard_sync" to false, "c/other" to true)
        assertEquals(listOf("a"), peersWith(all, listOf("a", "b", "c", "d"), "clipboard_sync"))
    }

    // Part 10 ruling R10.1: Back denies, and so does any close without an answer (the PC must not wait its timeout).
    @Test fun aWindowClosedWithoutAnAnswerDeclinesForThePc() {
        assertTrue(declineOnClose(settled = false, haveRequest = true, changingConfig = false))
    }

    @Test fun anAnsweredRequestIsNotDeclinedAgainWhenTheWindowCloses() {
        assertFalse(declineOnClose(settled = true, haveRequest = true, changingConfig = false))
    }

    @Test fun aRotationOrThemeChangeIsNotAnAnswer() {
        assertFalse(declineOnClose(settled = false, haveRequest = true, changingConfig = true))
    }

    @Test fun nothingToDeclineWithoutARequest() {
        assertFalse(declineOnClose(settled = false, haveRequest = false, changingConfig = false))
    }
}
