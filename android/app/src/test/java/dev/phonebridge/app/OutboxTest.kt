package dev.phonebridge.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.ConscryptMode
import uniffi.pb_ffi.PbPeer

@RunWith(RobolectricTestRunner::class)
@ConscryptMode(ConscryptMode.Mode.OFF)
@Config(sdk = [34])
class OutboxTest {
    private val app = RuntimeEnvironment.getApplication()
    private val now = Dispatchers.Unconfined

    @Before fun fresh() {
        Outbox.forgetAll(app)
        Drafts.of.clear()
        Prefs(app).knownPcs = listOf(PbPeer("a", "Desk PC", "f1"))
    }

    @Test fun a_message_is_visible_from_the_first_moment() = runBlocking {
        val answer = CompletableDeferred<String?>()
        Drafts.set(app, "a", "hello ")
        val job = Outbox.send(app, "a", "hello", historyOn = false, scope = this, on = now) { answer.await() }
        assertEquals(listOf("hello" to "Sending…"), Outbox.items.map { it.text to it.line })
        answer.complete(null)
        job.join()
        assertEquals("history off: it stays, as sent", listOf("Sent"), Outbox.items.map { it.line })
    }

    @Test fun a_failed_one_says_why_and_can_be_tried_again() = runBlocking {
        Outbox.send(app, "a", "hello", historyOn = true, scope = this, on = now) { "Nobody answered on Desk PC" }.join()
        val failed = Outbox.items.single()
        assertEquals("Nobody answered on Desk PC", failed.line)
        Outbox.retry(app, failed, historyOn = true, scope = this, on = now) { null }.join()
        assertEquals("history lists it now", emptyList<String>(), Outbox.items.map { it.text })
    }

    /** A process that died mid-send or after a failure must not lose what was typed. */
    @Test fun what_did_not_leave_survives_a_restart() = runBlocking {
        Outbox.send(app, "a", "hello", historyOn = true, scope = this, on = now) { "x" }.join()
        Outbox.items.clear()
        Outbox.load(app)
        assertEquals(listOf("hello" to "Not sent. Relay stopped"), Outbox.items.map { it.text to it.line })
        Prefs(app).knownPcs = emptyList()
        Outbox.items.clear()
        Outbox.load(app)
        assertEquals("a removed PC's message is gone", emptyList<Outgoing>(), Outbox.items.toList())
    }

    @Test fun removing_a_pc_takes_its_unsent_message_off_the_screen_and_the_disk() = runBlocking {
        Prefs(app).knownPcs = listOf(PbPeer("a", "Desk PC", "f1"), PbPeer("b", "Laptop", "f2"))
        Outbox.send(app, "a", "hello", historyOn = true, scope = this, on = now) { "x" }.join()
        Outbox.send(app, "b", "other", historyOn = true, scope = this, on = now) { "x" }.join()
        Prefs(app).dropAllowancesExcept(listOf("b"))
        assertEquals(listOf("other"), Outbox.items.map { it.text })
        Outbox.items.clear()
        Outbox.load(app)
        assertEquals(listOf("other"), Outbox.items.map { it.text })
    }

    /** A PC removed from its own end arrives on the events thread; the list on screen changes on the main one. */
    @Test fun a_removal_heard_off_the_main_thread_changes_the_list_on_it() = runBlocking {
        Outbox.send(app, "a", "hello", historyOn = true, scope = this, on = now) { "x" }.join()
        Thread { Outbox.keepOnly(app, emptyList()) }.apply { start(); join() }
        assertEquals("not from that thread", listOf("hello"), Outbox.items.map { it.text })
        org.robolectric.Shadows.shadowOf(android.os.Looper.getMainLooper()).idle()
        assertEquals(emptyList<String>(), Outbox.items.map { it.text })
    }
}
