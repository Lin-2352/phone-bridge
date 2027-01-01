package dev.phonebridge.app

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.util.AtomicFile
import dev.phonebridge.app.security.Guarded
import dev.phonebridge.app.security.fragmentActivity
import dev.phonebridge.app.security.gated
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/*
 * Message text (7.1): how long it is kept, how it is sealed, and which kept texts may be on screen now. Same words
 * and rules as the PC (`timeline.rs`, `kept.rs`). Never logged.
 */

/** "Keep message text for". [ms] is null where age does not end it. */
enum class KeepText(val label: String, val ms: Long?) {
    Closed("Until closed", null),
    Week("7 days", 7L * 24 * 3600 * 1000),
    Month("30 days", 30L * 24 * 3600 * 1000),
    Forever("Forever", null),
}

/** At most this many texts and this many sealed bytes of them are kept. */
const val TEXT_MAX = 5000
const val TEXT_BYTES = 8 shl 20

private const val IV = 12
private const val TAG_BITS = 128

/** How long [text] is once sealed, so the cap counts the same before and after. */
fun sealedLen(text: String): Int = (IV + text.toByteArray().size + TAG_BITS / 8 + 2) / 3 * 4

/** AES-256-GCM under [key], which is read once, when first needed. Base64 of IV and ciphertext. */
class TextSeal(key: () -> ByteArray) {
    private val secret by lazy { SecretKeySpec(key(), "AES") }

    fun seal(text: String): String {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, secret, GCMParameterSpec(TAG_BITS, ByteArray(IV).also { SecureRandom().nextBytes(it) }))
        return Base64.getEncoder().encodeToString(c.iv + c.doFinal(text.toByteArray()))
    }

    /** Null if [sealed] does not open. A key that cannot be read throws instead: nothing is wrong with the text then. */
    fun open(sealed: String): String? {
        val k = secret
        return try {
            val b = Base64.getDecoder().decode(sealed)
            if (b.size < IV + TAG_BITS / 8) return null
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.DECRYPT_MODE, k, GCMParameterSpec(TAG_BITS, b, 0, IV))
            c.doFinal(b, IV, b.size - IV).decodeToString()
        } catch (e: IllegalArgumentException) {
            null // not base64
        } catch (e: AEADBadTagException) {
            null // another key, or damaged
        }
    }
}

private const val KEY_ALIAS = "relay_text_v1"

/**
 * The one data key for texts, in `filesDir/text.key`, wrapped by a Keystore key of its own alias: the identity key
 * and its reset ([KeystoreWrapper.forget]) are not touched.
 */
// shortcut: a key file the Keystore can no longer open stays, and texts are then not saved until app data is cleared;
// replacing it on any failure would lose every text to one passing Keystore error.
internal fun textKey(ctx: Context): ByteArray {
    val file = AtomicFile(File(ctx.filesDir, "text.key"))
    val wrapper = KeystoreWrapper(KEY_ALIAS)
    val kept = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.containsAlias(KEY_ALIAS)
    if (kept && file.baseFile.exists()) return wrapper.unwrap(file.readFully())
    val key = ByteArray(32).also { SecureRandom().nextBytes(it) }
    val out = file.startWrite()
    try {
        out.write(wrapper.wrap(key))
        file.finishWrite(out)
    } catch (t: Throwable) {
        file.failWrite(out)
        throw t
    }
    return key
}

/** The eye: how long a text it opened stays. */
const val SHOWN_FOR_MS = 60_000L

private class Opened(val text: String, val byEye: Boolean)

/**
 * Which kept texts are on screen. Screens are given [screen] copies of the entries, so a hidden text reaches no row,
 * menu, search, share or screen reader. Main thread only.
 */
class ShownTexts(private val later: (Long, () -> Unit) -> Unit) {
    /** "Show message text" is on. */
    var all by mutableStateOf(false)
        private set
    private val opened = mutableStateMapOf<TlEntry, Opened>()
    /** How often Relay left the screen: a text asked for before that is not shown. */
    var leaves = 0
        private set

    /** How an eye press asks for the unlock; tests put their own here, so no real prompt is raised. */
    var ask: (Context, () -> Unit) -> Unit = { ctx, go ->
        ctx.fragmentActivity()?.gated(Guarded.ShowText, SHOW_TEXT, block = go)
    }

    fun showAll(on: Boolean) {
        if (all == on) return
        all = on
        opened.clear()
    }

    /** [e] as a screen may show it: with its text, or without it and marked [TlEntry.hidden]. */
    fun screen(e: TlEntry): TlEntry {
        if (e.said == null && e.sealed == null) return e
        val o = opened[e]
        val text = when {
            o != null && o.byEye -> o.text
            all -> e.said ?: o?.text
            else -> null
        }
        return if (text != null) e.copy(said = text) else e.copy(said = null, hidden = true)
    }

    /** The eye's unlock passed and the text is open: on screen for a minute. [asked] is [leaves] from before. */
    fun reveal(e: TlEntry, text: String, asked: Int) {
        if (all || asked != leaves) return
        val mine = Opened(text, byEye = true)
        opened[e] = mine
        later(SHOWN_FOR_MS) { if (opened[e] === mine) opened.remove(e) }
    }

    /** Texts opened for the setting, if it is still on. */
    fun fill(texts: List<Pair<TlEntry, String>>) {
        if (all) texts.forEach { (e, t) -> opened[e] = Opened(t, byEye = false) }
    }

    /** Whether [e]'s sealed text still has to be opened for the setting. */
    fun closed(e: TlEntry) = e.said == null && e.sealed != null && e !in opened

    /** Whether a text the eye opened is on screen. */
    val eyeOpen get() = opened.values.any { it.byEye }

    /** Relay left the screen: what the eye showed is hidden again. */
    fun hide() {
        leaves++
        opened.entries.filter { it.value.byEye }.map { it.key }.forEach { opened.remove(it) }
    }

    /** The history was cleared. */
    fun forget() = opened.clear()
}

/** The switch's name, and what the unlock prompt says it is for. */
const val SHOW_TEXT = "Show message text"

/** The process-wide [ShownTexts], its timer on the main thread. */
val Texts: ShownTexts by lazy {
    val main = Handler(Looper.getMainLooper())
    ShownTexts { ms, f -> main.postDelayed(f, ms) }
}
