package sh.zeron.android.ui

import android.content.Context
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.MutableTransitionState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.material3.FilterChip
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import sh.zeron.android.design.HarnessMark
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.AccessMode
import uniffi.zeron_core.ContextCard
import uniffi.zeron_core.profileMenuLabels
import uniffi.zeron_core.reasoningLabel
import kotlin.math.roundToInt

private class AboveAnchor(val gap: Int) : PopupPositionProvider {
    override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize) =
        IntOffset(
            (anchorBounds.left + (anchorBounds.width - popupContentSize.width) / 2).coerceIn(0, (windowSize.width - popupContentSize.width).coerceAtLeast(0)),
            (anchorBounds.top - gap - popupContentSize.height).coerceAtLeast(0),
        )
}

@Composable
fun ComposerCard(onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val reduce = rememberReduceMotion()
    val density = LocalDensity.current
    val shown = remember { MutableTransitionState(false).apply { targetState = true } }
    Popup(
        popupPositionProvider = remember(density) { AboveAnchor(with(density) { 8.dp.roundToPx() }) },
        onDismissRequest = onDismiss,
        properties = PopupProperties(focusable = true),
    ) {
        AnimatedVisibility(
            shown,
            enter = if (reduce) {
                fadeIn(tween(120))
            } else {
                fadeIn(tween(200)) +
                    scaleIn(shellSpec(340, false), initialScale = 0.94f, transformOrigin = TransformOrigin(0.5f, 1f)) +
                    slideInVertically(shellSpec(340, false)) { with(density) { 10.dp.roundToPx() } }
            },
        ) {
            Surface(
                shape = RoundedCornerShape(24.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                shadowElevation = 10.dp,
                modifier = Modifier.widthIn(max = 440.dp).fillMaxWidth().padding(horizontal = 12.dp),
            ) { Column(Modifier.padding(vertical = 8.dp), content = content) }
        }
    }
}

class ModelCardState(
    val harness: String,
    val model: String,
    val efforts: List<String>,
    val effort: String?,
    val fast: Boolean?,
    val access: AccessMode,
    val offered: List<AccessMode>?,
    val plan: Boolean?,
)

@Composable
fun ModelControl(harness: String, model: String, effort: String?, onClick: () -> Unit) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = Color.Transparent,
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.semantics { contentDescription = listOfNotNull("Model", model, effort).joinToString(", ") },
    ) {
        Row(Modifier.heightIn(min = 34.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            HarnessMark(harness, 14.dp)
            Spacer(Modifier.width(6.dp))
            Text(
                model,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 150.dp),
            )
            effort?.let {
                Spacer(Modifier.width(5.dp))
                Text(it, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.outline, maxLines = 1)
            }
        }
    }
}

@Composable
fun contextTone(fraction: Float?): Color = when {
    fraction == null -> MaterialTheme.colorScheme.onSurfaceVariant
    fraction >= 0.9f -> MaterialTheme.colorScheme.error
    fraction >= 0.75f -> warningTint()
    else -> MaterialTheme.colorScheme.onSurfaceVariant
}

fun tokenSize(tokens: ULong): String =
    if (tokens >= 1_000_000uL) "${(tokens.toDouble() / 1_000_000).let { if (it % 1.0 == 0.0) it.toInt().toString() else "%.1f".format(it) }}M" else "${tokens / 1000uL}K"

@Composable
fun ContextRing(fraction: Float?, label: String, onClick: () -> Unit) {
    val tone = contextTone(fraction)
    val track = chipContainer()
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = Color.Transparent,
        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.semantics { contentDescription = "Context, $label" },
    ) {
        Row(Modifier.heightIn(min = 34.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Canvas(Modifier.size(15.dp)) {
                val stroke = 2.dp.toPx()
                drawCircle(track, radius = (size.minDimension - stroke) / 2, style = Stroke(stroke))
                fraction?.let {
                    drawArc(tone, -90f, 360f * it.coerceIn(0f, 1f), false, style = Stroke(stroke, cap = StrokeCap.Round), topLeft = androidx.compose.ui.geometry.Offset(stroke / 2, stroke / 2), size = androidx.compose.ui.geometry.Size(size.width - stroke, size.height - stroke))
                }
            }
            Spacer(Modifier.width(5.dp))
            Text(label, style = MaterialTheme.typography.labelLarge, color = if (fraction != null && fraction >= 0.75f) tone else MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
        }
    }
}

class ModelStars(context: Context) {
    private val prefs = context.getSharedPreferences("models", 0)
    var keys by mutableStateOf(prefs.getStringSet("starred", emptySet())!!.toSet())
        private set

    fun toggle(key: String) {
        keys = if (key in keys) keys - key else keys + key
        prefs.edit().putStringSet("starred", keys).apply()
    }
}

private const val STARRED = "\u0000starred"

@Composable
fun ModelCard(
    state: ModelCardState,
    groups: List<ModelPickerTab>,
    current: Pair<String, String?>,
    note: String? = null,
    profiles: (@Composable () -> Unit)? = null,
    onEffort: (String) -> Unit,
    onFast: () -> Unit,
    onAccess: (AccessMode) -> Unit,
    onPlan: (Boolean) -> Unit,
    onPick: (String, ModelPickerRow) -> Unit,
    onDismiss: () -> Unit,
) {
    val reduce = rememberReduceMotion()
    var models by remember { mutableStateOf(false) }
    ComposerCard(onDismiss) {
        AnimatedContent(
            models,
            transitionSpec = { fadeIn(shellSpec(220, reduce)) togetherWith fadeOut(shellSpec(220, reduce)) using SizeTransform(clip = false) },
            label = "model-card",
        ) { page ->
            if (page) {
                ModelsPage(groups, current, note, profiles, onBack = { models = false }) { key, row ->
                    onPick(key, row)
                    models = false
                }
            } else {
                ModelMain(state, onModels = { models = true }, onEffort, onFast, onAccess, onPlan)
            }
        }
    }
}

@Composable
private fun ModelMain(
    state: ModelCardState,
    onModels: () -> Unit,
    onEffort: (String) -> Unit,
    onFast: () -> Unit,
    onAccess: (AccessMode) -> Unit,
    onPlan: (Boolean) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(
                Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(16.dp))
                    .clickable(onClickLabel = "Models", onClick = onModels)
                    .padding(horizontal = 10.dp, vertical = 8.dp),
            ) {
                Text(
                    state.effort?.let { reasoningLabel(it) } ?: state.model,
                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                    maxLines = 1,
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    HarnessMark(state.harness, 14.dp)
                    Spacer(Modifier.width(6.dp))
                    Text(state.model, style = MaterialTheme.typography.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                    ZIcon(ZIcons.ChevronRight, null, Modifier.size(16.dp), tint = scheme.onSurfaceVariant)
                }
            }
            state.fast?.let { on ->
                IconButton(onClick = onFast, modifier = Modifier.semantics { stateDescription = if (on) "On" else "Off" }) {
                    ZIcon(if (on) ZIcons.BoltFilled else ZIcons.Bolt, "Fast", Modifier.size(22.dp), tint = if (on) scheme.primary else scheme.onSurfaceVariant)
                }
            }
        }
        if (state.efforts.size > 1) EffortSlider(state.efforts, state.effort, onEffort)
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Access", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
            var open by remember { mutableStateOf(false) }
            val info = uniffi.zeron_core.accessModes(state.offered, state.access).firstOrNull { it.mode == state.access }
            val full = state.access == AccessMode.FULL_ACCESS
            ContextChip(
                listOfNotNull(info?.label, if (state.plan == true) "Plan" else null).joinToString(" · "),
                leading = { ZIcon(accessIcon(state.access), null, Modifier.size(16.dp)) },
                onClick = { open = true },
                tint = if (full) warningTint() else scheme.onSurfaceVariant,
            ) { AccessMenu(open, { open = false }, state.access, state.offered, state.plan, onPlan, onAccess) }
        }
    }
}

@Composable
private fun EffortSlider(efforts: List<String>, effort: String?, onEffort: (String) -> Unit) {
    val index = efforts.indexOf(effort).coerceAtLeast(0)
    var pos by remember(effort, efforts) { mutableFloatStateOf(index.toFloat()) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 10.dp)) {
        Slider(
            value = pos,
            onValueChange = { pos = it },
            onValueChangeFinished = {
                val at = pos.roundToInt().coerceIn(0, efforts.lastIndex)
                if (at != index) onEffort(efforts[at])
            },
            valueRange = 0f..efforts.lastIndex.toFloat(),
            steps = (efforts.size - 2).coerceAtLeast(0),
            modifier = Modifier.semantics {
                contentDescription = "Effort"
                stateDescription = reasoningLabel(efforts[pos.roundToInt().coerceIn(0, efforts.lastIndex)])
            },
        )
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            efforts.forEachIndexed { i, e ->
                Text(
                    reasoningLabel(e),
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = if (i == pos.roundToInt()) FontWeight.SemiBold else FontWeight.Normal),
                    color = if (i == pos.roundToInt()) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun ModelsPage(
    groups: List<ModelPickerTab>,
    current: Pair<String, String?>,
    note: String?,
    profiles: (@Composable () -> Unit)?,
    onBack: () -> Unit,
    onPick: (String, ModelPickerRow) -> Unit,
) {
    val context = LocalContext.current
    val stars = remember { ModelStars(context) }
    var query by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onBack) { ZIcon(ZIcons.Back, "Back", Modifier.size(22.dp)) }
            Text("Models", style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold))
        }
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 4.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Pill("Starred", filter == STARRED, onClick = { filter = if (filter == STARRED) null else STARRED }, icon = ZIcons.Star)
            if (groups.size > 1) for (tab in groups) Pill(tab.label, filter == tab.harness, onClick = { filter = if (filter == tab.harness) null else tab.harness })
        }
        OutlinedTextField(
            query,
            { query = it },
            placeholder = { Text("Search models") },
            leadingIcon = { ZIcon(ZIcons.Search, null, Modifier.size(20.dp)) },
            singleLine = true,
            shape = CircleShape,
            colors = OutlinedTextFieldDefaults.colors(
                unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                unfocusedBorderColor = Color.Transparent,
            ),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 4.dp),
        )
        val q = query.trim().lowercase()
        val listed = groups.filter { filter == null || filter == STARRED || filter == it.harness }.map { tab ->
            tab to tab.rows
                .filter { q.isEmpty() || it.label.lowercase().contains(q) || it.id.lowercase().contains(q) || it.detail.orEmpty().lowercase().contains(q) }
                .filter { filter != STARRED || "${tab.harness}|${it.id}" in stars.keys }
                .sortedByDescending { "${tab.harness}|${it.id}" in stars.keys }
        }.filter { (tab, visible) -> tab.loading || tab.error != null && filter != STARRED && q.isEmpty() || visible.isNotEmpty() }
        // Keyed rows: a list that arrives above the one being read doesn't move it.
        LazyColumn(Modifier.fillMaxWidth().heightIn(max = 360.dp)) {
            note?.let { item("note") { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) } }
            if (filter == null && query.isBlank() && profiles != null) item("profiles") { profiles() }
            for ((tab, visible) in listed) {
                item(tab.harness) {
                    Column {
                        Row(Modifier.padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            HarnessMark(tab.harness.substringAfter(INSTANCE), 14.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                            Spacer(Modifier.width(6.dp))
                            Text(tab.label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        if (tab.loading) Text("Loading models\u2026", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.outline, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
                        else tab.footer?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 12.dp)) }
                        tab.error?.let { ModelLine(ModelPickerRow("", profileMenuLabels().retry, it), current = false, starred = false, onStar = null, onClick = tab.retry) }
                    }
                }
                items(visible, { "${tab.harness}|${it.id}" }) { row ->
                    val key = "${tab.harness}|${row.id}"
                    ModelLine(row, tab.harness == current.first && row.id == current.second, key in stars.keys, onStar = { stars.toggle(key) }) { onPick(tab.harness, row) }
                }
            }
            if (listed.isEmpty()) item("none") {
                Text(
                    if (filter == STARRED) "No starred models" else "No models found",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.outline,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 16.dp),
                )
            }
        }
    }
}

@Composable
private fun ModelLine(row: ModelPickerRow, current: Boolean, starred: Boolean, onStar: (() -> Unit)?, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(if (current) scheme.primary.copy(alpha = 0.12f) else Color.Transparent)
            .clickable(onClick = onClick)
            .padding(start = 12.dp, end = 2.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(row.label, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            row.detail?.takeIf { it.isNotEmpty() }?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        }
        if (current) ZIcon(ZIcons.Check, "Current", Modifier.size(18.dp), tint = scheme.primary)
        if (onStar != null) IconButton(onClick = onStar) {
            ZIcon(if (starred) ZIcons.StarFilled else ZIcons.Star, if (starred) "Unstar ${row.label}" else "Star ${row.label}", Modifier.size(18.dp), tint = if (starred) warningColor() else scheme.onSurfaceVariant)
        }
    }
}

class CompactAction(val blocked: String?, val running: Boolean, val run: () -> Unit)

@Composable
fun ContextCardPopup(
    usage: String?,
    fraction: Float?,
    card: ContextCard?,
    compact: CompactAction?,
    onToggleLong: () -> Unit,
    onPick: (UInt) -> Unit,
    onLimit: (UInt) -> Unit,
    onStats: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val tone = contextTone(fraction)
    ComposerCard(onDismiss) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("Context", style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold))
                    usage?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = if (fraction != null && fraction >= 0.75f) tone else scheme.onSurfaceVariant) }
                }
                if (card != null) {
                    Text("Long context", style = MaterialTheme.typography.labelLarge, color = scheme.onSurfaceVariant)
                    Spacer(Modifier.width(8.dp))
                    Switch(card.longContext, { onToggleLong() })
                }
            }
            fraction?.let { f ->
                Box(Modifier.fillMaxWidth().height(6.dp).clip(CircleShape).background(chipContainer())) {
                    Box(Modifier.fillMaxWidth(f.coerceIn(0f, 1f)).fillMaxHeight().clip(CircleShape).background(if (f >= 0.75f) tone else scheme.primary))
                }
            }
            card?.let { c ->
                val stops = listOf(c.shortLabel) + c.stops
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    stops.forEachIndexed { i, label ->
                        SegmentedButton(
                            selected = i == c.position.toInt(),
                            onClick = { onPick(i.toUInt()) },
                            shape = SegmentedButtonDefaults.itemShape(i, stops.size),
                            icon = {},
                        ) { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                    }
                }
                Text("${c.windowLabel} \u00B7 ${c.thresholdLabel}", style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant)
                if (c.limits.isNotEmpty()) {
                    Text("Agent may extend to", style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant)
                    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        (listOf("Off") + c.limits).forEachIndexed { i, label ->
                            FilterChip(selected = i == c.limit.toInt(), onClick = { onLimit(i.toUInt()) }, label = { Text(label) })
                        }
                    }
                }
                c.warning?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = warningTint()) }
            }
            compact?.let { a ->
                FilledTonalButton(onClick = a.run, enabled = a.blocked == null && !a.running, modifier = Modifier.fillMaxWidth()) {
                    if (a.running) {
                        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(if (a.running) "Compacting\u2026" else "Compact now")
                }
                a.blocked?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = scheme.onSurfaceVariant) }
            }
            onStats?.let { stats ->
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = stats).padding(vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Stats", style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    ZIcon(ZIcons.ChevronRight, null, Modifier.size(18.dp), tint = scheme.outline)
                }
            }
        }
    }
}
