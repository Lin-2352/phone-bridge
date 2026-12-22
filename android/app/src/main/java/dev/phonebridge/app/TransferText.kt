package dev.phonebridge.app

/** pb-transport's two cancel messages, word for word (pinned in pb-ffi's tests): other reasons may name a file. */
private val CANCELS = setOf("transfer cancelled", "the other device cancelled the transfer")

/** A failed send arrives as an exception, whose message starts with "reason=". */
fun isCancelled(reason: String): Boolean = reason.removePrefix("reason=") in CANCELS

/** "46 MB of 400 MB, 11 MB/s, 32 s left" for the progress notification; speed needs a moment of data. */
fun transferLine(done: Long, total: Long, elapsedMs: Long): String {
    val base = "${sizeText(done)} of ${sizeText(total)}"
    if (elapsedMs < 1_000 || done <= 0) return base
    val rate = done * 1000.0 / elapsedMs
    val left = ((total - done) / rate).toLong().coerceAtLeast(0)
    val eta = if (left >= 60) "${left / 60} min left" else "$left s left"
    val speed = "${sizeText(rate.toLong())}/s"
    return "$base \u00b7 $speed \u00b7 $eta"
}

fun failureTitle(name: String, cancelled: Boolean, outgoing: Boolean): String = when {
    cancelled && outgoing -> "Sending cancelled"
    cancelled -> "Receiving $name cancelled"
    outgoing -> "Couldn't send $name"
    else -> "Couldn't receive $name"
}

/**
 * What the phone does with a whole received file once its save is over: [rowUri] is the history row to add (null:
 * none), [notice] a title and a line, [kept] the received files kept after a failed save, from now on.
 */
data class AfterSave(val deleteReceived: Boolean, val rowUri: String?, val notice: Pair<String, String>?, val kept: Set<String>)

/**
 * The PC was told the file arrived, so it is never lost: the received copy goes only once [savedUri] holds it. A
 * failed save keeps it in Relay's own received folder ([receivedUri]), records it there and says so, once: each start
 * of Relay offers a kept file again, and a save that fails again stays silent ([kept] holds its [receivedPath]).
 */
fun afterSave(name: String, savedUri: String?, receivedPath: String, receivedUri: String, kept: Set<String>): AfterSave = when {
    savedUri != null -> AfterSave(deleteReceived = true, rowUri = savedUri, notice = null, kept = kept - receivedPath)
    receivedPath in kept -> AfterSave(deleteReceived = false, rowUri = null, notice = null, kept = kept)
    else -> AfterSave(
        deleteReceived = false,
        rowUri = receivedUri,
        notice = "Couldn't save $name to Downloads" to "It is kept in $APP_NAME's files.",
        kept = kept + receivedPath,
    )
}

/** Items waiting for a Retry tap, newest [max] kept; [put] returns what it dropped so the caller can release it. */
class RetryStore<T>(private val max: Int) {
    private val items = java.util.LinkedHashMap<Long, T>()

    @Synchronized fun put(id: Long, v: T): List<T> {
        items[id] = v
        val out = ArrayList<T>()
        while (items.size > max) { val k = items.keys.first(); items.remove(k)?.let(out::add) }
        return out
    }

    @Synchronized fun take(id: Long): T? = items.remove(id)
}
