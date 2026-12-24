package sh.zeron.android.ui

import android.view.HapticFeedbackConstants
import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.key
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import sh.zeron.android.core.AppModel
import sh.zeron.android.core.TerminalTab
import sh.zeron.android.design.GeistMono
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.session.ShellOutputSheet
import sh.zeron.android.ui.session.StopButton
import sh.zeron.android.ui.session.rememberRoster
import sh.zeron.android.ui.session.sessionHandle
import sh.zeron.android.ui.session.stopRun
import uniffi.zeron_core.AgentRunRow
import uniffi.zeron_core.AgentRunState
import uniffi.zeron_core.CoreException
import uniffi.zeron_core.InputRequest
import uniffi.zeron_core.SessionHandle
import uniffi.zeron_core.ShellRow
import uniffi.zeron_core.SubagentRow
import uniffi.zeron_core.SubagentState
import uniffi.zeron_core.ThreadChange
import uniffi.zeron_core.ThreadGroup
import uniffi.zeron_core.ThreadLine
import uniffi.zeron_core.ThreadList
import uniffi.zeron_core.ThreadMark
import uniffi.zeron_core.TerminalPhase
import uniffi.zeron_core.UserInputAnswer
import uniffi.zeron_core.threadChangeWords

enum class CompanionSection(val title: String) { Agents("Agents"), Threads("Your threads"), Terminals("Terminals") }

/** A chat's threads come sorted and worded from the core, the same list on every device. */
@Stable
data class Companions(val agents: List<SubagentRow>, val threads: ThreadList, val terminals: List<TerminalTab>) {
    private val lines get() = threads.groups.flatMap { it.lines }.flatMap { it.batch.ifEmpty { listOf(it) } }
    val workingThreads: Int get() = lines.count { !it.yours && it.mark == ThreadMark.WORKING }
    val runningAgents: Int get() = agents.count { it.chatId == null && it.state == SubagentState.RUNNING } + workingThreads
    val asking: Int get() = lines.count { it.mark == ThreadMark.ASKS }
    val yours: Int get() = lines.count { it.yours }
    val liveTerminals: Int get() = terminals.count { it.isLive }
    val isEmpty: Boolean get() = asking == 0 && yours == 0 && terminals.isEmpty()
}

internal fun askCommand(question: String): String? {
    Regex("```[^\\n]*\\n([\\s\\S]*?)```").find(question)?.let { return it.groupValues[1].trim().ifEmpty { null } }
    return Regex("`([^`]+)`").find(question)?.groupValues?.get(1)?.trim()?.ifEmpty { null }
}

internal fun answersInPlace(input: InputRequest): Boolean =
    !input.isApproval && input.questions.size == 1 && input.questions[0].let { !it.multiSelect && it.options.size in 1..5 }

/** A state, so a screen that shows only its counts isn't composed again for each time or word that changes in the lists. */
@Composable
fun rememberCompanions(model: AppModel, chatId: String): State<Companions> {
    fun load() = Companions(
        model.sessionSubagents(chatId),
        model.threads(chatId),
        model.terminals.tabs(chatId),
    )
    val state = remember(chatId) { mutableStateOf(load()) }
    LaunchedEffect(chatId) {
        val dirty = Channel<Unit>(Channel.CONFLATED)
        launch { model.sessionEvents.collect { if (it == chatId) dirty.trySend(Unit) } }
        launch { model.workspace.collect { dirty.trySend(Unit) } }
        launch { model.terminals.changes.collect { if (it == chatId) dirty.trySend(Unit) } }
        for (unit in dirty) {
            state.value = load()
            delay(250)
        }
    }
    return state
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun CompanionsSheet(
    model: AppModel,
    chatId: String,
    title: String,
    initialSection: CompanionSection?,
    onDismiss: () -> Unit,
    onOpenSubagent: (SubagentRow) -> Unit,
    onOpenSideChat: (String) -> Unit,
    onOpenTerminal: (TerminalTab?) -> Unit,
    review: uniffi.zeron_core.ReviewChipView? = null,
    onReview: () -> Unit = {},
    onStopReview: () -> Unit = {},
) {
    val sheet = rememberModalBottomSheetState()
    val scope = rememberCoroutineScope()
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
        CompanionsContent(
            model, chatId, title, initialSection,
            dismissThen = { run ->
                scope.launch { sheet.hide() }.invokeOnCompletion {
                    onDismiss()
                    run()
                }
            },
            onOpenSubagent = onOpenSubagent,
            onOpenSideChat = onOpenSideChat,
            onOpenTerminal = onOpenTerminal,
            review = review,
            onReview = { scope.launch { sheet.hide() }.invokeOnCompletion { onReview() } },
            onStopReview = onStopReview,
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun CompanionsContent(
    model: AppModel,
    chatId: String,
    title: String,
    initialSection: CompanionSection?,
    dismissThen: (() -> Unit) -> Unit,
    onOpenSubagent: (SubagentRow) -> Unit,
    onOpenSideChat: (String) -> Unit,
    onOpenTerminal: (TerminalTab?) -> Unit,
    modifier: Modifier = Modifier,
    showTitle: Boolean = true,
    review: uniffi.zeron_core.ReviewChipView? = null,
    onReview: () -> Unit = {},
    onStopReview: () -> Unit = {},
) {
    val c by rememberCompanions(model, chatId)
    val scope = rememberCoroutineScope()
    val view = LocalView.current
    var forking by remember { mutableStateOf(false) }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1000)
            now = System.currentTimeMillis()
        }
    }
    val handle = remember(chatId) { sessionHandle(model, chatId) }
    val roster = rememberRoster(model, chatId, handle, ticking = true)
    val runs = roster.value?.agents.orEmpty()
    val shells = roster.value?.shells.orEmpty()
    var shell by remember { mutableStateOf<ShellRow?>(null) }
    fun openRun(run: AgentRunRow) {
        if (run.delegated) return dismissThen { onOpenSideChat(run.taskId) }
        val sub = model.sessionSubagents(chatId).firstOrNull { it.id == run.taskId && it.docId != null } ?: return
        dismissThen { onOpenSubagent(sub) }
    }
    fun newSideChat() {
        val id = model.newThread(chatId) ?: return model.toast("Couldn't start a thread")
        dismissThen { onOpenSideChat(id) }
    }
    fun fork() {
        if (forking) return
        forking = true
        scope.launch {
            try {
                val id = model.forkSideChat(chatId)
                view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                dismissThen { onOpenSideChat(id) }
            } catch (e: Exception) {
                model.toast(forkError(e))
            } finally {
                forking = false
            }
        }
    }

    val groups = c.threads.groups
    val asks = rememberChildAsks(model, remember(groups) { groups.flatMap { it.lines }.filter { it.mark == ThreadMark.ASKS }.mapNotNull { it.chatId } })
    val listed = groups.flatMap { it.lines }.flatMap { listOf(it) + it.batch }.mapNotNull { it.chatId }.toSet()
    val turn = runs.filter { !it.delegated || (it.review != null && it.taskId !in listed) }
    var unfolded by remember { mutableStateOf(emptySet<String>()) }
    fun rowsOf(group: ThreadGroup): List<Any> = group.lines.flatMap { line ->
        listOf(line) + when {
            line.batch.isNotEmpty() -> if (line.key in unfolded) line.batch else emptyList()
            line.mark == ThreadMark.ASKS -> listOfNotNull(line.chatId?.let { asks[it] })
            else -> emptyList()
        }
    }
    val list = rememberLazyListState()
    LaunchedEffect(initialSection) {
        val section = initialSection ?: return@LaunchedEffect
        val first = if (showTitle) 1 else 0
        val threads = groups.filter { !it.yours }.sumOf { 1 + rowsOf(it).size }
        val yours = 1 + (groups.firstOrNull { it.yours }?.lines?.size ?: 3)
        val running = if (turn.isEmpty() && shells.isEmpty()) 0 else 1 + turn.size + shells.size
        val index = when (section) {
            CompanionSection.Agents -> first
            CompanionSection.Threads -> first + threads + running
            CompanionSection.Terminals -> first + threads + yours + running
        }
        delay(150)
        list.animateScrollToItem(index.coerceAtLeast(0))
    }

    fun LazyListScope.threadRows(rows: List<Any>) {
        itemsIndexed(rows, key = { _, r -> if (r is ThreadLine) "thread/${r.key}" else "ask/${(r as ChildAsk).chatId}" }) { i, r ->
            when (r) {
                is ChildAsk -> AskCard(r, i, rows.size, Modifier.animateItem()) { dismissThen { onOpenSideChat(r.chatId) } }
                is ThreadLine -> {
                    val row = @Composable { modifier: Modifier ->
                        ThreadRow(r, i, rows.size, now, modifier, menu = threadMenu(model, r), onStop = { r.chatId?.let(model::interruptChat) }) {
                            val chat = r.chatId
                            if (r.batch.isNotEmpty()) unfolded = if (r.key in unfolded) unfolded - r.key else unfolded + r.key
                            else if (chat != null) dismissThen { onOpenSideChat(chat) }
                        }
                    }
                    if (r.canArchive) {
                        Swipeable(ZIcons.Archive, "Archive", Modifier.animateItem(), onSwipe = { model.archive((listOf(r) + r.batch).mapNotNull { it.chatId }) }, index = i, count = rows.size) { row(Modifier) }
                    } else {
                        row(Modifier.animateItem().padding(bottom = ListItemDefaults.SegmentedGap))
                    }
                }
            }
        }
    }

    run {
        LazyColumn(state = list, contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 32.dp), modifier = modifier.fillMaxWidth()) {
            if (showTitle) item("title") {
                Column(Modifier.padding(start = 8.dp, bottom = 4.dp)) {
                    Text(title, style = MaterialTheme.typography.headlineSmallEmphasized, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    CompanionsSubtitle(c)
                }
            }
            for (group in groups.filter { !it.yours }) {
                header("h-${group.title}", group.title)
                threadRows(rowsOf(group))
            }
            if (turn.isNotEmpty() || shells.isNotEmpty()) {
                header("h-turn", "Agents in this turn")
                val count = turn.size + shells.size
                itemsIndexed(turn, key = { _, r -> "agent/${r.taskId}" }) { i, r ->
                    RunRow(
                        r.state,
                        r.title,
                        listOfNotNull(r.line, r.review).joinToString(" · "),
                        i,
                        count,
                        Modifier.animateItem(),
                        depth = r.depth.toInt(),
                        stop = if (r.canStop) ({ handle?.let { stopRun(model, it, scope, r.taskId, r.delegated, roster::reload) } }) else null,
                    ) { openRun(r) }
                }
                itemsIndexed(shells, key = { _, s -> "shell/${s.taskId}" }) { i, s ->
                    RunRow(
                        AgentRunState.WORKING,
                        s.label,
                        s.line,
                        turn.size + i,
                        count,
                        Modifier.animateItem(),
                        mono = true,
                        stop = if (s.canStop) ({ handle?.let { stopRun(model, it, scope, s.taskId, false, roster::reload) } }) else null,
                    ) { shell = s }
                }
            }
            header(CompanionSection.Threads) {
                var menu by remember { mutableStateOf(false) }
                Box {
                    TonalCircleButton(ZIcons.Plus, "New thread from this chat", onClick = { menu = true }, size = 36.dp)
                    ActionMenu(
                        menu,
                        { menu = false },
                        listOf(
                            MenuAction("New thread from this chat", ZIcons.SideChats) { newSideChat() },
                            MenuAction("Fork this chat", ZIcons.Fork) { fork() },
                        ),
                    )
                }
            }
            val yours = groups.firstOrNull { it.yours }
            if (yours == null) {
                empty("yours-empty", "Ask something on the side without derailing this chat.")
                item("yours-new") { ActionRow(ZIcons.SideChats, "New thread from this chat", 0, 2, Modifier.animateItem()) { newSideChat() } }
                item("yours-fork") { ActionRow(ZIcons.Fork, if (forking) "Forking…" else "Fork this chat", 1, 2, Modifier.animateItem(), busy = forking) { fork() } }
            } else {
                threadRows(rowsOf(yours))
            }
            header(CompanionSection.Terminals) {
                TonalCircleButton(ZIcons.Plus, "New terminal", onClick = { dismissThen { onOpenTerminal(null) } }, size = 36.dp)
            }
            if (c.terminals.isEmpty()) {
                empty("term-empty", "A shell on this session's computer, in its folder.")
                item("term-new") { ActionRow(ZIcons.Terminal, "New terminal", 0, 1, Modifier.animateItem()) { dismissThen { onOpenTerminal(null) } } }
            } else {
                itemsIndexed(c.terminals, key = { _, t -> "term/${t.ref.id}" }) { i, tab ->
                    Swipeable(ZIcons.Close, "Close", Modifier.animateItem(), onSwipe = { model.terminals.close(tab) }, index = i, count = c.terminals.size, destructive = true) {
                        TerminalRow(tab, model.deviceName(tab.ref.deviceId), i, c.terminals.size) { dismissThen { onOpenTerminal(tab) } }
                    }
                }
            }
            if (review != null) {
                header("h-review", "Review")
                item("review") { ReviewRow(review, Modifier.animateItem(), onStop = onStopReview, onClick = onReview) }
            }
        }
    }
    val h = handle
    shell?.let { s ->
        if (h != null) ShellOutputSheet(h, s, onStop = { stopRun(model, h, scope, s.taskId, false, roster::reload) }) { shell = null }
    }
}

fun forkError(e: Exception): String = when (e) {
    is CoreException.HostUnavailable -> "Its computer isn't reachable right now"
    is CoreException.Unsupported -> "Its computer needs a newer Zeron to fork"
    else -> "Couldn't fork this chat"
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private fun LazyListScope.header(section: CompanionSection, action: (@Composable () -> Unit)? = null) = header("h-${section.name}", section.title, action)

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
private fun LazyListScope.header(key: String, title: String, action: (@Composable () -> Unit)? = null) {
    item(key) {
        Row(
            Modifier.fillMaxWidth().animateItem().padding(start = 12.dp, top = 20.dp, bottom = 8.dp).heightIn(min = 36.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = MaterialTheme.typography.titleSmallEmphasized, color = MaterialTheme.colorScheme.primary, modifier = Modifier.weight(1f))
            action?.invoke()
        }
    }
}

private fun LazyListScope.empty(key: String, text: String) {
    item(key) {
        Text(
            text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.animateItem().padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
        )
    }
}

@Composable
private fun Tile(container: Color, content: @Composable () -> Unit) {
    Box(Modifier.size(44.dp).clip(RoundedCornerShape(14.dp)).background(container), contentAlignment = Alignment.Center) { content() }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RunRow(
    state: AgentRunState,
    title: String,
    line: String,
    index: Int,
    count: Int,
    modifier: Modifier,
    depth: Int = 0,
    mono: Boolean = false,
    stop: (() -> Unit)?,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    SegmentedListItem(
        onClick = onClick,
        shapes = segmentedShapes(index, count),
        colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
        modifier = modifier.padding(start = 16.dp * depth, bottom = ListItemDefaults.SegmentedGap),
        leadingContent = {
            when (state) {
                AgentRunState.WORKING -> Tile(scheme.primaryContainer) { LoadingIndicator(Modifier.size(30.dp)) }
                AgentRunState.COMPLETED -> Tile(successColor().copy(alpha = 0.14f)) { ZIcon(ZIcons.Check, null, Modifier.size(20.dp), tint = successColor()) }
                AgentRunState.FAILED -> Tile(scheme.errorContainer) { ZIcon(ZIcons.Close, null, Modifier.size(20.dp), tint = scheme.onErrorContainer) }
                AgentRunState.STOPPED -> Tile(chipContainer()) { ZIcon(ZIcons.Stop, null, Modifier.size(18.dp), tint = scheme.onSurfaceVariant) }
            }
        },
        supportingContent = { Text(line, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        trailingContent = stop?.let { { StopButton("Stop $title", it) } },
    ) {
        Text(
            title,
            style = if (mono) MaterialTheme.typography.titleMedium.copy(fontFamily = GeistMono) else MaterialTheme.typography.titleMedium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ReviewRow(review: uniffi.zeron_core.ReviewChipView, modifier: Modifier, onStop: () -> Unit, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val line = listOfNotNull(
        review.nextReviewer,
        if (review.additions != null && review.deletions != null) "+${review.additions} \u2212${review.deletions}" else null,
        review.note,
    ).joinToString(" · ")
    SegmentedListItem(
        onClick = onClick,
        shapes = segmentedShapes(0, 1),
        colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
        modifier = modifier.padding(bottom = ListItemDefaults.SegmentedGap),
        leadingContent = {
            Tile(chipContainer()) {
                if (review.busy) LoadingIndicator(Modifier.size(28.dp))
                else ZIcon(if (review.clean) ZIcons.Check else ZIcons.TabTasks, null, Modifier.size(20.dp), tint = scheme.onSurfaceVariant)
            }
        },
        supportingContent = if (line.isEmpty()) null else ({ Text(line, maxLines = 1, overflow = TextOverflow.Ellipsis) }),
        trailingContent = if (review.busy && review.stoppable) ({ StopButton(review.stopLabel, onStop) }) else ({ ZIcon(ZIcons.ChevronRight, null, Modifier.size(18.dp), tint = scheme.outline) }),
    ) { Text(review.label, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

@Composable
fun CompanionsSubtitle(c: Companions) {
    val running = c.runningAgents
    val asking = c.asking
    val scheme = MaterialTheme.colorScheme
    Text(
        when {
            asking > 0 -> if (asking == 1) "A thread needs you" else "$asking threads need you"
            running > 0 -> "$running agent${if (running == 1) "" else "s"} working"
            else -> "Threads & terminals"
        },
        style = MaterialTheme.typography.bodyMedium,
        color = when {
            asking > 0 -> warningColor()
            running > 0 -> scheme.primary
            else -> scheme.onSurfaceVariant
        },
    )
}

@Composable
fun attentionContainer(): Color = warningColor().copy(alpha = if (sh.zeron.android.design.LocalDarkTheme.current) 0.18f else 0.13f)

@Stable
class ChildAsk(val chatId: String, private val handle: SessionHandle) {
    var input by mutableStateOf(runCatching { handle.composer().openInput }.getOrNull())
        private set

    fun refresh() {
        input = runCatching { handle.composer().openInput }.getOrNull()
    }

    fun answer(questionId: String, label: String): Boolean =
        input?.let { i -> runCatching { handle.respondInput(i.requestId, listOf(UserInputAnswer(questionId, listOf(label)))) }.isSuccess } ?: false
}

@Composable
fun rememberChildAsks(model: AppModel, chatIds: List<String>): Map<String, ChildAsk> {
    val client by model.client.collectAsState()
    val core = client ?: return emptyMap()
    val out = LinkedHashMap<String, ChildAsk>()
    for (id in chatIds) key(id) {
        val handle = remember(core) { runCatching { core.session(id) ?: core.openSession(id) }.getOrNull() }
        if (handle != null) {
            val ask = remember(handle) { ChildAsk(id, handle) }
            DisposableEffect(handle) {
                onDispose {
                    handle.close()
                    if (id !in model.openChats) runCatching { core.closeSession(id) }
                }
            }
            LaunchedEffect(handle) {
                ask.refresh()
                val dirty = Channel<Unit>(Channel.CONFLATED)
                launch { model.sessionEvents.collect { if (it == id) dirty.trySend(Unit) } }
                launch { model.workspace.collect { dirty.trySend(Unit) } }
                for (unit in dirty) ask.refresh()
            }
            out[id] = ask
        }
    }
    return out
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ThreadRow(t: ThreadLine, index: Int, count: Int, now: Long, modifier: Modifier, menu: List<MenuAction>, onStop: () -> Unit, onOpen: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val view = LocalView.current
    val said = when (t.mark) {
        ThreadMark.ASKS -> "needs you"
        ThreadMark.WORKING -> "working"
        ThreadMark.FAILED -> "stopped"
        ThreadMark.PLANNED -> "planned"
        ThreadMark.UNSEEN -> "new"
        ThreadMark.DONE -> "done"
        ThreadMark.QUIET -> null
    }
    SegmentedListItem(
        onClick = onOpen,
        shapes = segmentedShapes(index, count),
        colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
        modifier = modifier.semantics { contentDescription = listOfNotNull(t.title, said, t.line.ifEmpty { null }).joinToString(", ") },
        leadingContent = {
            when (t.mark) {
                ThreadMark.ASKS -> Tile(attentionContainer()) { ZIcon(ZIcons.StatusInput, null, Modifier.size(22.dp), tint = warningColor()) }
                ThreadMark.WORKING -> Tile(scheme.primaryContainer) { LoadingIndicator(Modifier.size(30.dp)) }
                ThreadMark.DONE -> Tile(successColor().copy(alpha = 0.14f)) { ZIcon(ZIcons.Check, null, Modifier.size(20.dp), tint = successColor()) }
                ThreadMark.FAILED -> Tile(scheme.errorContainer) { ZIcon(ZIcons.Close, null, Modifier.size(20.dp), tint = scheme.onErrorContainer) }
                ThreadMark.PLANNED -> Tile(chipContainer()) { ZIcon(ZIcons.TabTasks, null, Modifier.size(20.dp), tint = scheme.onSurfaceVariant) }
                ThreadMark.UNSEEN -> Tile(chipContainer()) { Box(Modifier.size(9.dp).clip(CircleShape).background(successColor())) }
                ThreadMark.QUIET -> Tile(chipContainer()) { ZIcon(ZIcons.SideChats, null, Modifier.size(20.dp), tint = scheme.onSurfaceVariant) }
            }
        },
        supportingContent = if (t.line.isEmpty()) null else ({ Text(t.line, maxLines = 1, overflow = TextOverflow.Ellipsis) }),
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                t.atMs?.let {
                    Text(uniffi.zeron_core.relativeTimeLabel(it, now), style = MaterialTheme.typography.labelLarge, color = scheme.onSurfaceVariant)
                }
                if (t.canStop) {
                    IconButton(onClick = {
                        view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
                        onStop()
                    }, modifier = Modifier.size(40.dp)) {
                        ZIcon(ZIcons.Stop, "Stop ${t.title}", Modifier.size(18.dp), tint = scheme.onSurfaceVariant)
                    }
                }
                if (menu.isNotEmpty()) {
                    var open by remember { mutableStateOf(false) }
                    Box {
                        IconButton(onClick = { open = true }, modifier = Modifier.size(40.dp)) {
                            ZIcon(ZIcons.More, "More for ${t.title}", Modifier.size(18.dp), tint = scheme.onSurfaceVariant)
                        }
                        ActionMenu(open, { open = false }, menu)
                    }
                }
            }
        },
    ) { Text(t.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

/** What a thread's "..." changes about it; the core says which apply. */
private fun threadMenu(model: AppModel, t: ThreadLine): List<MenuAction> {
    val id = t.chatId ?: return emptyList()
    if (t.batch.isNotEmpty()) return emptyList()
    val changes = t.changes.map { change ->
        val icon = when (change) {
            ThreadChange.TAKE_OVER -> ZIcons.Chat
            ThreadChange.HAND_OVER -> ZIcons.FolderTree
            ThreadChange.KEEP, ThreadChange.PUT_BACK -> ZIcons.Menu
        }
        MenuAction(threadChangeWords(change), icon) { model.changeThread(id, change) }
    }
    return changes + listOfNotNull(if (t.canArchive) MenuAction("Archive", ZIcons.Archive) { model.archive(listOf(id)) } else null)
}

private const val ASK_HOLD_MS = 4_000L

@OptIn(ExperimentalMaterial3ExpressiveApi::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun AskCard(ask: ChildAsk, index: Int, count: Int, modifier: Modifier, onOpen: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val view = LocalView.current
    val input = ask.input
    var held by remember(input?.requestId) { mutableStateOf<String?>(null) }
    LaunchedEffect(held) {
        if (held == null) return@LaunchedEffect
        delay(ASK_HOLD_MS)
        held = null
    }
    fun answer(questionId: String, label: String) {
        if (held != null) return
        held = label
        view.performHapticFeedback(HapticFeedbackConstants.CONFIRM)
        if (!ask.answer(questionId, label)) {
            held = null
            view.performHapticFeedback(HapticFeedbackConstants.REJECT)
        }
    }
    Surface(
        shape = segmentedShapes(index, count).shape,
        color = cardColor(),
        modifier = modifier.fillMaxWidth().padding(bottom = ListItemDefaults.SegmentedGap),
    ) {
        Column(
            Modifier.padding(start = ASK_INSET, end = 16.dp, top = 12.dp, bottom = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val q = input?.questions?.firstOrNull()
            if (input == null || q == null) {
                Text("Needs you", style = MaterialTheme.typography.bodyMedium, color = scheme.onSurfaceVariant)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    androidx.compose.material3.TextButton(onClick = onOpen) { Text("Answer in its chat") }
                }
            } else if (input.isApproval) {
                val command = askCommand(q.question)
                if (command != null) {
                    Surface(shape = RoundedCornerShape(12.dp), color = chipContainer(), modifier = Modifier.fillMaxWidth()) {
                        androidx.compose.foundation.text.selection.SelectionContainer {
                            Text(
                                command,
                                fontFamily = sh.zeron.android.design.GeistMono,
                                style = MaterialTheme.typography.bodyMedium,
                                color = scheme.onSurface,
                                maxLines = 8,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            )
                        }
                    }
                } else {
                    Text(q.question, style = MaterialTheme.typography.bodyMedium, maxLines = 6, overflow = TextOverflow.Ellipsis)
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End), verticalAlignment = Alignment.CenterVertically) {
                    if (input.destructive) {
                        androidx.compose.material3.TextButton(onClick = onOpen) { Text("Answer in its chat") }
                    } else {
                        androidx.compose.material3.TextButton(onClick = { answer(q.id, "No") }, enabled = held == null || held == "No") { Busy(held == "No", "Deny") }
                        androidx.compose.material3.Button(onClick = { answer(q.id, "Yes") }, enabled = held == null || held == "Yes") { Busy(held == "Yes", "Allow once") }
                    }
                }
            } else {
                Text(q.question, style = MaterialTheme.typography.bodyMedium, maxLines = 6, overflow = TextOverflow.Ellipsis)
                androidx.compose.foundation.layout.FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                    itemVerticalAlignment = Alignment.CenterVertically,
                ) {
                    if (answersInPlace(input)) {
                        for (option in q.options) {
                            androidx.compose.material3.FilledTonalButton(onClick = { answer(q.id, option) }, enabled = held == null || held == option) {
                                Busy(held == option, option)
                            }
                        }
                    }
                    androidx.compose.material3.TextButton(onClick = onOpen, enabled = held == null) { Text("Answer in its chat") }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun Busy(busy: Boolean, label: String) {
    if (busy) {
        LoadingIndicator(Modifier.size(20.dp), color = androidx.compose.material3.LocalContentColor.current)
        Spacer(Modifier.width(6.dp))
    }
    Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

private val ASK_INSET = 76.dp

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun TerminalRow(tab: TerminalTab, host: String, index: Int, count: Int, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val (status, tone) = when (tab.phase) {
        is TerminalPhase.Live, is TerminalPhase.Connecting -> "Live" to successColor()
        is TerminalPhase.Reconnecting -> "Reconnecting" to scheme.onSurfaceVariant
        is TerminalPhase.Exited, is TerminalPhase.Gone -> "Ended" to scheme.outline
    }
    SegmentedListItem(
        onClick = onClick,
        shapes = segmentedShapes(index, count),
        colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
        leadingContent = { Tile(chipContainer()) { ZIcon(ZIcons.Terminal, null, Modifier.size(22.dp), tint = scheme.onSurfaceVariant) } },
        supportingContent = { Text("${tab.folder} · $host", maxLines = 1, overflow = TextOverflow.Ellipsis) },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (tab.isLive) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(tone))
                    Spacer(Modifier.width(5.dp))
                }
                Text(status, style = MaterialTheme.typography.labelLarge, color = tone)
            }
        },
        modifier = Modifier.semantics { contentDescription = "${tab.name}, $status" },
    ) { Text(tab.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ActionRow(@DrawableRes icon: Int, text: String, index: Int, count: Int, modifier: Modifier, busy: Boolean = false, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    SegmentedListItem(
        onClick = onClick,
        shapes = segmentedShapes(index, count),
        colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
        leadingContent = {
            Tile(scheme.primaryContainer) {
                if (busy) LoadingIndicator(Modifier.size(28.dp)) else ZIcon(icon, null, Modifier.size(22.dp), tint = scheme.onPrimaryContainer)
            }
        },
        modifier = modifier.padding(bottom = ListItemDefaults.SegmentedGap),
    ) { Text(text, style = MaterialTheme.typography.titleMediumEmphasized, color = scheme.primary) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Swipeable(
    @DrawableRes icon: Int,
    label: String,
    modifier: Modifier,
    onSwipe: () -> Unit,
    index: Int,
    count: Int,
    destructive: Boolean = false,
    content: @Composable () -> Unit,
) {
    val state = rememberSwipeToDismissBoxState()
    Box(modifier.padding(bottom = ListItemDefaults.SegmentedGap)) {
        SwipeToDismissBox(
            state = state,
            enableDismissFromStartToEnd = false,
            onDismiss = { if (it == SwipeToDismissBoxValue.EndToStart) onSwipe() },
            backgroundContent = {
                val scheme = MaterialTheme.colorScheme
                Surface(
                    Modifier.fillMaxSize(),
                    shape = segmentedShapes(index, count).shape,
                    color = if (destructive) scheme.errorContainer else scheme.tertiaryContainer,
                    contentColor = if (destructive) scheme.onErrorContainer else scheme.onTertiaryContainer,
                ) {
                    Box(Modifier.padding(horizontal = 28.dp), contentAlignment = Alignment.CenterEnd) { ZIcon(icon, label) }
                }
            },
        ) { content() }
    }
}
