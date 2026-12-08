package sh.zeron.android.ui.composer

import android.content.Context
import android.media.MediaMetadataRetriever
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.effect.Presentation
import androidx.media3.transformer.Composition
import androidx.media3.transformer.DefaultEncoderFactory
import androidx.media3.transformer.EditedMediaItem
import androidx.media3.transformer.Effects
import androidx.media3.transformer.ExportException
import androidx.media3.transformer.ExportResult
import androidx.media3.transformer.Transformer
import androidx.media3.transformer.VideoEncoderSettings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID
import kotlin.coroutines.resume
import kotlin.math.min

object VideoShrink {
    private const val AUDIO_BPS = 128_000L
    private const val MAX_VIDEO_BPS = 2_500_000L
    private const val MIN_VIDEO_BPS = 250_000L

    @OptIn(UnstableApi::class)
    suspend fun shrink(context: Context, uri: Uri, budget: Long): File? {
        val (seconds, side) = withContext(Dispatchers.IO) {
            runCatching {
                MediaMetadataRetriever().use { m ->
                    m.setDataSource(context, uri)
                    val ms = m.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: 0L
                    val w = m.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)?.toIntOrNull() ?: 0
                    val h = m.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)?.toIntOrNull() ?: 0
                    val turned = m.extractMetadata(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION)?.toIntOrNull()?.let { it == 90 || it == 270 } == true
                    ms / 1000.0 to ((if (turned) w else h) to min(w, h))
                }
            }.getOrNull() ?: (0.0 to (0 to 0))
        }
        val (height, short) = side
        if (seconds <= 0.0) return null
        val video = min(MAX_VIDEO_BPS, (budget * 8 * 0.9 / seconds).toLong() - AUDIO_BPS)
        if (video < MIN_VIDEO_BPS) return null
        val out = File(context.cacheDir, "shrink-${UUID.randomUUID()}.mp4")
        val done = withContext(Dispatchers.Main) {
            suspendCancellableCoroutine { cont ->
                val transformer = Transformer.Builder(context)
                    .setVideoMimeType(MimeTypes.VIDEO_H264)
                    .setAudioMimeType(MimeTypes.AUDIO_AAC)
                    .setEncoderFactory(
                        DefaultEncoderFactory.Builder(context)
                            .setRequestedVideoEncoderSettings(VideoEncoderSettings.Builder().setBitrate(video.toInt()).build())
                            .build(),
                    )
                    .addListener(object : Transformer.Listener {
                        override fun onCompleted(composition: Composition, exportResult: ExportResult) {
                            if (cont.isActive) cont.resume(true)
                        }

                        override fun onError(composition: Composition, exportResult: ExportResult, exportException: ExportException) {
                            if (cont.isActive) cont.resume(false)
                        }
                    })
                    .build()
                val effects = if (short > 720) Effects(emptyList(), listOf(Presentation.createForHeight(height * 720 / short))) else Effects.EMPTY
                transformer.start(EditedMediaItem.Builder(MediaItem.fromUri(uri)).setEffects(effects).build(), out.path)
                cont.invokeOnCancellation {
                    transformer.cancel()
                    out.delete()
                }
            }
        }
        if (!done || out.length() == 0L || out.length() > budget) {
            out.delete()
            return null
        }
        return out
    }
}
