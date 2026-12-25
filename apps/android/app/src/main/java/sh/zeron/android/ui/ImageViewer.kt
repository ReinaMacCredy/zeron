package sh.zeron.android.ui

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.PictureFit
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import kotlin.math.abs

@Composable
fun ImageViewer(image: ImageBitmap, onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Picture(image, onDismiss)
    }
}

/** A picture no larger than a canvas draws. */
suspend fun decodePicture(bytes: ByteArray): ImageBitmap? = withContext(Dispatchers.Default) {
    runCatching {
        ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) { decoder, info, _ ->
            var sample = 1
            while (info.size.width.toLong() * info.size.height * 4 / (sample * sample) > MAX_DRAWN_BYTES) sample *= 2
            decoder.setTargetSampleSize(sample)
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            decoder.setOnPartialImageListener { true }
        }.asImageBitmap()
    }.getOrNull()
}

private const val MAX_DRAWN_BYTES = 100L shl 20

/** The largest a picture is shown before it is zoomed, with the phone as it is held. */
fun screenFit(context: Context): PictureFit {
    val screen = context.resources.displayMetrics
    return PictureFit(screen.widthPixels.toUInt(), screen.heightPixels.toUInt())
}

/** A dialog's content: the picture, to zoom, share and pull away. Zoomed or shared, it is fetched as it is. */
@Composable
fun Picture(image: ImageBitmap, onDismiss: () -> Unit, name: String = "image.png", original: (suspend () -> ByteArray)? = null) {
    DialogSystemBars(lightIcons = true)
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var whole by remember { mutableStateOf<ImageBitmap?>(null) }
    var sharing by remember { mutableStateOf(false) }
    LaunchedEffect(scale > 1f) {
        if (scale > 1f && whole == null && original != null) whole = runCatching { original() }.getOrNull()?.let { decodePicture(it) }
    }
    val drag = remember { Animatable(0f) }
    val fade = (1f - abs(drag.value) / 900f).coerceIn(0.3f, 1f)
    Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = fade)).testTag("image-viewer")) {
        Image(
            whole ?: image,
            contentDescription = "Image",
            contentScale = ContentScale.Fit,
            modifier = Modifier
                .fillMaxSize()
                .pointerInput(Unit) {
                    detectTapGestures(onDoubleTap = { at ->
                        if (scale > 1f) {
                            scale = 1f
                            offset = Offset.Zero
                        } else {
                            scale = 2.5f
                            offset = (Offset(size.width / 2f, size.height / 2f) - at) * 1.5f
                        }
                    })
                }
                .pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false)
                        var dismissing = false
                        do {
                            val event = awaitPointerEvent()
                            val zoom = event.calculateZoom()
                            val pan = event.calculatePan()
                            if (event.changes.size > 1 || scale > 1f) {
                                scale = (scale * zoom).coerceIn(1f, 5f)
                                val maxX = size.width * (scale - 1f) / 2f
                                val maxY = size.height * (scale - 1f) / 2f
                                offset = Offset(
                                    (offset.x + pan.x * scale).coerceIn(-maxX, maxX),
                                    (offset.y + pan.y * scale).coerceIn(-maxY, maxY),
                                )
                                if (scale == 1f) offset = Offset.Zero
                                event.changes.forEach { if (it.positionChanged()) it.consume() }
                            } else if (abs(pan.y) > abs(pan.x) || dismissing) {
                                dismissing = true
                                scope.launch { drag.snapTo(drag.value + pan.y) }
                                event.changes.forEach { if (it.positionChanged()) it.consume() }
                            }
                        } while (event.changes.any { it.pressed })
                        if (dismissing) {
                            if (abs(drag.value) > 120.dp.toPx()) onDismiss() else scope.launch { drag.animateTo(0f) }
                        }
                    }
                }
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y + drag.value
                },
        )
        Box(Modifier.fillMaxSize().safeDrawingPadding().padding(12.dp)) {
            TonalCircleButton(
                ZIcons.Close, "Close image preview", onClick = onDismiss,
                modifier = Modifier.align(Alignment.TopStart), size = 44.dp,
                container = Color.White.copy(alpha = 0.16f), content = Color.White,
            )
            TonalCircleButton(
                ZIcons.Share, "Share image",
                onClick = {
                    if (sharing) return@TonalCircleButton
                    sharing = true
                    scope.launch {
                        runCatching { share(context, name, original?.invoke() ?: png(image)) }
                            .onFailure { if (it !is CancellationException) Toast.makeText(context, "Couldn't load the picture to share", Toast.LENGTH_SHORT).show() }
                        sharing = false
                    }
                },
                modifier = Modifier.align(Alignment.TopEnd), size = 44.dp,
                container = Color.White.copy(alpha = 0.16f), content = Color.White,
            )
            if (sharing) CircularProgressIndicator(Modifier.align(Alignment.TopEnd).size(44.dp), strokeWidth = 2.dp, color = Color.White)
        }
    }
}

private suspend fun png(image: ImageBitmap): ByteArray = withContext(Dispatchers.Default) {
    ByteArrayOutputStream().also { image.asAndroidBitmap().compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
}

private suspend fun share(context: Context, name: String, bytes: ByteArray) {
    val file = withContext(Dispatchers.IO) {
        val dir = File(context.cacheDir, "shared").apply { mkdirs() }
        File(dir, name.substringAfterLast('/').substringAfterLast('\\').ifEmpty { "image.png" }).also { it.writeBytes(bytes) }
    }
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)
    val send = Intent(Intent.ACTION_SEND)
        .setType(MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "image/*")
        .putExtra(Intent.EXTRA_STREAM, uri)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = ClipData.newRawUri(null, uri)
    context.startActivity(Intent.createChooser(send, null))
}
