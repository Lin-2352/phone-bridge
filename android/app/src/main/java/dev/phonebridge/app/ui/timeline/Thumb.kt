package dev.phonebridge.app.ui.timeline

import android.content.Context
import android.net.Uri
import android.util.LruCache
import android.util.Size
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import dev.phonebridge.app.Radius
import dev.phonebridge.app.TlEntry
import dev.phonebridge.app.TlKind
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private val PICTURES = setOf("jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "bmp", "mp4", "mov", "mkv", "webm", "3gp")

/** Whether [e] is something to look at: a copied picture, or a photo or video file. */
fun isPicture(e: TlEntry): Boolean =
    e.kind == TlKind.ClipImage || e.kind == TlKind.File && e.name.orEmpty().substringAfterLast('.', "").lowercase() in PICTURES

private const val PX = 128

/** The last pictures shown, so a row scrolled back in has its own at once. */
private val kept = LruCache<String, ImageBitmap>(48)

private suspend fun load(ctx: Context, uri: String): ImageBitmap? = withContext(Dispatchers.IO) {
    // Moved, deleted, no longer readable or not a picture after all: the row keeps its icon.
    runCatching { ctx.contentResolver.loadThumbnail(Uri.parse(uri), Size(PX, PX), null).asImageBitmap() }.getOrNull()
}?.also { kept.put(uri, it) }

/** A 40 dp square: the picture [e] saved, or the icon of its kind on [fill]. */
@Composable
fun EntryMark(e: TlEntry, ink: Color, fill: Color) {
    val ctx = LocalContext.current
    val uri = e.uri.takeIf { isPicture(e) }
    val picture by produceState(uri?.let(kept::get), uri) { if (uri != null && value == null) value = load(ctx, uri) }
    Box(Modifier.size(40.dp).clip(RoundedCornerShape(Radius.chip)).background(fill), Alignment.Center) {
        val p = picture
        if (p != null) Image(p, null, Modifier.size(40.dp), contentScale = ContentScale.Crop) else Icon(kindIcon(if (isPicture(e)) TlKind.ClipImage else e.kind), null, tint = ink)
    }
}
