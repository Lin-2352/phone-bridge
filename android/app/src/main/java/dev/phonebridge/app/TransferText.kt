package dev.phonebridge.app

/** pb-transport's two cancel messages, word for word (pinned in pb-ffi's tests): other reasons may name a file. */
internal const val CANCELLED_HERE = "transfer cancelled"
/** pb-transport's words when the receiving side's disk is full (pinned in pb-ffi's tests). */
internal const val NO_ROOM = "there is no room for the file"
private val CANCELS = setOf(CANCELLED_HERE, "the other device cancelled the transfer")

/** A failed send arrives as an exception, whose message starts with "reason=". */
fun isCancelled(reason: String): Boolean = reason.removePrefix("reason=") in CANCELS

/** "11 MB/s \u00b7 32 s left" for [done] new bytes of the [total] that were missing; null until there is a moment of data. */
fun transferLine(done: Long, total: Long, elapsedMs: Long): String? {
    if (elapsedMs < 1_000 || done <= 0) return null
    val rate = done * 1000.0 / elapsedMs
    val left = ((total - done) / rate).toLong().coerceAtLeast(0)
    val eta = if (left >= 60) "${left / 60} min left" else "$left s left"
    return "${sizeText(rate.toLong())}/s \u00b7 $eta"
}

/** Why a send failed: what to tell the person, whether sending again can help, and whether the PC was there at all. */
data class SendProblem(val text: String, val retry: Boolean = true, val reached: Boolean = true)

/** [reason] is pb-transport's own wording (pinned in pb-ffi's tests); an unknown one reads as "did not arrive". */
fun sendProblem(reason: String, pc: String, file: String, net: LanFact): SendProblem {
    outdatedText(reason, pc)?.let { return SendProblem(it, retry = false) }
    return when {
        "the other device cancelled the transfer" in reason -> SendProblem("Cancelled on $pc")
        CANCELLED_HERE in reason -> SendProblem("$file was not sent to $pc")
        "the other device declined" in reason -> SendProblem("$pc declined it")
        NO_ROOM in reason -> SendProblem("$pc has no room for it", retry = false)
        "too large to send" in reason -> SendProblem("It is too large for $pc, or $pc is out of space")
        "timed out" in reason -> SendProblem("Nobody answered on $pc")
        "the other device is busy" in reason -> SendProblem("$pc is busy. Try again in a moment")
        "hash mismatch" in reason -> SendProblem("It arrived damaged, so $pc did not keep it")
        "file error" in reason -> SendProblem("Couldn't read it on this phone")
        "no such paired peer" in reason || "not paired" in reason -> SendProblem("$pc is no longer paired. Pair it again", retry = false)
        "another device answers" in reason -> SendProblem("$pc was reset or reinstalled. Pair it again", retry = false)
        else -> SendProblem(notReceivedText(pc, file, net), reached = false)
    }
}

/** Why a file did not arrive on this phone. The limits come from pb-ffi as whole sentences; the rest is a lost link. */
fun receiveProblem(reason: String): String = when {
    reason.endsWith(" is over the 4 GB limit") || reason.startsWith("Not enough space on this phone") -> reason
    "too large" in reason -> "It is too large, or this phone is out of space"
    "hash mismatch" in reason -> "It arrived damaged, so it was not saved"
    "file error" in reason -> "It couldn't be saved on this phone"
    "the other device cancelled the transfer" in reason -> "Cancelled on the PC"
    else -> "The connection was lost"
}

/** One message for a batch of [of] files: [failed] pairs a file with why it did not arrive. */
fun batchNote(of: Int, failed: List<Pair<String, String>>, allCancelled: Boolean, pc: String): Pair<String, String> {
    val one = failed.singleOrNull()?.takeIf { of == 1 }
    val why = failed.map { it.second }.distinct().singleOrNull() ?: "Transfers in $APP_NAME says why for each"
    return when {
        allCancelled -> "Sending cancelled" to "${one?.first ?: "${failed.size} of $of files"} ${if (one != null) "was" else "were"} not sent to $pc"
        one != null -> "Couldn't send ${one.first}" to why
        else -> "Couldn't send ${failed.size} of $of files" to why
    }
}

/** A received file that could not be saved: the notice's title and line. */
fun unsavedText(name: String): Pair<String, String> = "Couldn't save $name to Downloads" to "Check the phone's storage, then save it again. Until then $APP_NAME keeps it."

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
        notice = unsavedText(name),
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

    @Synchronized fun none(which: (T) -> Boolean): Boolean = items.values.none(which)
}
