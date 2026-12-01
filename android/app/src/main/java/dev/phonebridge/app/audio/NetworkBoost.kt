package dev.phonebridge.app.audio

/**
 * While an audio share runs, Relay's network threads run at the capture thread's priority. They run at the default
 * priority otherwise, and on a busy phone (a game starting or closing, a page loading) they were kept off the CPU for
 * hundreds of milliseconds while the capture thread, at audio priority, waited on them: the PC heard the gap
 * (2026-11-15 replays). [get] and [set] are `Process.getThreadPriority` and `Process.setThreadPriority`; either may
 * throw for a thread that is gone. One caller at a time.
 */
class NetworkBoost(private val get: (Int) -> Int, private val set: (Int, Int) -> Unit) {
    private val saved = LinkedHashMap<Int, Int>()

    /** Raises each thread not raised yet to [to]; returns the threads now raised by this call. */
    fun raise(tids: List<Int>, to: Int): List<Int> = tids.filter { tid ->
        if (tid in saved) return@filter false
        runCatching {
            val before = get(tid)
            set(tid, to)
            saved[tid] = before
        }.isSuccess
    }

    /** Gives every raised thread its own priority back. */
    fun lower() {
        for ((tid, before) in saved) runCatching { set(tid, before) }
        saved.clear()
    }
}
