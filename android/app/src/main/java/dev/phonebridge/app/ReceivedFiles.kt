package dev.phonebridge.app

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.MediaStore
import android.util.Log
import android.webkit.MimeTypeMap
import java.io.File
import dev.phonebridge.app.ui.TransferSignal
import dev.phonebridge.app.ui.Transfers
import uniffi.pb_ffi.PbEvent

private const val TAG = "PhoneBridge"

/** This process has looked for a copy the one before it was killed in. */
@Volatile private var halfSaveChecked = false

/** One save at a time: the service's own, and "Save again", which may run before there is a service. */
private val saving = Any()

/** Of the folders Relay still holds, those it can let go: not the one in use, and with no file History can open. */
internal fun foldersToLetGo(held: List<String>, current: String?, kept: List<String>): List<String> =
    held.filter { tree -> tree != current && kept.none { isUnderTree(it, tree) } }

/** After a new save folder: access to an older one stays while History lists a file in it, or that file could not be opened. */
internal fun letGoOfOldFolders(ctx: Context, current: Uri?) {
    val held = ctx.contentResolver.persistedUriPermissions.map { it.uri.toString() }
    for (tree in foldersToLetGo(held, current?.toString(), Timeline.entries.value.mapNotNull { it.uri })) {
        runCatching {
            ctx.contentResolver.releasePersistableUriPermission(Uri.parse(tree), Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        }
    }
}

/** Puts a received file where the person keeps them, and never loses the only copy. */
internal class ReceivedFiles(private val ctx: Context, private val notes: EventNotes) {
    /** Once per process, before the received files are offered again: a copy the last process was killed in goes. */
    fun dropHalfSave() {
        if (halfSaveChecked) return
        synchronized(saving) { if (!halfSaveChecked) { dropIt(); halfSaveChecked = true } }
    }

    /** Where it sat in what was sent. A save tried again no longer says, so it is read from where the file lies. */
    private fun folderOf(e: PbEvent.FileReceived): String = e.folder.ifEmpty {
        File(e.path).parentFile?.relativeToOrNull(File(ctx.filesDir, "incoming"))?.invariantSeparatorsPath
            ?.takeUnless { it.startsWith("..") }.orEmpty()
    }

    /** [folder] under the chosen folder [tree], made where it is missing. Each step is looked up anew: it may be gone. */
    private fun folderIn(tree: Uri, folder: String): Uri {
        var dir = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        for (name in folder.split('/').filter { it.isNotEmpty() }) {
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getDocumentId(dir))
            val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE)
            // A created folder that exists already would become "Name (1)".
            val found = ctx.contentResolver.query(children, columns, null, null, null)?.use { c ->
                var id: String? = null
                while (id == null && c.moveToNext()) if (c.getString(1).equals(name, ignoreCase = true) && c.getString(2) == Document.MIME_TYPE_DIR) id = c.getString(0)
                id
            }
            dir = found?.let { DocumentsContract.buildDocumentUriUsingTree(tree, it) }
                ?: DocumentsContract.createDocument(ctx.contentResolver, dir, Document.MIME_TYPE_DIR, name)
                ?: error("couldn't create the folder")
        }
        return dir
    }

    /** The saved copy keeps the date the file had, where storage allows it (the received file carries it). */
    private fun keepDate(uri: Uri, at: Long) {
        if (at <= 0) return
        val kept = runCatching {
            ctx.contentResolver.openFileDescriptor(uri, "rw")?.use { File("/proc/self/fd/${it.fd}").setLastModified(at) }
        }.getOrNull()
        if (kept != true) Log.i(TAG, "FILE saved with today's date: storage does not take another")
    }

    private fun dropIt() {
        val p = Prefs(ctx)
        val uri = p.halfSaved?.let(Uri::parse) ?: return
        val gone = runCatching { DocumentsContract.deleteDocument(ctx.contentResolver, uri) }.getOrDefault(false)
        Log.i(TAG, "FILE cut-off copy of the last run removed=$gone")
        p.halfSaved = null
    }

    /** "Save again" on the notice of a file whose save failed; it says so if it fails once more. */
    fun saveAgain(e: PbEvent.FileReceived) {
        // First, or a service starting now would take this copy for the last run's.
        dropHalfSave()
        if (!File(e.path).exists()) return
        save(e)
        if (File(e.path).exists()) unsavedText(e.name).let { (title, text) -> notes.unsaved(e, title, text) }
    }

    /** Into the folder the user picked, else Downloads/Relay. */
    fun save(e: PbEvent.FileReceived) = synchronized(saving) { saveNow(e) }

    private fun saveNow(e: PbEvent.FileReceived) {
        val src = File(e.path)
        // A started node offers a kept file again while "Save again" copies it: the second one finds it saved.
        if (!src.exists()) { Log.i(TAG, "FILE already saved"); return }
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(src.extension.lowercase()) ?: "application/octet-stream"
        val tree = Prefs(ctx).saveTree
        if (tree != null) {
            var created: Uri? = null
            val saved = try {
                val dir = folderIn(tree, folderOf(e))
                val uri = DocumentsContract.createDocument(ctx.contentResolver, dir, mime, e.name) ?: error("couldn't create the file")
                created = uri
                // Known before the first byte: a kill during the copy must not leave a cut-off file under the real name.
                Prefs(ctx).halfSaved = uri.toString()
                ctx.contentResolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out, 256 * 1024) } }
                uri
            } catch (t: Throwable) {
                // Folder removed, access revoked or full: fall back to Downloads,
                // leaving no half-written copy behind.
                Log.e(TAG, "FILE save to chosen folder failed: $t")
                created?.let { runCatching { DocumentsContract.deleteDocument(ctx.contentResolver, it) } }
                null
            } finally {
                Prefs(ctx).halfSaved = null
            }
            if (saved != null) {
                keepDate(saved, src.lastModified())
                // Only now, with the copy complete and no longer marked half-saved, may the received file go.
                // A file kept after an earlier failed save leaves the kept list too.
                if (afterSaveOf(e, src, saved.toString()).deleteReceived) src.delete()
                Log.i(TAG, "FILE saved ext=${LogFields.extOnly(e.name)} (${e.size} bytes)")
                Timeline.add(fileEntry(Bridge.shownName(e.peerId, e.peerName), TlDir.ToPhone, e.name, e.size.toLong(), saved.toString()))
                shown(e, saved.toString())
                notes.file(e.peerName, e.name, e.size, saved, mime, treeLabel(tree))
                return
            }
        }
        saveToDownloads(e, src, mime)
    }

    /** Move a received file into Downloads/Relay via MediaStore (no storage permission needed). */
    private fun saveToDownloads(e: PbEvent.FileReceived, src: File, mime: String) {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, e.name)
            put(MediaStore.Downloads.MIME_TYPE, mime)
            put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/$APP_NAME" + folderOf(e).let { if (it.isEmpty()) "" else "/$it" })
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val uri = try {
            ctx.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
        } catch (t: Throwable) {
            null
        }
        if (uri == null) return keepReceived(e, src, "storage is not available")
        try {
            ctx.contentResolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out, 256 * 1024) } }
            ctx.contentResolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        } catch (t: Throwable) {
            // No half-written copy in Downloads; the received file itself stays.
            runCatching { ctx.contentResolver.delete(uri, null, null) }
            return keepReceived(e, src, t.javaClass.simpleName)
        }
        keepDate(uri, src.lastModified())
        // Saved: only now does the received copy go (nothing after this can undo the save).
        val after = afterSaveOf(e, src, uri.toString())
        if (after.deleteReceived) src.delete()
        Log.i(TAG, "FILE saved ext=${LogFields.extOnly(e.name)} (${e.size} bytes)")
        Timeline.add(fileEntry(Bridge.shownName(e.peerId, e.peerName), TlDir.ToPhone, e.name, e.size.toLong(), after.rowUri))
        shown(e, uri.toString())
        notes.file(e.peerName, e.name, e.size, uri, mime, "Downloads/$APP_NAME")
    }

    /**
     * Saving failed after the PC was told the file arrived: it stays in Relay's received folder, never deleted. A
     * later start of Relay offers it again, so the save is tried once more then.
     */
    private fun keepReceived(e: PbEvent.FileReceived, src: File, why: String) {
        val after = afterSaveOf(e, src, null)
        if (after.deleteReceived) src.delete()
        Log.e(TAG, "FILE save to Downloads failed ($why), kept ext=${LogFields.extOnly(e.name)}")
        // Offered again at a later start and still not saved: no second row or notice.
        after.rowUri?.let { Timeline.add(fileEntry(Bridge.shownName(e.peerId, e.peerName), TlDir.ToPhone, e.name, e.size.toLong(), it)) }
        shown(e, Uri.fromFile(src).toString())
        after.notice?.let { (title, text) -> notes.unsaved(e, title, text) }
    }

    /** The Transfers row of this file learns where it is. */
    private fun shown(e: PbEvent.FileReceived, uri: String) =
        Transfers.feed(TransferSignal.Saved(e.peerId, e.name, e.size.toLong(), uri))

    /** [afterSave] for this file, with the kept list updated (a saved file leaves it, a newly kept one joins it). */
    private fun afterSaveOf(e: PbEvent.FileReceived, src: File, savedUri: String?): AfterSave {
        val prefs = Prefs(ctx)
        val after = afterSave(e.name, savedUri, src.absolutePath, Uri.fromFile(src).toString(), prefs.keptReceived)
        if (after.kept != prefs.keptReceived) prefs.keptReceived = after.kept
        if (savedUri != null) notes.saved(e.path)
        return after
    }
}
