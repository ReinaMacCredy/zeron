package sh.zeron.android.transcript

import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import sh.zeron.android.design.TranscriptPalette
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.ColorRole
import uniffi.zeron_core.ControlStage
import uniffi.zeron_core.ControlStill

/** The newest picture of each run in a chat, kept across row reuse until the next one is here. */
class RunPictures {
    internal val shown = mutableStateMapOf<String, Pair<ControlStill, ImageBitmap>>()
}

@Composable
fun ControlPicture(state: TranscriptState, stage: ControlStage, palette: TranscriptPalette, actions: TranscriptActions) {
    val wanted by rememberUpdatedState(stage.picture)
    LaunchedEffect(stage.turn) {
        // One at a time: on a slow link the pictures in between are skipped, not queued.
        snapshotFlow { wanted }.collect { still ->
            if (still == null || state.runPictures.shown[stage.turn]?.first == still) return@collect
            actions.runPicture(stage.turn, still.seq)?.let { state.runPictures.shown[stage.turn] = still to it }
        }
    }
    val accent = Color(palette[ColorRole.ACCENT])
    val corner = 14.dp * (stage.bar / 44f)
    val shape = RoundedCornerShape(topStart = corner, topEnd = corner)
    Box(
        Modifier
            .fillMaxSize()
            .semantics { contentDescription = stage.label }
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClickLabel = "Open full screen") { actions.openRun(stage.turn) }
            .padding(bottom = stage.bar.dp),
    ) {
        Box(Modifier.fillMaxSize().clip(shape).background(Color(palette[ColorRole.CHIP_BACKGROUND])), contentAlignment = Alignment.Center) {
            Crossfade(state.runPictures.shown[stage.turn]?.second, animationSpec = tween(180), label = "run picture") { image ->
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    when {
                        image == null -> ZIcon(if (stage.app) ZIcons.Monitor else ZIcons.Globe, null, Modifier.size(28.dp), tint = Color(palette[ColorRole.TEXT_TERTIARY]))
                        // An app's window shows whole; a page fills the width from its top.
                        stage.app -> Image(image, null, Modifier.padding(14.dp).aspectRatio(image.width.toFloat() / image.height).clip(RoundedCornerShape(8.dp)))
                        else -> Image(image, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.FillWidth)
                    }
                }
            }
        }
        if (stage.running) Box(Modifier.fillMaxSize().border(2.dp, accent.copy(alpha = 0.75f), shape))
        if (stage.live) StepMarks(stage, accent, Color(palette[ColorRole.TEXT]).copy(alpha = 0.22f), Modifier.align(Alignment.BottomStart))
    }
}

@Composable
private fun StepMarks(stage: ControlStage, accent: Color, rest: Color, modifier: Modifier) {
    val pulse by rememberInfiniteTransition(label = "step").animateFloat(0.25f, 1f, infiniteRepeatable(tween(1100), RepeatMode.Reverse), label = "step")
    Canvas(modifier.fillMaxWidth().height(2.dp)) {
        val count = stage.marks.toInt() + 1
        val gap = 2.dp.toPx()
        val each = minOf(22.dp.toPx(), (size.width - gap * (count - 1)) / count).coerceAtLeast(1f)
        for (i in 0 until count) {
            val color = when {
                i < count - 1 -> accent
                stage.running -> accent.copy(alpha = pulse)
                else -> rest
            }
            drawRoundRect(color, Offset(i * (each + gap), 0f), Size(each, size.height), CornerRadius(1.dp.toPx()))
        }
    }
}
