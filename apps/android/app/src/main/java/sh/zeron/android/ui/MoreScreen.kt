package sh.zeron.android.ui

import android.view.HapticFeedbackConstants
import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import sh.zeron.android.core.AppModel
import sh.zeron.android.design.LocalDarkTheme
import sh.zeron.android.design.ProjectColors
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.composer.askColor

private class MoreTile(val title: String, @DrawableRes val icon: Int, val tint: Int, val badge: Int = 0, val pinned: Boolean = false, val onLongClick: (() -> Unit)? = null, val onClick: () -> Unit)

@Composable
fun MoreScreen(
    model: AppModel,
    tasksPinned: Boolean,
    tasksBadge: Int,
    leading: @Composable () -> Unit,
    onPinTasks: (Boolean) -> Unit,
    onTasks: () -> Unit,
    onSettings: () -> Unit,
    onOpenRoute: (String) -> Unit,
) {
    val workspace by model.workspace.collectAsState()
    val hosts = workspace?.devices.orEmpty().filter { it.isExecutionHost }
    val view = LocalView.current
    val tiles = listOf(
        MoreTile("Tasks", ZIcons.TabTasks, 2, badge = tasksBadge, pinned = tasksPinned, onLongClick = {
            view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            onPinTasks(!tasksPinned)
        }, onClick = onTasks),
        MoreTile("Pull requests", ZIcons.PullRequest, 5) { onOpenRoute("prs") },
        MoreTile("Usage", ZIcons.Usage, 4) {
            val host = hosts.firstOrNull { it.online } ?: hosts.firstOrNull()
            if (host == null) model.toast("No device in this workspace.") else onOpenRoute("page:usage@${host.name}")
        },
        MoreTile("Docs", ZIcons.Docs, 7) { onOpenRoute("docs") },
    )
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        ShellTopBar(
            leading = leading,
            trailing = { TonalCircleButton(ZIcons.Settings, "Settings", onClick = onSettings, size = 44.dp, container = MaterialTheme.colorScheme.surfaceContainerHighest) },
        )
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 22.dp, vertical = 12.dp)) {
            for (pair in tiles.chunked(2)) {
                Row(Modifier.fillMaxWidth().padding(bottom = 16.dp), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    for (tile in pair) Tile(tile, Modifier.weight(1f))
                    if (pair.size == 1) Spacer(Modifier.weight(1f))
                }
            }
            Text(
                "Press and hold Tasks to ${if (tasksPinned) "unpin it from" else "pin it to"} the tab bar",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.outline,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
            )
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Tile(tile: MoreTile, modifier: Modifier) {
    val shape = RoundedCornerShape(24.dp)
    val tint = ProjectColors.color(tile.tint, LocalDarkTheme.current)
    Box(
        modifier
            .height(112.dp)
            .shadow(2.dp, shape)
            .clip(shape)
            .background(cardColor())
            .combinedClickable(
                onClick = tile.onClick,
                onLongClick = tile.onLongClick,
                onLongClickLabel = tile.onLongClick?.let { if (tile.pinned) "Unpin from tab bar" else "Pin to tab bar" },
            )
            .semantics {
                contentDescription = listOfNotNull(tile.title, if (tile.badge > 0) "${tile.badge} need you" else null, if (tile.pinned) "in tab bar" else null).joinToString(", ")
            }
            .padding(18.dp),
    ) {
        Text(tile.title, style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold), modifier = Modifier.align(Alignment.TopStart))
        if (tile.badge > 0) {
            Box(Modifier.align(Alignment.TopEnd).size(24.dp).clip(CircleShape).background(askColor()), contentAlignment = Alignment.Center) {
                Text("${tile.badge}", style = MaterialTheme.typography.labelMedium, color = Color.White)
            }
        }
        ZIcon(tile.icon, null, Modifier.align(Alignment.BottomStart).size(26.dp), tint = tint)
        if (tile.pinned) {
            Text("In tab bar", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.align(Alignment.BottomEnd))
        }
    }
}
