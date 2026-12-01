package dev.phonebridge.app

import java.util.concurrent.Executor
import uniffi.pb_ffi.PbEvent

/**
 * Received files are copied into MediaStore or the chosen folder on a thread of their own, in
 * order: a multi-GB copy must not hold up the PC's control, screen or audio question (B1).
 */
class EventRouter(private val events: Executor, private val saves: Executor) {
    fun route(e: PbEvent, handle: (PbEvent) -> Unit) {
        (if (e is PbEvent.FileReceived) saves else events).execute { handle(e) }
    }
}

/**
 * Which node's link events count (P8 item 7). Each start [begin]s a generation its listener keeps; a stop [end]s it.
 * A `Links` event from an older node, handled after the map was cleared, would show its "Connected" until the new
 * node's first event; one whose generation is not current is dropped. The new node's own first event (the only
 * snapshot of the links) is current from the start, even before the node is published.
 */
class NodeGeneration {
    private val current = java.util.concurrent.atomic.AtomicLong(0L)
    fun begin(): Long = current.incrementAndGet()
    fun end() { current.incrementAndGet() }
    fun isCurrent(gen: Long): Boolean = gen == current.get()
}
