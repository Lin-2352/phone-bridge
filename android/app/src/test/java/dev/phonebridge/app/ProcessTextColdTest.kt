package dev.phonebridge.app

import android.app.Application
import android.content.Intent
import android.os.Looper
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.NoHandle
import uniffi.pb_ffi.PbNode
import uniffi.pb_ffi.PbPeer

/** "Send to PC" on selected text right after Android stopped Relay: it waits for the PCs before it asks or sends. */
@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class ProcessTextColdTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val sent = mutableListOf<String>()

    @Before
    fun relay_is_on_and_not_running() {
        shadowOf(app).grantPermissions("android.permission.HIDE_OVERLAY_WINDOWS")
        Prefs(app).enabled = true
        Bridge.node = null
    }

    @After
    fun off() {
        Bridge.node = null
        Bridge.startingSince = 0L
    }

    private fun start() = Robolectric.buildActivity(
        ProcessTextActivity::class.java,
        Intent(app, ProcessTextActivity::class.java).setAction(Intent.ACTION_PROCESS_TEXT).putExtra(Intent.EXTRA_PROCESS_TEXT, "hello"),
    ).setup()

    private fun serviceComesUp() {
        Bridge.node = object : PbNode(NoHandle) {
            override fun peers() = listOf(PbPeer("pc", "Studio PC", "f1"))
            override suspend fun sendClipboard(peerId: String, text: String, sensitive: Boolean) { synchronized(sent) { sent += text } }
        }
    }

    private fun await(what: String, there: () -> Boolean) {
        repeat(120) {
            shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofMillis(50))
            if (there()) return
            Thread.sleep(10)
        }
        throw AssertionError("never happened: $what")
    }

    @Test
    fun send_without_confirming_still_holds() {
        Prefs(app).sendWithoutConfirm = true
        val a = start().get()
        serviceComesUp()
        await("the text is sent") { synchronized(sent) { sent == listOf("hello") } }
        assertTrue(a.isFinishing)
    }

    @Test
    fun the_question_names_the_pc() {
        Prefs(app).sendWithoutConfirm = false
        start()
        serviceComesUp()
        await("the question names the PC") { compose.onAllNodesWithText("Studio PC", substring = true).fetchSemanticsNodes(atLeastOneRootRequired = false).isNotEmpty() }
    }
}
