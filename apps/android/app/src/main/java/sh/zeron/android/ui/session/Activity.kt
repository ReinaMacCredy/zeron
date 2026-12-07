package sh.zeron.android.ui.session

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.rememberReduceMotion
import sh.zeron.android.ui.warningColor
import uniffi.zeron_core.AgentRunState

class ActivitySummary(val asks: Int, val working: Int, val shells: Int, val terminals: Int, val sideChats: Int, val review: Boolean) {
    private val parts: List<String> = listOfNotNull(
        when {
            asks > 0 -> "$asks need${if (asks == 1) "s" else ""} you"
            working > 0 -> "$working working"
            else -> null
        },
        if (asks > 0 && working > 0) "$working working" else null,
        if (shells > 0) "$shells shell${if (shells == 1) "" else "s"}" else null,
        if (terminals > 0) "$terminals terminal${if (terminals == 1) "" else "s"}" else null,
        if (sideChats > 0) "$sideChats side chat${if (sideChats == 1) "" else "s"}" else null,
        if (review) "review" else null,
    )
    val isEmpty: Boolean get() = parts.isEmpty()
    val title: String get() = parts.firstOrNull().orEmpty()
    val tails: List<String> get() = parts.drop(1)
    val line: String get() = parts.joinToString(" · ")
}

@Composable
fun ActivityPill(summary: ActivitySummary, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val tails = summary.tails
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = scheme.surfaceContainerHigh,
        contentColor = scheme.onSurfaceVariant,
        modifier = Modifier.height(32.dp).semantics { contentDescription = "Activity, ${summary.line}" },
    ) {
        Row(Modifier.padding(start = 11.dp, end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            when {
                summary.asks > 0 -> Box(Modifier.size(7.dp).clip(CircleShape).background(warningColor()))
                summary.working > 0 -> RunGlyph(AgentRunState.WORKING)
                else -> ZIcon(ZIcons.Bot, null, Modifier.size(16.dp))
            }
            Spacer(Modifier.width(8.dp))
            Text(
                summary.title,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                color = if (summary.asks > 0) warningColor() else scheme.onSurface,
                maxLines = 1,
            )
            val shown = tails.take(2)
            if (shown.isNotEmpty()) {
                Text(
                    shown.joinToString("") { " · $it" },
                    style = MaterialTheme.typography.labelLarge,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
            if (tails.size > 2) Text(" +${tails.size - 2}", style = MaterialTheme.typography.labelLarge, maxLines = 1)
            Spacer(Modifier.width(4.dp))
            ZIcon(ZIcons.ChevronRight, null, Modifier.size(16.dp))
        }
    }
}

@Composable
fun QueuePill(count: Int, open: Boolean, onClick: () -> Unit) {
    val reduce = rememberReduceMotion()
    val turn by animateFloatAsState(if (open) -90f else 90f, if (reduce) androidx.compose.animation.core.snap() else androidx.compose.animation.core.tween(250), label = "queue-chevron")
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.height(32.dp).semantics {
            contentDescription = "$count queued"
            stateDescription = if (open) "Expanded" else "Collapsed"
        },
    ) {
        Row(Modifier.padding(start = 11.dp, end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            ZIcon(ZIcons.Queue, null, Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text("$count queued", style = MaterialTheme.typography.labelLarge, maxLines = 1)
            Spacer(Modifier.width(4.dp))
            ZIcon(ZIcons.ChevronRight, null, Modifier.size(16.dp).graphicsLayer { rotationZ = turn })
        }
    }
}
