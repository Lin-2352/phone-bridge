package dev.phonebridge.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** History calls a PC what every screen calls it: the name the person gave it. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class SentNameTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()

    @After
    fun off() {
        Bridge.node = null
        Bridge.pcsChanged(app)
    }

    @Test
    fun a_sent_text_is_recorded_under_the_given_name() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("pc", "DESKTOP-4F2A", "f1"))
            override suspend fun sendClipboard(peerId: String, text: String, sensitive: Boolean) {}
        }
        Prefs(app).setPcNickname("pc", "Desk")
        Bridge.pcsChanged(app)
        Timeline.init(app)
        assertEquals(null, runBlocking { sendClipText(app, "a note", sensitive = false) })
        repeat(80) {
            if (Timeline.entries.value.any { it.chars == "a note".length }) return@repeat
            Thread.sleep(25)
        }
        assertEquals("Desk", Timeline.entries.value.first { it.chars == "a note".length }.peer)
    }
}
