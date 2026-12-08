package sh.zeron.android.ui.composer

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.util.LruCache
import android.util.Size
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import sh.zeron.android.ui.rememberReduceMotion

internal enum class PhotoAccess { Full, Partial, Denied }

internal fun photoPermissions(): Array<String> = when {
    Build.VERSION.SDK_INT >= 34 -> arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
    Build.VERSION.SDK_INT >= 33 -> arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO)
    else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
}

internal fun photoAccess(context: Context): PhotoAccess {
    fun granted(p: String) = ContextCompat.checkSelfPermission(context, p) == PackageManager.PERMISSION_GRANTED
    return when {
        Build.VERSION.SDK_INT >= 33 && granted(Manifest.permission.READ_MEDIA_IMAGES) && granted(Manifest.permission.READ_MEDIA_VIDEO) -> PhotoAccess.Full
        Build.VERSION.SDK_INT >= 33 && (granted(Manifest.permission.READ_MEDIA_IMAGES) || granted(Manifest.permission.READ_MEDIA_VIDEO)) -> PhotoAccess.Partial
        Build.VERSION.SDK_INT >= 34 && granted(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) -> PhotoAccess.Partial
        Build.VERSION.SDK_INT < 33 && granted(Manifest.permission.READ_EXTERNAL_STORAGE) -> PhotoAccess.Full
        else -> PhotoAccess.Denied
    }
}

internal class RecentMedia(val uri: Uri, val seconds: Long?)

internal suspend fun recentMedia(context: Context, limit: Int = 240): List<RecentMedia> = withContext(Dispatchers.IO) {
    val image = MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE
    val video = MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
    runCatching {
        context.contentResolver.query(
            MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL),
            arrayOf(MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.MEDIA_TYPE, MediaStore.MediaColumns.DURATION),
            "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN ($image, $video)",
            null,
            "${MediaStore.MediaColumns.DATE_ADDED} DESC",
        )?.use { cursor ->
            val id = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns._ID)
            val type = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.MEDIA_TYPE)
            val duration = cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.DURATION)
            buildList {
                while (size < limit && cursor.moveToNext()) {
                    val isVideo = cursor.getInt(type) == video
                    val base = if (isVideo) MediaStore.Video.Media.EXTERNAL_CONTENT_URI else MediaStore.Images.Media.EXTERNAL_CONTENT_URI
                    val seconds = if (isVideo) (cursor.getLong(duration) + 500) / 1000 else null
                    add(RecentMedia(ContentUris.withAppendedId(base, cursor.getLong(id)), seconds))
                }
            }
        }
    }.getOrNull() ?: emptyList()
}

private object Thumbnails {
    val cache = LruCache<Uri, ImageBitmap>(180)

    suspend fun load(context: Context, uri: Uri): ImageBitmap? = cache.get(uri) ?: withContext(Dispatchers.IO) {
        runCatching { context.contentResolver.loadThumbnail(uri, Size(320, 320), null).asImageBitmap() }
            .getOrNull()
            ?.also { cache.put(uri, it) }
    }
}

@Composable
internal fun RecentPhotosGrid(
    media: List<RecentMedia>,
    selected: List<Uri>,
    onToggle: (Uri) -> Unit,
    modifier: Modifier = Modifier,
    contentPadding: PaddingValues = PaddingValues(0.dp),
    header: (@Composable () -> Unit)? = null,
) {
    LazyVerticalGrid(
        GridCells.Fixed(3),
        modifier = modifier.semantics { contentDescription = "Recent photos" },
        contentPadding = contentPadding,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        header?.let { item(span = { GridItemSpan(maxLineSpan) }) { it() } }
        items(media, key = { it.uri.toString() }) { item ->
            val order = selected.indexOf(item.uri).takeIf { it >= 0 }?.plus(1)
            PhotoCell(item, order) { onToggle(item.uri) }
        }
    }
}

@Composable
private fun PhotoCell(item: RecentMedia, order: Int?, onClick: () -> Unit) {
    val context = LocalContext.current
    val uri = item.uri
    val kind = if (item.seconds != null) "Video" else "Photo"
    var thumb by remember(uri) { mutableStateOf(Thumbnails.cache.get(uri)) }
    LaunchedEffect(uri) { if (thumb == null) thumb = Thumbnails.load(context, uri) }
    val scale by animateFloatAsState(if (order != null) 0.92f else 1f, if (rememberReduceMotion()) snap() else spring(), label = "photo-scale")
    Box(
        Modifier
            .aspectRatio(1f)
            .background(MaterialTheme.colorScheme.surfaceContainerHighest)
            .semantics {
                contentDescription = if (order != null) "$kind, selected $order" else kind
                selected = order != null
            }
            .clickable(onClick = onClick),
    ) {
        thumb?.let {
            Image(
                it,
                null,
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .fillMaxSize()
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                    }
                    .clip(MaterialTheme.shapes.small),
            )
        }
        item.seconds?.let { s ->
            Text(
                "${s / 60}:${(s % 60).toString().padStart(2, '0')}",
                color = Color.White,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                style = TextStyle(shadow = Shadow(Color.Black.copy(alpha = 0.6f), blurRadius = 4f)),
                modifier = Modifier.align(Alignment.BottomEnd).padding(end = 6.dp, bottom = 5.dp),
            )
        }
        order?.let { Badge(it, Modifier.align(Alignment.TopEnd).padding(6.dp)) }
    }
}

@Composable
private fun Badge(order: Int, modifier: Modifier) {
    Surface(
        shape = CircleShape,
        color = MaterialTheme.colorScheme.primary,
        contentColor = MaterialTheme.colorScheme.onPrimary,
        border = BorderStroke(1.5.dp, Color.White),
        modifier = modifier.size(24.dp),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text("$order", fontSize = 13.sp, fontWeight = FontWeight.Bold)
        }
    }
}
