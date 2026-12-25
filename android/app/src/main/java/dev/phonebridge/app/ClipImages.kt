package dev.phonebridge.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val TAG = "PhoneBridge"

/** Reading a picture that is not a PNG is capped here; a PNG of it must still fit [MAX_IMAGE_BYTES]. */
private const val MAX_SOURCE_BYTES = 40L * 1024 * 1024

/** Destination policy shared by manual image sends and PC-requested clipboard answers. */
internal fun clipboardImagePeerId(requestedPeerId: String?, defaultPeerId: String?): String? = requestedPeerId ?: defaultPeerId

/**
 * The PCs a copied picture is pushed to: of the paired [pcs], those in [allowed], the list copied text goes to (each
 * PC's own Share clipboard switch). A PC whose switch is off never gets one, the default PC included.
 */
fun pictureTargets(pcs: List<String>, allowed: Collection<String>): List<String> = pcs.filter { it in allowed }

/** A push to several PCs: a PC that was away is the reason to try again; otherwise the first reason stands. */
fun pushFailure(failures: List<PictureSendFailure>): PictureSendFailure? =
    failures.firstOrNull { it.kind == PictureFailure.NoLink } ?: failures.firstOrNull()

/** Pictures between the PC's clipboard and this phone: receiving one onto the clipboard, and sending one to the PC. */
object ClipImages {
    private fun clipsDir(ctx: Context) = File(ctx.cacheDir, "clips").apply { mkdirs() }

    /**
     * Put a PNG the PC sent on the clipboard. The file moves out of the node's
     * incoming folder into a small cache served by a FileProvider (not the gallery),
     * and old ones are pruned.
     */
    fun applyReceived(ctx: Context, path: String) {
        val src = File(path)
        val dest = File(clipsDir(ctx), src.name)
        if (!src.renameTo(dest)) {
            src.copyTo(dest, overwrite = true)
            src.delete()
        }
        dest.setLastModified(System.currentTimeMillis())
        val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.clips", dest)
        val clip = ClipData.newUri(ctx.contentResolver, APP_NAME, uri)
        android.os.Handler(ctx.mainLooper).post {
            ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
            // The PC's own picture must not be handed back by an automatic pull.
            val prefs = Prefs(ctx)
            val now = System.currentTimeMillis()
            prefs.lastPullSentTs = maxOf(pastMark(prefs.lastPullSentTs, now), receivedClipGuardTs(now))
        }
        prune(ctx)
    }

    private fun prune(ctx: Context) {
        val files = clipsDir(ctx).listFiles().orEmpty().map { CachedClip(it.name, it.lastModified()) }
        for (name in clipsToDelete(files, System.currentTimeMillis())) File(clipsDir(ctx), name).delete()
    }

    /** The runtime permission that lets us see the gallery's pictures (new screenshots). */
    val imagePermission: String
        get() = if (android.os.Build.VERSION.SDK_INT >= 33) android.Manifest.permission.READ_MEDIA_IMAGES else android.Manifest.permission.READ_EXTERNAL_STORAGE

    /** Everything to request at once (adds the partial-access permission from Android 14). */
    val imagePermissions: Array<String> get() = imagePermissions(android.os.Build.VERSION.SDK_INT)

    fun imageAccess(ctx: Context): ImageAccess {
        fun granted(p: String) = ctx.checkSelfPermission(p) == android.content.pm.PackageManager.PERMISSION_GRANTED
        return imageAccess(
            android.os.Build.VERSION.SDK_INT,
            full = granted(imagePermission),
            partial = granted("android.permission.READ_MEDIA_VISUAL_USER_SELECTED"),
        )
    }

    /** Full access only: picked photos never include new screenshots. */
    fun hasImageAccess(ctx: Context): Boolean = imageAccess(ctx) == ImageAccess.FULL

    /** Send the picture at [uri] (any format Android can decode). Returns null when sent, else a sentence for the user. */
    suspend fun send(ctx: Context, uri: Uri): String? {
        val stream = try {
            ctx.contentResolver.openInputStream(uri)
        } catch (t: Throwable) {
            Log.e(TAG, "CLIPIMG could not read $uri: $t")
            null
        } ?: return imageSendNotice("not a picture")
        val bytes = readPicture(stream) ?: return imageSendNotice("not a picture")
        return sendBytes(ctx, bytes)
    }

    /**
     * The bytes of a picture already opened (the clipboard's grant is used while Relay's window has focus), read on
     * the IO threads: a copied picture can be 40 MB, never read on the main thread. Null when unreadable or too big.
     */
    suspend fun readPicture(stream: java.io.InputStream): ByteArray? = withContext(Dispatchers.IO) {
        try {
            stream.use { it.readCapped(MAX_SOURCE_BYTES) }
        } catch (t: Throwable) {
            Log.e(TAG, "CLIPIMG could not read the picture: $t")
            null
        }
    }

    /**
     * Send a picture's bytes to the paired PC to put on its clipboard. Anything
     * that is not a PNG is converted first (the PC reads PNG). Returns null when
     * sent, else a sentence for the user.
     */
    suspend fun sendBytes(ctx: Context, bytes: ByteArray, requestedPeerId: String? = null): String? =
        sendPicture(ctx, bytes, requestedPeerId)?.notice

    /** Like [sendBytes], and says why a picture was not sent. */
    suspend fun sendPicture(ctx: Context, bytes: ByteArray, requestedPeerId: String? = null): PictureSendFailure? {
        val node = Bridge.awaitNode() ?: return PictureSendFailure("$APP_NAME is not running", PictureFailure.NoLink)
        val peerId = clipboardImagePeerId(requestedPeerId, Bridge.defaultPeer(ctx)?.id)
        val peer = node.peers().firstOrNull { it.id == peerId }
            ?: return PictureSendFailure(
                if (requestedPeerId != null) "The requesting PC is no longer paired" else "No PC paired. Pair a PC in $APP_NAME first",
                PictureFailure.Off,
            )
        if (requestedPeerId != null) {
            val prefs = Prefs(ctx)
            if (!prefs.pcFlag(requestedPeerId, "clipboard_sync") || !prefs.clipboardImages) {
                return PictureSendFailure("Share clipboard or Share copied images is off for the requesting PC on the phone", PictureFailure.Off)
            }
        }
        val png = toPng(bytes) ?: return PictureSendFailure(imageSendNotice("not a picture"), PictureFailure.NotAPicture)
        if (png.size > MAX_IMAGE_BYTES) return PictureSendFailure(imageSendNotice("too large"), PictureFailure.TooLarge)
        return sendPng(ctx, node, peer, png)
    }

    /**
     * The touch-pause push of a copied picture: to every PC whose own Share clipboard switch is on (the PCs copied
     * text goes to), never to one whose switch is off. [missing] picks the PCs still to send to (a retry skips those
     * that have it) and [delivered] hears of each PC that got it. Null when every one got it.
     */
    suspend fun pushPicture(
        ctx: Context,
        bytes: ByteArray,
        missing: (List<String>) -> List<String> = { it },
        delivered: (String) -> Unit = {},
    ): PictureSendFailure? {
        val node = Bridge.awaitNode() ?: return PictureSendFailure("$APP_NAME is not running", PictureFailure.NoLink)
        val prefs = Prefs(ctx)
        val peers = node.peers()
        val ids = peers.map { it.id }
        val targets = pictureTargets(ids, prefs.pcsWithFlag("clipboard_sync", ids))
        if (targets.isEmpty() || !prefs.clipboardImages) {
            return PictureSendFailure("Share clipboard or Share copied images is off on the phone", PictureFailure.Off)
        }
        // A retry: only the PCs that missed this copy, never one that has it already.
        val toSend = missing(targets)
        if (toSend.isEmpty()) return null
        val png = toPng(bytes) ?: return PictureSendFailure(imageSendNotice("not a picture"), PictureFailure.NotAPicture)
        if (png.size > MAX_IMAGE_BYTES) return PictureSendFailure(imageSendNotice("too large"), PictureFailure.TooLarge)
        // Only the default PC's outcome feeds the status line: another PC that is away must not mark the link failed.
        val default = Bridge.defaultPeer(ctx)?.id
        return pushFailure(
            toSend.mapNotNull { id ->
                peers.firstOrNull { it.id == id }?.let { peer ->
                    sendPng(ctx, node, peer, png, report = id == default).also { if (it == null) delivered(id) }
                }
            },
        )
    }

    private suspend fun sendPng(ctx: Context, node: uniffi.pb_ffi.PbNode, peer: uniffi.pb_ffi.PbPeer, png: ByteArray, report: Boolean = true): PictureSendFailure? {
        val tmp = File(ctx.cacheDir, "send-${System.nanoTime()}.png")
        return try {
            tmp.writeBytes(png)
            val fd = ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY).detachFd()
            node.sendClipboardImageFd(peer.id, fd)
            Log.i(TAG, "CLIPIMG sent ${png.size} bytes to ${peer.name}")
            if (report) Bridge.attemptDone(ctx, reached = true)
            Timeline.add(clipImageEntry(Bridge.shownName(peer.id, peer.name), TlDir.ToPc, png.size.toLong(), pngDims(png)))
            null
        } catch (t: Throwable) {
            Log.e(TAG, "CLIPIMG send failed: $t")
            if (report) Bridge.attemptDone(ctx, reached = false)
            PictureSendFailure(imageSendNotice(t.message.orEmpty()), pictureFailure(t.message))
        } finally {
            tmp.delete()
        }
    }

    private fun toPng(bytes: ByteArray): ByteArray? {
        if (isPngBytes(bytes)) return bytes
        // Size first: a 40 MB photo can be over 100 megapixels, far more memory than a decode may take.
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        runCatching { BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds) }
        val opts = BitmapFactory.Options().apply { inSampleSize = decodeSampleSize(bounds.outWidth, bounds.outHeight) }
        val bmp = try {
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, opts)
        } catch (t: Throwable) {
            null
        } ?: return null
        return try {
            ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        } catch (t: Throwable) {
            Log.e(TAG, "CLIPIMG convert failed: $t")
            null
        } finally {
            bmp.recycle()
        }
    }
}

/** Everything in the stream, or null if it is longer than [limit] bytes. */
fun java.io.InputStream.readCapped(limit: Long): ByteArray? {
    val out = ByteArrayOutputStream()
    val buf = ByteArray(64 * 1024)
    var total = 0L
    while (true) {
        val n = read(buf)
        if (n < 0) break
        total += n
        if (total > limit) return null
        out.write(buf, 0, n)
    }
    return out.toByteArray()
}

/** Pixels a picture may decode to before it is sent: 16 MP, 64 MB in memory. */
const val MAX_DECODE_PIXELS = 16L * 1024 * 1024

/** The smallest power-of-two downsampling that keeps a [w] x [h] picture within [maxPixels]. */
fun decodeSampleSize(w: Int, h: Int, maxPixels: Long = MAX_DECODE_PIXELS): Int {
    if (w <= 0 || h <= 0) return 1
    var s = 1
    while ((w / s).toLong() * (h / s) > maxPixels) s *= 2
    return s
}
