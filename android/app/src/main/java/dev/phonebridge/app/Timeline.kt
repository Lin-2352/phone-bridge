package dev.phonebridge.app

import android.content.Context
import android.net.Uri
import android.util.Log
import androidx.core.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject

/*
 * The phone's timeline: a record of what moved between this phone and its PCs.
 * Never stored: automatic or private clipboard copies, picture bytes, file
 * contents, notification titles or bodies. A text or link sent on purpose is
 * stored only sealed and for as long as chosen (`KeptText.kt`). Text and links
 * keep their character count, pictures their size and dimensions, files their name, size
 * and saved uri, notifications the app name only. Same caps and summary
 * wording as the PC (`crates/pb-tray/src/timeline.rs`).
 *
 * The file is `filesDir/timeline.json`, written through AtomicFile off the
 * main thread. `prune` / `summary` / `encode` / `decode` are pure.
 */

private const val TAG = "PhoneBridge"

enum class TlKind { File, ClipText, ClipImage, Link, Notification, Audio }
enum class TlDir { ToPc, ToPhone }

data class TlEntry(
    val kind: TlKind,
    val dir: TlDir,
    val peer: String,
    /** Unix milliseconds. */
    val at: Long,
    val name: String? = null,
    val size: Long? = null,
    val uri: String? = null,
    val chars: Int? = null,
    val width: Int? = null,
    val height: Int? = null,
    val app: String? = null,
    /** A text sent on purpose, plain: in memory only, never written. On a screen's copy, the text it shows. */
    val said: String? = null,
    /** [said] sealed, as it is written ([TextSeal]). */
    val sealed: String? = null,
    /** A screen's copy of an entry whose text is not shown. Never written. */
    val hidden: Boolean = false,
)

private val GAPS = Regex("\\s+")

/** A kept text on one line, or [word] and the length for one that was not kept. */
private fun saidOr(e: TlEntry, word: String): Pair<String, String?> =
    e.said?.let { it.take(200).trim().replace(GAPS, " ") to null } ?: (word to chars(e.chars))

const val TL_MAX_ENTRIES = 1000
const val TL_MAX_AGE_MS = 30L * 24 * 3600 * 1000
private const val TL_VERSION = 1

// On-disk codes, as on the PC; never enum names, which R8 may rename in a release build.
private fun kindCode(k: TlKind) = when (k) {
    TlKind.File -> "F"
    TlKind.ClipText -> "T"
    TlKind.ClipImage -> "I"
    TlKind.Link -> "L"
    TlKind.Notification -> "N"
    TlKind.Audio -> "A"
}
private fun kindOf(c: String) = TlKind.entries.firstOrNull { kindCode(it) == c } ?: throw IllegalArgumentException("bad kind")
private fun dirCode(d: TlDir) = if (d == TlDir.ToPc) "c" else "p"
private fun dirOf(c: String) = when (c) {
    "c" -> TlDir.ToPc
    "p" -> TlDir.ToPhone
    else -> throw IllegalArgumentException("bad direction")
}

fun fileEntry(peer: String, dir: TlDir, name: String, size: Long, uri: String?, at: Long = System.currentTimeMillis()) =
    TlEntry(TlKind.File, dir, peer, at, name = name, size = size, uri = uri)

/** Characters as the PC counts them (code points, not UTF-16 units). */
private fun charCount(s: String) = s.codePointCount(0, s.length)

/** Takes the text only to count its characters; the text itself is dropped. A [sensitive] one (a password) keeps not even its length. */
fun clipTextEntry(peer: String, text: String, dir: TlDir = TlDir.ToPc, at: Long = System.currentTimeMillis(), sensitive: Boolean = false) =
    TlEntry(TlKind.ClipText, dir, peer, at, chars = if (sensitive) null else charCount(text))

/** Like [clipTextEntry]: the link's length only, never the address. */
fun linkEntry(peer: String, url: String, dir: TlDir = TlDir.ToPc, at: Long = System.currentTimeMillis()) =
    TlEntry(TlKind.Link, dir, peer, at, chars = charCount(url))

/** A picture's byte size and dimensions (see [pngDims]), never its bytes. */
fun clipImageEntry(peer: String, dir: TlDir, size: Long, dims: Pair<Int, Int>?, at: Long = System.currentTimeMillis()) =
    TlEntry(TlKind.ClipImage, dir, peer, at, size = size, width = dims?.first, height = dims?.second)

/** The source app's name only: never the title or text. */
fun notificationEntry(peer: String, app: String, at: Long = System.currentTimeMillis()) =
    TlEntry(TlKind.Notification, TlDir.ToPc, peer, at, app = app)

/**
 * A finished audio session: who, which way, how long, never any audio. [title] is the session's name
 * ([audioTitle]); the length in seconds goes in `chars`, as on the PC.
 */
fun audioEntry(peer: String, dir: TlDir, title: String, seconds: Long, at: Long = System.currentTimeMillis()) =
    TlEntry(TlKind.Audio, dir, peer, at, name = title, chars = seconds.coerceIn(0, Int.MAX_VALUE.toLong()).toInt())

/** The session title, worded as on the PC. */
fun audioTitle(dir: TlDir) = if (dir == TlDir.ToPc) "Phone audio on this PC" else "PC audio on the phone"

/** "12 s", "4 min 12 s", "1 h 3 min": as the PC words a length. */
fun durationText(secs: Long): String = when {
    secs < 60 -> "$secs s"
    secs < 3600 -> if (secs % 60 == 0L) "${secs / 60} min" else "${secs / 60} min ${secs % 60} s"
    else -> if (secs % 3600 / 60 == 0L) "${secs / 3600} h" else "${secs / 3600} h ${secs % 3600 / 60} min"
}

/** Width and height from a PNG's IHDR (its first 24 bytes), or null. */
fun pngDims(head: ByteArray): Pair<Int, Int>? {
    if (head.size < 24 || !isPngBytes(head)) return null
    fun be(i: Int) = ((head[i].toInt() and 0xFF) shl 24) or ((head[i + 1].toInt() and 0xFF) shl 16) or
        ((head[i + 2].toInt() and 0xFF) shl 8) or (head[i + 3].toInt() and 0xFF)
    val w = be(16)
    val h = be(20)
    return if (w > 0 && h > 0) w to h else null
}

/**
 * Newest first, stable. An entry with a text stays until the text's own time is up, the newest [TEXT_MAX] or
 * [TEXT_BYTES] of them; then its text goes. Every other entry: 30 days and the newest 1,000.
 */
fun prune(list: List<TlEntry>, nowMs: Long, keep: KeepText = KeepText.Closed): List<TlEntry> {
    val oldest = nowMs - TL_MAX_AGE_MS
    val firstText = keep.ms?.let { nowMs - it } ?: Long.MIN_VALUE
    var texts = 0
    var bytes = 0L
    var others = 0
    var full = false
    return list.sortedByDescending { it.at }.mapNotNull { e ->
        var it = e
        val size = e.sealed?.length ?: e.said?.let(::sealedLen)
        if (size != null) {
            full = full || texts >= TEXT_MAX || bytes + size > TEXT_BYTES
            if (!full && e.at >= firstText) {
                texts++
                bytes += size
                return@mapNotNull e
            }
            it = e.copy(said = null, sealed = null)
        }
        if (it.at >= oldest && others < TL_MAX_ENTRIES) {
            others++
            it
        } else {
            null
        }
    }
}

private fun chars(n: Int?) = when (n) {
    null -> null
    1 -> "1 character"
    else -> "$n characters"
}

/** One line for a timeline row, worded as on the PC. Links (the PC has none) read "Link, N characters". */
fun summary(e: TlEntry): String = headline(e).let { (what, more) -> if (more == null) what else "$what, $more" }

/** [summary] in its two parts: what it is, and its size or length if known. */
fun headline(e: TlEntry): Pair<String, String?> = when (e.kind) {
    TlKind.File -> (e.name ?: "File") to e.size?.let(::sizeText)
    TlKind.ClipText -> saidOr(e, "Text")
    TlKind.Link -> saidOr(e, "Link")
    TlKind.ClipImage -> "Picture" to listOfNotNull(
        if (e.width != null && e.height != null) "${e.width} × ${e.height}" else null,
        e.size?.let(::sizeText),
    ).joinToString().ifEmpty { null }
    TlKind.Notification -> "${e.app ?: "App"} notification" to null
    TlKind.Audio -> (e.name ?: "Audio") to e.chars?.let { durationText(it.toLong()) }
}

/** `{"v":1,"e":[...]}`, newest first; absent fields are left out. */
fun encode(list: List<TlEntry>): String {
    val arr = JSONArray()
    for (e in list) {
        val o = JSONObject()
            .put("k", kindCode(e.kind))
            .put("d", dirCode(e.dir))
            .put("peer", e.peer)
            .put("at", e.at)
        e.name?.let { o.put("name", it) }
        e.size?.let { o.put("size", it) }
        e.uri?.let { o.put("uri", it) }
        e.chars?.let { o.put("chars", it) }
        e.width?.let { o.put("w", it) }
        e.height?.let { o.put("h", it) }
        e.app?.let { o.put("app", it) }
        e.sealed?.let { o.put("x", it) }
        arr.put(o)
    }
    return JSONObject().put("v", TL_VERSION).put("e", arr).toString()
}

/** The entries, or null if [s] is not a timeline this version can read. */
fun decodeOrNull(s: String): List<TlEntry>? = try {
    val root = JSONObject(s)
    if (root.getInt("v") != TL_VERSION) {
        null
    } else {
        val arr = root.getJSONArray("e")
        (0 until arr.length()).map { i ->
            val o = arr.getJSONObject(i)
            fun str(k: String) = if (o.has(k) && !o.isNull(k)) o.getString(k) else null
            fun int(k: String) = if (o.has(k) && !o.isNull(k)) o.getInt(k) else null
            val w = int("w")
            val h = int("h")
            require((w == null) == (h == null)) { "half a size" }
            TlEntry(
                kind = kindOf(o.getString("k")),
                dir = dirOf(o.getString("d")),
                peer = o.getString("peer"),
                at = o.getLong("at"),
                name = str("name"),
                size = if (o.has("size") && !o.isNull("size")) o.getLong("size") else null,
                uri = str("uri"),
                chars = int("chars"),
                width = w,
                height = h,
                app = str("app"),
                sealed = str("x"),
            )
        }
    }
} catch (e: Exception) {
    // JSONException, an unknown kind or direction, half a size. The whole file
    // counts as unreadable and is replaced, as on the PC (`parse` fails on any
    // bad line), rather than half loaded.
    null
}

/** Corrupt or unknown content reads as empty. */
fun decode(s: String): List<TlEntry> = decodeOrNull(s) ?: emptyList()

/**
 * Whether the file at [uri] (content:// or file://) can still be opened.
 * Touches storage or a content provider: call it off the main thread.
 */
fun fileState(ctx: Context, uri: String): Boolean = try {
    val u = Uri.parse(uri)
    if (u.scheme == "file") {
        u.path?.let { File(it).canRead() } ?: false
    } else {
        ctx.contentResolver.openFileDescriptor(u, "r")?.use { true } ?: false
    }
} catch (e: SecurityException) {
    false // the grant is gone
} catch (e: FileNotFoundException) {
    false
} catch (e: Exception) {
    false // provider gone, bad uri
}

/** The timeline file's three operations; [Timeline] uses AtomicFile, tests a fake. */
interface TlFile {
    /** The whole file; throws FileNotFoundException when there is none. */
    fun read(): ByteArray
    /** Replaces the file atomically: on any failure the previous file stays. */
    fun write(b: ByteArray)
    fun delete()
    /** Moves a file that cannot be read to `<name>.bad` (one kept), so it can be looked at; false if it stays. */
    fun setAside(): Boolean
}

/** [TlFile] over `androidx.core.util.AtomicFile`. */
internal class AtomicTlFile(private val af: AtomicFile) : TlFile {
    override fun read(): ByteArray = af.readFully()
    override fun write(b: ByteArray) {
        val out = af.startWrite()
        try {
            out.write(b)
            af.finishWrite(out)
        } catch (t: Throwable) {
            af.failWrite(out) // closes the stream, keeps the previous file
            throw t
        }
    }
    private val bad get() = File(af.baseFile.path + ".bad")
    /** Also the copy [setAside] kept: an unreadable history is history too, and "Clear history" means all of it. */
    override fun delete() {
        af.delete()
        bad.delete()
    }
    override fun setAside(): Boolean = af.baseFile.renameTo(bad)
}

/**
 * The store's logic, with the file and the I/O thread injected so tests can
 * run it in a fixed order. [exec] runs a task on the I/O thread, [later] runs
 * one there after a short delay (the coalesced write). Every file operation
 * goes through them, in order.
 *
 * Read errors: a missing file is empty; unparsable content (bad JSON, an
 * unknown version, kind or direction) is logged, set aside as `.bad` and replaced, as on the PC;
 * any other read failure keeps the file untouched for this session
 * (recording continues in memory only), as on the PC.
 */
class TimelineStore(
    private val exec: (Runnable) -> Unit,
    private val later: (Runnable) -> Unit,
    private val log: (String) -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
    private val seal: (String) -> String? = { null },
    /** How long texts are kept now; [KeepText.Closed] without a screen lock. */
    private val keep: () -> KeepText = { KeepText.Closed },
) {
    private val lock = Any()
    private val _entries = MutableStateFlow<List<TlEntry>>(emptyList())
    /** Newest first. */
    val entries: StateFlow<List<TlEntry>> = _entries.asStateFlow()

    @Volatile private var file: TlFile? = null
    /** "Keep history". Changed only under [lock]. */
    @Volatile private var enabled = true
    /** Bumped by every clear: a load queued before it must not bring the history back. Under [lock]. */
    private var generation = 0
    private val writeQueued = AtomicBoolean(false)
    /** The file could not be read (not just parsed): never overwrite it this session. I/O thread only. */
    private var writeLocked = false
    /** Texts already sealed, so each is sealed once. I/O thread only. */
    private var sealedTexts = HashMap<String, String>()

    /** Loads [f] (or deletes it if history is off). Entries added before this are kept and merged. */
    fun start(f: TlFile, on: Boolean) {
        file = f
        if (!on) {
            setEnabled(false)
            return
        }
        val gen = synchronized(lock) { generation }
        exec(Runnable { load(f, gen) })
    }

    fun add(e: TlEntry) {
        val k = keep()
        synchronized(lock) {
            // Checked under the lock setEnabled(false) takes: an add can never land after it.
            if (!enabled) return
            _entries.value = prune(listOf(e) + _entries.value, now(), k)
        }
        scheduleWrite()
    }

    /** Removes one entry (the first equal one); false if it is not there. */
    fun remove(e: TlEntry): Boolean = take(e) != null

    /** [remove] that hands back the stored entry, text and all: [e] may be a screen's copy of it. */
    fun take(e: TlEntry): TlEntry? {
        fun bare(x: TlEntry) = x.copy(said = null, hidden = false)
        val gone = synchronized(lock) {
            val cur = _entries.value
            val i = cur.indexOfFirst { bare(it) == bare(e) }
            if (i < 0) return null
            _entries.value = cur.toMutableList().also { it.removeAt(i) }
            cur[i]
        }
        scheduleWrite()
        return gone
    }

    /** "Keep message text for" or the screen lock changed, or time passed: what is over goes now, from disk too. */
    fun keepChanged() {
        val k = keep()
        synchronized(lock) { _entries.value = prune(_entries.value, now(), k) }
        scheduleWrite()
    }

    /** A sealed text that does not open is dropped; the entry stays. */
    fun dropSealed(sealed: String) {
        synchronized(lock) { _entries.value = _entries.value.map { if (it.sealed == sealed) it.copy(sealed = null) else it } }
        scheduleWrite()
    }

    /** Puts a removed entry back (Undo), in time order; nothing while history is off. */
    fun restore(e: TlEntry) = add(e)

    /** Deletes the history (memory and file). */
    fun clear() {
        synchronized(lock) {
            generation++
            _entries.value = emptyList()
        }
        exec(Runnable {
            writeLocked = false // the user asked for it gone
            file?.delete()
        })
    }

    /** Off deletes the history and stops recording; on starts again. */
    fun setEnabled(on: Boolean) {
        synchronized(lock) { enabled = on }
        if (!on) clear()
    }

    /** On the I/O thread: write now if a write is waiting (the delayed write, or on exit). */
    fun flushNow() {
        if (writeQueued.getAndSet(false)) write()
    }

    fun hasPendingWrite() = writeQueued.get()

    private fun scheduleWrite() {
        if (writeQueued.compareAndSet(false, true)) later(Runnable { flushNow() })
    }

    private fun load(f: TlFile, gen: Int) {
        val loaded = try {
            decodeOrNull(f.read().toString(Charsets.UTF_8)) ?: run {
                // Kept, as on the PC: the next write replaces whatever could not be moved.
                log("TIMELINE unreadable, starting empty" + if (f.setAside()) " (kept as .bad)" else "")
                emptyList()
            }
        } catch (e: FileNotFoundException) {
            emptyList()
        } catch (e: Exception) {
            // The history may be fine on disk: leave it alone this session.
            writeLocked = true
            log("TIMELINE read failed: ${e.javaClass.simpleName}")
            emptyList()
        }
        val k = keep()
        val pending = synchronized(lock) {
            // Cleared or turned off since this load was queued: the file's entries are gone.
            if (gen != generation || !enabled) return
            val cur = _entries.value
            _entries.value = prune(cur + loaded, now(), k)
            // Texts whose time ran out while Relay was not running leave the disk now.
            cur.isNotEmpty() || _entries.value != loaded
        }
        // Entries added before the load finished are not on disk yet.
        if (pending) scheduleWrite()
    }

    private fun write() {
        val f = file ?: return
        if (writeLocked) return
        val snapshot = synchronized(lock) { if (enabled) _entries.value else return }
        try {
            f.write(encode(forDisk(snapshot)).toByteArray(Charsets.UTF_8))
        } catch (e: Exception) {
            // The previous file stays; the entries stay in memory for the next write.
            // Only the error's type is logged, never anything that could hold content.
            log("TIMELINE write failed: ${e.javaClass.simpleName}")
        }
    }

    /** [list] as it may be written: texts sealed, or left out under [KeepText.Closed]. */
    private fun forDisk(list: List<TlEntry>): List<TlEntry> {
        if (keep() == KeepText.Closed) return list.map { it.copy(sealed = null) }
        val done = HashMap<String, String>()
        return list.map { e ->
            val said = e.said
            if (e.sealed != null || said == null) return@map e
            val x = sealedTexts[said] ?: try {
                seal(said)
            } catch (t: Exception) {
                log("TIMELINE seal failed: ${t.javaClass.simpleName}")
                null
            }
            if (x != null) done[said] = x
            e.copy(sealed = x)
        }.also { sealedTexts = done }
    }
}

/**
 * The process-wide store: `filesDir/timeline.json` through AtomicFile, on
 * one daemon I/O thread. [init] loads the file once (from the service or the
 * UI, whichever starts first); [add] updates [entries] at once and writes the
 * file shortly after, so bursts coalesce into one write.
 */
object Timeline {
    private const val FILE = "timeline.json"
    private const val WRITE_DELAY_MS = 300L

    private val io = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "timeline-io").apply { isDaemon = true } }
    private val store = TimelineStore(
        exec = { io.execute(it) },
        later = { io.schedule(it, WRITE_DELAY_MS, TimeUnit.MILLISECONDS) },
        log = { Log.e(TAG, it) },
        seal = { sealer.seal(it) },
        keep = { keepNow() },
    )
    private val sealer = TextSeal { textKey(checkNotNull(app)) }
    @Volatile private var app: Context? = null

    /** Newest first. */
    val entries: StateFlow<List<TlEntry>> get() = store.entries

    private val _historyOn = kotlinx.coroutines.flow.MutableStateFlow(true)
    /** "Keep history" as stored in Prefs; screens observe this rather than reading Prefs once. */
    val historyOn: StateFlow<Boolean> = _historyOn.asStateFlow()

    fun init(ctx: Context) {
        synchronized(this) {
            if (app != null) return
            app = ctx.applicationContext
        }
        val on = Prefs(ctx).keepHistory
        _historyOn.value = on
        Texts.showAll(Prefs(ctx).showText)
        store.start(AtomicTlFile(AtomicFile(File(ctx.applicationContext.filesDir, FILE))), on)
    }

    fun add(e: TlEntry) = store.add(e)

    /** Removes one entry and hands back what was stored; [restore] undoes it. */
    fun take(e: TlEntry) = store.take(e)
    fun restore(e: TlEntry) = store.restore(e)

    /** Deletes the history (memory and file). */
    fun clear() {
        Texts.forget()
        store.clear()
    }

    /** Whether a screen lock is set: without one no text is written. */
    fun hasLock(ctx: Context): Boolean = ctx.getSystemService(android.app.KeyguardManager::class.java)?.isDeviceSecure == true

    private fun keepNow(): KeepText = app?.let { if (hasLock(it)) Prefs(it).keepText else KeepText.Closed } ?: KeepText.Closed

    fun setKeep(ctx: Context, k: KeepText) {
        Prefs(ctx).keepText = k
        store.keepChanged()
    }

    /** Relay came to the screen: texts whose time is up go (no timer runs for this). */
    fun expire() = store.keepChanged()

    /** The text of [e], opened off the caller's thread; null if there is none to read. */
    suspend fun openText(e: TlEntry): String? = e.said ?: e.sealed?.let { x ->
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
            try {
                sealer.open(x) ?: null.also { store.dropSealed(x) }
            } catch (t: Exception) {
                Log.e(TAG, "TIMELINE key failed: ${t.javaClass.simpleName}")
                null
            }
        }
    }

    /** "Keep history": off deletes the history and stops recording; on starts again. */
    fun setEnabled(on: Boolean) {
        app?.let { Prefs(it).keepHistory = on }
        _historyOn.value = on
        if (!on) Texts.forget()
        store.setEnabled(on)
    }

    /**
     * Writes a waiting entry now (the app is quitting, e.g. right after a
     * transfer), waiting at most [maxMs]. Never blocks longer.
     */
    fun flush(maxMs: Long = 500) {
        if (!store.hasPendingWrite()) return
        try {
            io.submit { store.flushNow() }.get(maxMs, TimeUnit.MILLISECONDS)
        } catch (e: Exception) {
            Log.e(TAG, "TIMELINE flush on exit did not finish: ${e.javaClass.simpleName}")
        }
    }
}
