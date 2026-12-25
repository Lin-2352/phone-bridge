package dev.phonebridge.app

import android.app.NotificationManager
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbClipSent
import uniffi.pb_ffi.PbException
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** A copied text and two PCs, one of them away. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ClipToPcsTest {
    private val app = RuntimeEnvironment.getApplication()
    private val away = HashSet<String>()
    private val got = ArrayList<String>()
    private val refusing = HashSet<String>()
    private val node = object : PbNode(NoHandle) {
        override fun peers() = listOf(PbPeer("a", "Studio", "f1"), PbPeer("b", "Laptop", "f2"))
        override suspend fun syncClipboard(text: String, sensitive: Boolean, had: List<String>): PbClipSent {
            val tried = (listOf("a", "b") - had.toSet() - away).also(got::addAll)
            return PbClipSent(reached = tried - refusing, refused = tried.filter { it in refusing })
        }

        override suspend fun sendClipboard(peerId: String, text: String, sensitive: Boolean) {
            if (peerId in refusing) throw PbException.Failed("the other device declined")
        }
    }

    @Before fun two_pcs() {
        Timeline.init(app)
        Timeline.clear()
        Bridge.node = node
        Bridge.pcsChanged(app)
        for (id in listOf("a", "b")) Prefs(app).setPcFlag(id, "clipboard_sync", true)
    }

    @After fun off() {
        Timeline.clear()
        Bridge.node = null
        Bridge.pcs.value = Pcs()
        PbService.instance = null
        ScreenShare.sharingWith.value = null
    }

    private fun send(ts: Long, again: Boolean = false): List<String> {
        got.clear()
        runBlocking { PullClip.sendText(app, "hello", false, ts, again) }.let { assertEquals("told whether it is done", away.isEmpty(), !it.missed) }
        return got.toList()
    }

    @Test fun the_retry_goes_to_the_pc_that_missed_it_and_a_new_copy_to_both() {
        away += "b"
        assertEquals(listOf("a"), send(1_000))
        assertEquals("the one that got it is in History", listOf("Studio"), Timeline.entries.value.map { it.peer })
        assertFalse("not done", ClipFingerprints.unchanged(app, "hello"))
        away.clear()
        assertEquals("the retry", listOf("b"), send(1_000))
        assertTrue(ClipFingerprints.unchanged(app, "hello"))
        away += "b"
        send(2_000)
        away.clear()
        assertEquals("the same words copied again are a new copy", listOf("a", "b"), send(3_000))
        assertEquals("asked for by hand", listOf("a", "b"), send(3_000, again = true))
    }

    @Test fun a_refused_copy_is_never_called_sent() {
        refusing += "b"
        val out = runBlocking { PullClip.sendText(app, "hello", false, 9_000) }
        assertTrue("the person is told", out.refused)
        assertFalse("nothing to try again", out.missed)
        assertEquals("only the one that took it is in History", listOf("Studio"), Timeline.entries.value.map { it.peer })
        assertTrue("done with, so the next app focus leaves it alone", ClipFingerprints.unchanged(app, "hello"))
        assertEquals("not sent again", emptyList<String>(), send(9_000))
        // The tile and the text menu send to the default PC alone.
        refusing += "a"
        assertEquals(CLIP_REFUSED, runBlocking { sendClipText(app, "other", false) })
        assertEquals("a refusal is not History", 1, Timeline.entries.value.size)
        assertFalse("the PC answered, so it is not unreachable", Bridge.attemptFailed.value)
    }

    @Test fun a_screen_share_the_lock_ended_says_so() {
        PbService.instance = Robolectric.buildService(PbService::class.java).get()
        ScreenShare.sharingWith.value = "Studio"
        ScreenShare.stopLocked()
        val said = shadowOf(app.getSystemService(NotificationManager::class.java)).allNotifications.map { it.extras.getCharSequence("android.title").toString() }
        assertTrue("$said", "Screen sharing stopped" in said)
    }
}
