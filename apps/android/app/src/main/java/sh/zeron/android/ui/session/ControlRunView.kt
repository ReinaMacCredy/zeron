package sh.zeron.android.ui.session

import android.graphics.BitmapFactory
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.DialogSystemBars
import sh.zeron.android.ui.TonalCircleButton
import uniffi.zeron_core.ControlRun
import uniffi.zeron_core.ControlStill
import uniffi.zeron_core.SessionHandle

suspend fun SessionHandle.runPicture(turn: String, seq: UInt): ImageBitmap? {
    val bytes = runCatching { controlPicture(turn, seq) }.getOrNull() ?: return null
    return withContext(Dispatchers.Default) { BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap() }
}

/**
 * A run full screen: its pictures one step at a time. While it runs the newest step shows, until the
 * person goes back to an older one.
 */
@Composable
fun ControlRunView(run: ControlRun, picture: suspend (UInt) -> ImageBitmap?, onStop: () -> Unit, onDismiss: () -> Unit) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        DialogSystemBars(lightIcons = true)
        val pager = rememberPagerState(initialPage = (run.steps.size - 1).coerceAtLeast(0)) { run.steps.size }
        val scope = rememberCoroutineScope()
        var count by remember { mutableStateOf(run.steps.size) }
        // The newest picture, so a step that begins shows it at once until its own is here.
        var last by remember { mutableStateOf<Pair<ControlStill, ImageBitmap>?>(null) }
        LaunchedEffect(run.steps.size) {
            val atNewest = pager.currentPage >= count - 1
            count = run.steps.size
            if (atNewest && count > 0) pager.scrollToPage(count - 1)
        }
        val page = pager.currentPage
        val newest = page >= run.steps.size - 1
        Column(
            Modifier.fillMaxSize().background(Color.Black).safeDrawingPadding().padding(vertical = 8.dp).testTag("control-run"),
        ) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                TonalCircleButton(ZIcons.Close, "Close", onClick = onDismiss, size = 44.dp, container = Color.White.copy(alpha = 0.16f), content = Color.White)
                Text(
                    run.title,
                    Modifier.weight(1f).padding(horizontal = 12.dp),
                    color = Color.White,
                    fontWeight = FontWeight.SemiBold,
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.titleSmall,
                )
                if (run.live) {
                    TonalCircleButton(ZIcons.Stop, "Stop", onClick = onStop, size = 44.dp, container = Color.White.copy(alpha = 0.16f), content = Color.White)
                } else {
                    Box(Modifier.size(44.dp))
                }
            }
            HorizontalPager(pager, Modifier.weight(1f).fillMaxWidth().padding(vertical = 12.dp), key = { run.steps[it].seq.toInt() }) { i ->
                val step = run.steps[i]
                val image by produceState(last?.takeIf { it.first == step.picture }, run.turn, step.picture) {
                    val wanted = step.picture ?: return@produceState
                    // A scroll that goes on has no picture of its own until it ends again: its last one stays.
                    if (value?.let { it.first == wanted || it.first.seq > wanted.seq } == true) return@produceState
                    val loaded = wanted to (picture(wanted.seq) ?: return@produceState)
                    value = loaded
                    if ((last?.first?.seq ?: 0u) <= wanted.seq) last = loaded
                }
                Box(Modifier.fillMaxSize().padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                    val shown = image?.second
                    if (shown != null) {
                        Image(shown, step.label, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
                    } else if (step.picture == null) {
                        Text("No picture of this step", color = Color.White.copy(alpha = 0.5f), style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
            Column(Modifier.padding(horizontal = 20.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        if (newest && (run.live || run.steps.isEmpty())) run.status else run.steps[page.coerceAtMost(run.steps.size - 1)].label,
                        Modifier.weight(1f).testTag("control-run-step"),
                        color = Color.White,
                        fontWeight = FontWeight.Medium,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    if (run.steps.isNotEmpty()) {
                        Text("${page + 1} of ${run.steps.size}", color = Color.White.copy(alpha = 0.65f), style = MaterialTheme.typography.bodySmall)
                    }
                }
                StepTicks(run.steps.size, page) { i -> scope.launch { pager.scrollToPage(i) } }
            }
        }
    }
}

@Composable
private fun StepTicks(total: Int, at: Int, onPick: (Int) -> Unit) {
    val accent = MaterialTheme.colorScheme.primary
    val space = if (total > 40) 1.dp else 3.dp
    Canvas(
        Modifier.fillMaxWidth().height(44.dp).pointerInput(total) {
            if (total == 0) return@pointerInput
            fun pick(x: Float) {
                val gap = space.toPx()
                val each = minOf(48.dp.toPx(), (size.width - gap * (total - 1)) / total)
                onPick((x / (each + gap)).toInt().coerceIn(0, total - 1))
            }
            awaitEachGesture {
                val down = awaitFirstDown()
                pick(down.position.x)
                do {
                    val event = awaitPointerEvent()
                    event.changes.firstOrNull()?.let {
                        pick(it.position.x)
                        it.consume()
                    }
                } while (event.changes.any { it.pressed })
            }
        },
    ) {
        val gap = space.toPx()
        val each = minOf(48.dp.toPx(), (size.width - gap * (total - 1)) / total.coerceAtLeast(1))
        for (i in 0 until total) {
            val h = (if (i == at) 8.dp else 4.dp).toPx()
            drawRoundRect(
                if (i == at) accent else Color.White.copy(alpha = 0.24f),
                topLeft = Offset(i * (each + gap), (size.height - h) / 2),
                size = Size(each.coerceAtLeast(1f), h),
                cornerRadius = CornerRadius(2.dp.toPx()),
            )
        }
    }
}
