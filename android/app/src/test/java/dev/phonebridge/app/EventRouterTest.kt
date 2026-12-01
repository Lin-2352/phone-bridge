package dev.phonebridge.app

import java.util.concurrent.Executor
import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.pb_ffi.PbEvent

class EventRouterTest {
    private class Recording : Executor {
        val tasks = mutableListOf<Runnable>()
        override fun execute(r: Runnable) { tasks += r }
    }

    /** A multi-GB copy into MediaStore must not hold up the PC's control, screen or audio question (B1). */
    @Test fun fileSavesDoNotBlockControlRequests() {
        val events = Recording()
        val saves = Recording()
        val router = EventRouter(events, saves)
        val handled = mutableListOf<String>()
        router.route(PbEvent.FileReceived("PC", "id-pc", "/tmp/a", "a.mkv", 4_000_000_000uL)) { handled += "file" }
        router.route(PbEvent.ControlRequest(7uL, "PC", "id-pc")) { handled += "control" }
        assertEquals(1, saves.tasks.size)
        assertEquals(1, events.tasks.size)
        events.tasks.single().run() // the save is still queued on its own thread
        assertEquals(listOf("control"), handled)
    }

    /** P8 item 7: a stopped node's late Links event must not bring back its "Connected". */
    @Test fun onlyTheCurrentNodesLinksCount() {
        val gen = NodeGeneration()
        val first = gen.begin()
        org.junit.Assert.assertTrue("the new node's first event, before it is published", gen.isCurrent(first))
        gen.end()
        org.junit.Assert.assertFalse("stopped: its queued events are dropped", gen.isCurrent(first))
        val second = gen.begin()
        org.junit.Assert.assertTrue(gen.isCurrent(second))
        org.junit.Assert.assertFalse("the old node, after a quick restart", gen.isCurrent(first))
    }
}
