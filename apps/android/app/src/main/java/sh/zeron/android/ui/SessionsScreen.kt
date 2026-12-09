package sh.zeron.android.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuGroup
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.DropdownMenuPopup
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuDefaults
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import sh.zeron.android.core.AppModel
import sh.zeron.android.core.HomeModel
import sh.zeron.android.design.HarnessMarks
import sh.zeron.android.design.LocalDarkTheme
import sh.zeron.android.design.ProjectColors
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.ui.composer.NeedsYou
import uniffi.zeron_core.ChatIndicator
import uniffi.zeron_core.ConnectivityState
import uniffi.zeron_core.PullRequestState
import uniffi.zeron_core.SessionRow
import uniffi.zeron_core.SidebarOrganization
import uniffi.zeron_core.SidebarSort
import uniffi.zeron_core.TodayPullRequests
import uniffi.zeron_core.WhatsNewCard
import uniffi.zeron_core.WorkspaceSnapshot
import uniffi.zeron_core.shelfNext
import uniffi.zeron_core.shelfVisible

private val SEARCH_BAR_HEIGHT = 56.dp

/**
 * The Material 3 search bar on top of the list, as Gmail has it: the list's
 * options behind the leading menu, "Search sessions" opening search, pull
 * requests and voice, and the account's avatar opening Settings.
 */
@Composable
private fun SessionsSearchBar(
    onSearch: () -> Unit,
    onSettings: () -> Unit,
    onPullRequests: () -> Unit,
    account: String,
    actions: @Composable RowScope.() -> Unit,
    menu: @Composable (open: Boolean, dismiss: () -> Unit) -> Unit,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    Surface(
        onClick = onSearch,
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = modifier
            .statusBarsPadding()
            .padding(start = 16.dp, end = 16.dp, top = 8.dp)
            .fillMaxWidth()
            .height(SEARCH_BAR_HEIGHT)
            .semantics { contentDescription = "Search sessions" },
    ) {
        Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Box {
                IconButton(onClick = { open = true }) { ZIcon(ZIcons.Menu, "Session options", Modifier.size(24.dp)) }
                menu(open) { open = false }
            }
            Text(
                "Search sessions",
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                modifier = Modifier.weight(1f).padding(start = 4.dp),
            )
            IconButton(onClick = onPullRequests, modifier = Modifier.size(40.dp)) {
                ZIcon(ZIcons.PullRequest, "Pull requests", Modifier.size(22.dp))
            }
            actions()
            Box(
                Modifier
                    .padding(start = 4.dp, end = 8.dp)
                    .size(32.dp)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.primary)
                    .clickable(onClickLabel = "Settings", onClick = onSettings)
                    .semantics { contentDescription = "Settings, $account" },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    account.trim().take(1).uppercase().ifEmpty { "Z" },
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.onPrimary,
                )
            }
        }
    }
}

private val DRAWER_BAR_HEIGHT = 64.dp

@Composable
private fun DrawerActions(
    onPullRequests: () -> Unit,
    actions: @Composable RowScope.() -> Unit,
    menu: @Composable (open: Boolean, dismiss: () -> Unit) -> Unit,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    Surface(
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = modifier.statusBarsPadding().padding(end = 16.dp, top = 8.dp),
    ) {
        Row(Modifier.padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onPullRequests) { ZIcon(ZIcons.PullRequest, "Pull requests", Modifier.size(22.dp)) }
            actions()
            Box {
                IconButton(onClick = { open = true }) { ZIcon(ZIcons.More, "Session options", Modifier.size(22.dp)) }
                menu(open) { open = false }
            }
        }
    }
}

private enum class Filter(val label: String) { All("All"), NeedsYou("Needs you"), Working("Working"), Pinned("Pinned") }

fun liveSummary(ws: WorkspaceSnapshot): String? {
    val (working, awaiting) = liveCounts(ws)
    val parts = listOfNotNull(
        if (working > 0) "$working working" else null,
        if (awaiting > 0) "$awaiting need${if (awaiting == 1) "s" else ""} you" else null,
    )
    return parts.joinToString(" · ").ifEmpty { null }
}

internal fun frontRows(ws: WorkspaceSnapshot): List<SessionRow> {
    val seen = HashSet<String>()
    val f = ws.front
    return (f.pinned + f.sections.flatMap { it.sessions } + f.recent + f.groups.flatMap { it.sessions } + f.nested.values.flatten() + f.settled)
        .filter { seen.add(it.id) }
}

private fun liveCounts(ws: WorkspaceSnapshot): Pair<Int, Int> {
    val rows = frontRows(ws)
    return rows.count { it.indicator == ChatIndicator.WORKING || it.indicator == ChatIndicator.WAITING } to rows.count { it.indicator == ChatIndicator.AWAITING_INPUT }
}

class ListEntry(val row: SessionRow, val depth: Int = 0, val children: Int = 0, val open: Boolean = false, val railed: Boolean = false)

private fun withChildren(rows: List<SessionRow>, nested: Map<String, List<SessionRow>>, closed: Set<String>): List<ListEntry> {
    val seen = HashSet<String>()
    return rows.flatMap { row ->
        if (!seen.add(row.id)) return@flatMap emptyList()
        val children = nested[row.id].orEmpty().filter { seen.add(it.id) }
        if (children.isEmpty()) return@flatMap listOf(ListEntry(row))
        val open = row.id !in closed
        listOf(ListEntry(row, children = children.size, open = open)) + if (open) children.map { ListEntry(it, depth = 1) } else emptyList()
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun SessionsScreen(
    model: AppModel,
    onOpen: (String) -> Unit,
    onArchived: () -> Unit,
    selected: String? = null,
    onSearch: () -> Unit = {},
    onSettings: () -> Unit = {},
    searchActions: @Composable RowScope.() -> Unit = {},
    onOpenRoute: (String) -> Unit = {},
    header: (LazyListScope.() -> Unit)? = null,
) {
    val drawer = header != null
    val home = HomeModel.of(LocalContext.current, model)
    val workspace by model.workspace.collectAsState()
    val client by model.client.collectAsState()
    val connectivity by model.connectivity.collectAsState()
    val collapsedGroups by model.collapsed.collectAsState()
    val organization by home.organization.collectAsState()
    val sort by home.sort.collectAsState()
    val activeFirst by home.activeFirst.collectAsState()
    val closedLeads by home.closedLeads.collectAsState()
    val settledOpen by home.settledOpen.collectAsState()
    val icons by home.icons.collectAsState()
    var filter by rememberSaveable { mutableStateOf(Filter.All) }
    var device by rememberSaveable { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    var newSection by remember { mutableStateOf<String?>(null) }
    var renameSection by remember { mutableStateOf<uniffi.zeron_core.SectionView?>(null) }
    var reorder by remember { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }
    var todayOpen by rememberSaveable { mutableStateOf(false) }
    var settledShown by rememberSaveable { mutableStateOf(0) }
    var whatsNew by remember { mutableStateOf(home.whatsNew()) }
    val pull = rememberPullToRefreshState()
    val ws = workspace
    val counts = remember(ws) { ws?.let { liveCounts(it) } ?: (0 to 0) }
    val today = remember(ws, client) { client?.todayPage() }
    val devices = remember(ws) { ws?.let { w -> frontRows(w).map { it.deviceId }.distinct() }.orEmpty() }
    val onDevice = device?.takeIf { drawer && devices.size > 1 && it in devices }
    fun keep(row: SessionRow): Boolean =
        onDevice == null || row.deviceId == onDevice || ws?.front?.nested?.get(row.id).orEmpty().any { it.deviceId == onDevice }
    val asking = remember(ws, onDevice) { ws?.let { NeedsYou.waiting(it, null) }.orEmpty().filter(::keep) }

    LaunchedEffect(client) { home.apply(client) }
    LaunchedEffect(client) { home.refreshToday() }

    val subtitle = when {
        connectivity?.state == ConnectivityState.OFFLINE -> "Offline"
        connectivity?.state == ConnectivityState.RECONNECTING -> "Reconnecting…"
        model.isDemo -> "Demo workspace"
        else -> null
    }

    val userSections = ws?.front?.sections
    val actions = remember(model, onOpen, selected, userSections, organization, icons, ws) {
        RowActions(
            model = model,
            onOpen = onOpen,
            archive = { row -> model.archive(row.id) },
            sections = userSections.orEmpty().map { it.id to it.name },
            newSection = { chatId -> newSection = chatId ?: "" },
            selected = selected,
            inbox = organization == SidebarOrganization.INBOX,
            icon = { row -> home.icon(row.deviceId, row.instanceId) },
            onToggleChildren = home::toggleLead,
            steps = { id -> ws?.front?.nested?.get(id)?.size ?: 0 },
        )
    }

    val list = androidx.compose.foundation.lazy.rememberLazyListState()
    val density = androidx.compose.ui.platform.LocalDensity.current
    val barSpace = with(density) { (SEARCH_BAR_HEIGHT + 16.dp).toPx() + WindowInsets.statusBars.asPaddingValues().calculateTopPadding().toPx() }
    var barHidden by remember { mutableFloatStateOf(0f) }
    val barScroll = remember(barSpace) {
        object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
            override fun onPreScroll(available: androidx.compose.ui.geometry.Offset, source: androidx.compose.ui.input.nestedscroll.NestedScrollSource): androidx.compose.ui.geometry.Offset {
                barHidden = (barHidden - available.y).coerceIn(0f, barSpace)
                return androidx.compose.ui.geometry.Offset.Zero
            }
        }
    }
    val atTop by remember { derivedStateOf { list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset < 8 } }
    LaunchedEffect(atTop) { if (atTop) barHidden = 0f }
    Box(Modifier.fillMaxSize().nestedScroll(barScroll)) {
        sh.zeron.android.design.WallpaperHero(
            model.wallpaper,
            scrollFade = {
                if (list.firstVisibleItemIndex > 0) 0f
                else 1f - list.firstVisibleItemScrollOffset / (with(density) { 400.dp.toPx() })
            },
        )
        PullToRefreshBox(
            isRefreshing = refreshing,
            onRefresh = {
                refreshing = true
                scope.launch {
                    model.refresh()
                    home.refreshToday()
                    refreshing = false
                }
            },
            state = pull,
            modifier = Modifier.fillMaxSize(),
            indicator = {
                PullToRefreshDefaults.LoadingIndicator(
                    state = pull,
                    isRefreshing = refreshing,
                    modifier = Modifier.align(Alignment.TopCenter).padding(WindowInsets.statusBars.asPaddingValues()),
                )
            },
        ) {
            LazyColumn(
                state = list,
                contentPadding = PaddingValues(
                    top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding() + if (drawer) DRAWER_BAR_HEIGHT else SEARCH_BAR_HEIGHT + 16.dp,
                    bottom = if (drawer) 136.dp else 112.dp,
                ),
                modifier = Modifier.fillMaxSize(),
            ) {
                if (subtitle != null) {
                    item("status") {
                        val offline = connectivity?.state == ConnectivityState.OFFLINE
                        Row(
                            Modifier
                                .padding(start = 28.dp, end = 16.dp, top = 4.dp)
                                .then(if (offline) Modifier.clickable(onClickLabel = "Try again") { scope.launch { model.refresh() } } else Modifier),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (offline) {
                                ZIcon(ZIcons.Offline, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.error)
                                Spacer(Modifier.width(6.dp))
                            }
                            Text(
                                if (offline) "$subtitle · Tap to retry" else subtitle,
                                style = MaterialTheme.typography.labelLarge,
                                color = if (offline) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                header?.invoke(this)
                if (drawer && devices.size > 1) {
                    item("devices") {
                        Row(
                            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Pill("All", onDevice == null, onClick = { device = null })
                            for (id in devices) Pill(model.deviceName(id), onDevice == id, onClick = { device = id })
                        }
                    }
                }
                if (!drawer) item("filters") {
                    Row(
                        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        for (f in Filter.entries) {
                            Pill(
                                f.label,
                                filter == f,
                                onClick = { filter = f },
                                count = when (f) {
                                    Filter.NeedsYou -> counts.second
                                    Filter.Working -> counts.first
                                    else -> null
                                },
                            )
                        }
                    }
                }
                if (ws == null) return@LazyColumn
                val front = ws.front
                val nested = front.nested
                fun entries(rows: List<SessionRow>) = withChildren(rows.filter(::keep), nested, closedLeads)
                fun local(id: String) = Fold(id in collapsedGroups) { model.setGroupCollapsed(id, id !in collapsedGroups) }
                fun hidden(rows: List<SessionRow>) = onDevice != null && rows.none(::keep)
                when (filter) {
                    Filter.All -> {
                        if (today != null && today.greeting.isNotEmpty()) {
                            item("today") {
                                TodayCard(today, onOpen = { todayOpen = true }, modifier = Modifier.animateItem().padding(horizontal = 16.dp, vertical = 6.dp))
                            }
                        }
                        val pulls = today?.pullRequests
                        if (asking.isNotEmpty() || pulls != null) {
                            group("needs-you", "Needs you", entries(asking), actions, local("needs-you"), extra = (pulls?.count ?: 0u).toInt()) {
                                if (pulls != null) item("needs-you/prs") { PullRequestAttention(pulls) { onOpenRoute("prs") } }
                            }
                        }
                        if (front.pinned.isNotEmpty() && !hidden(front.pinned)) {
                            group(
                                "pinned", "Pinned", entries(front.pinned), actions, local("pinned"),
                                menu = listOf(MenuAction("Reorder…", ZIcons.Sort) { reorder = true }),
                            )
                        }
                        front.sections.forEachIndexed { at, section ->
                            if (hidden(section.sessions)) return@forEachIndexed
                            val pinnedGroup = section.sessions.firstOrNull()?.pinned == true
                            group(
                                section.id, section.name, entries(section.sessions).map { ListEntry(it.row, it.depth, it.children, it.open, railed = true) }, actions,
                                Fold(section.collapsed) { model.setSectionCollapsed(section.id, !section.collapsed) },
                                menu = listOfNotNull(
                                    section.sessions.firstOrNull()?.let { first ->
                                        MenuAction(if (pinnedGroup) "Unpin group" else "Pin group", ZIcons.Pin) { model.setPinned(first.id, !pinnedGroup) }
                                    },
                                    if (at > 0) MenuAction("Move up", ZIcons.ArrowUp) { moveSection(model, front.sections.map { it.id }, section.id, -1) } else null,
                                    if (at < front.sections.lastIndex) MenuAction("Move down", ZIcons.ArrowDown) { moveSection(model, front.sections.map { it.id }, section.id, 1) } else null,
                                    MenuAction("Rename group…", ZIcons.Rename) { renameSection = section },
                                    MenuAction("Delete group", ZIcons.Delete, destructive = true) { model.deleteSection(section.id) },
                                ),
                            )
                        }
                        when (organization) {
                            SidebarOrganization.BY_PROJECT, SidebarOrganization.BY_DEVICE -> for (g in front.groups) {
                                if (hidden(g.sessions)) continue
                                group("group:${g.id}", g.name, entries(g.sessions), actions, local("group:${g.id}"))
                            }
                            SidebarOrganization.IN_ONE_LIST, SidebarOrganization.INBOX -> if (front.recent.isNotEmpty() && !hidden(front.recent)) {
                                val headed = front.pinned.isNotEmpty() || front.sections.isNotEmpty() || asking.isNotEmpty() || pulls != null
                                group("recent", if (headed) "Recent" else null, entries(front.recent), actions, if (headed) local("recent") else null)
                            }
                        }
                        if (front.settled.isNotEmpty() && !hidden(front.settled)) {
                            val total = front.settled.size
                            val shown = shelfVisible(settledShown.toUInt(), total.toUInt()).toInt()
                            group(
                                "settled", "Settled", entries(front.settled.take(shown)), actions,
                                Fold(!settledOpen) { home.setSettledOpen(!settledOpen) },
                                extra = total - shown,
                            ) {
                                if (shown < total) {
                                    item("settled/more") {
                                        TextButton(
                                            onClick = { settledShown = shelfNext(settledShown.toUInt()).toInt() },
                                            modifier = Modifier.fillMaxWidth().animateItem(),
                                        ) { Text("Show more") }
                                    }
                                }
                            }
                        }
                    }
                    Filter.NeedsYou -> group("f", null, frontRows(ws).filter { it.indicator == ChatIndicator.AWAITING_INPUT }.map { ListEntry(it) }, actions)
                    Filter.Working -> group("f", null, frontRows(ws).filter { it.indicator == ChatIndicator.WORKING || it.indicator == ChatIndicator.WAITING }.map { ListEntry(it) }, actions)
                    Filter.Pinned -> group("f", null, entries(front.pinned), actions)
                }
                val empty = when (filter) {
                    Filter.All -> frontRows(ws).none(::keep)
                    Filter.NeedsYou -> counts.second == 0
                    Filter.Working -> counts.first == 0
                    Filter.Pinned -> front.pinned.isEmpty()
                }
                if (empty) item("empty") { EmptyState(filter) }
            }
        }
        StatusBarScrim(list)
        val options: @Composable (Boolean, () -> Unit) -> Unit = { open, dismiss ->
                OptionsMenu(
                    open, dismiss,
                    organization = organization,
                    sort = sort,
                    activeFirst = activeFirst,
                    home = home,
                    onNewSection = { newSection = "" },
                    onCollapseAll = {
                        val front = ws?.front ?: return@OptionsMenu
                        for (section in front.sections) if (!section.collapsed) model.setSectionCollapsed(section.id, true)
                        (listOf("pinned", "recent", "needs-you") + front.groups.map { "group:${it.id}" }).forEach { model.setGroupCollapsed(it, true) }
                    },
                    onArchived = onArchived,
                )
            }
        if (drawer) {
            DrawerActions(onPullRequests = { onOpenRoute("prs") }, actions = searchActions, menu = options, modifier = Modifier.align(Alignment.TopEnd))
        } else {
            SessionsSearchBar(
                onSearch = onSearch,
                onSettings = onSettings,
                onPullRequests = { onOpenRoute("prs") },
                account = model.accountName,
                actions = searchActions,
                menu = options,
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .graphicsLayer { translationY = -barHidden },
            )
        }
        whatsNew?.let { card ->
            WhatsNewFloatingCard(
                card,
                onOpen = {
                    home.dismissWhatsNew(card.version)
                    whatsNew = null
                    onOpenRoute("whatsnew")
                },
                onDismiss = {
                    home.dismissWhatsNew(card.version)
                    whatsNew = null
                },
                modifier = Modifier.align(Alignment.BottomCenter).then(if (drawer) Modifier.navigationBarsPadding() else Modifier).padding(start = 16.dp, end = 16.dp, bottom = if (drawer) 84.dp else 88.dp),
            )
        }
    }

    newSection?.let { chatId ->
        TextPromptDialog("New group", "", "Create", ZIcons.Folder, onDismiss = { newSection = null }) { name ->
            val id = model.createSection(name)
            if (id != null && chatId.isNotEmpty()) model.move(chatId, id)
        }
    }
    renameSection?.let { section ->
        TextPromptDialog("Rename group", section.name, "Rename", ZIcons.Rename, onDismiss = { renameSection = null }) { name ->
            model.renameSection(section.id, name)
        }
    }
    if (reorder && ws != null) ReorderPinsSheet(model, ws.front.pinned) { reorder = false }
    if (todayOpen && today != null) {
        LaunchedEffect(Unit) { home.refreshToday() }
        TodaySheet(today, home, onAllTasks = { onOpenRoute("tasks") }, onDismiss = { todayOpen = false })
    }
}

private fun moveSection(model: AppModel, ids: List<String>, id: String, step: Int) {
    val at = ids.indexOf(id)
    val neighbour = ids.getOrNull(at + step) ?: return
    runCatching {
        model.client.value?.moveSection(id, if (step > 0) neighbour else null, if (step < 0) neighbour else null)
    }.onFailure { android.util.Log.w("Zeron", "move section failed: $it") }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun OptionsMenu(
    expanded: Boolean,
    onDismiss: () -> Unit,
    organization: SidebarOrganization,
    sort: SidebarSort,
    activeFirst: Boolean,
    home: HomeModel,
    onNewSection: () -> Unit,
    onCollapseAll: () -> Unit,
    onArchived: () -> Unit,
) {
    val sortable = organization != SidebarOrganization.INBOX
    val organize = listOf(
        Triple("By device", ZIcons.Laptop, SidebarOrganization.BY_DEVICE),
        Triple("By project", ZIcons.Project, SidebarOrganization.BY_PROJECT),
        Triple("None", ZIcons.Text, SidebarOrganization.IN_ONE_LIST),
        Triple("Inbox", ZIcons.Bell, SidebarOrganization.INBOX),
    )
    val sorts = listOf(
        Triple("Last updated", ZIcons.Refresh, SidebarSort.LAST_UPDATED),
        Triple("Created", ZIcons.File, SidebarSort.CREATED),
    )
    val colors = MenuDefaults.selectableItemColors(
        selectedContainerColor = MaterialTheme.colorScheme.secondaryContainer,
        selectedTextColor = MaterialTheme.colorScheme.onSecondaryContainer,
        selectedLeadingIconColor = MaterialTheme.colorScheme.onSecondaryContainer,
        selectedTrailingIconColor = MaterialTheme.colorScheme.onSecondaryContainer,
    )
    @Composable
    fun Choice(label: String, icon: Int, selected: Boolean, index: Int, count: Int, enabled: Boolean = true, onClick: () -> Unit) {
        DropdownMenuItem(
            selected = selected,
            onClick = { onClick(); onDismiss() },
            text = { Text(label) },
            shapes = MenuDefaults.itemShape(index, count),
            enabled = enabled,
            leadingIcon = { ZIcon(icon, null, Modifier.size(20.dp)) },
            selectedLeadingIcon = { ZIcon(icon, null, Modifier.size(20.dp)) },
            trailingIcon = if (selected) {
                { ZIcon(ZIcons.Check, "On", Modifier.size(20.dp)) }
            } else {
                null
            },
            colors = colors,
        )
    }
    DropdownMenuPopup(expanded = expanded, onDismissRequest = onDismiss) {
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(0, 3)) {
            MenuDefaults.Label { Text("Organize", style = MaterialTheme.typography.labelMedium) }
            organize.forEachIndexed { i, (label, icon, value) ->
                Choice(label, icon, organization == value, i, organize.size) { home.setOrganization(value) }
            }
        }
        Spacer(Modifier.size(MenuDefaults.GroupSpacing))
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(1, 3)) {
            MenuDefaults.Label { Text("Sort", style = MaterialTheme.typography.labelMedium) }
            sorts.forEachIndexed { i, (label, icon, value) ->
                Choice(label, icon, sort == value, i, sorts.size + 1, enabled = sortable) { home.setSort(value) }
            }
            Choice("Active first", ZIcons.Effort, activeFirst, sorts.size, sorts.size + 1, enabled = sortable) { home.setActiveFirst(!activeFirst) }
        }
        Spacer(Modifier.size(MenuDefaults.GroupSpacing))
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(2, 3)) {
            Choice("New group…", ZIcons.Folder, false, 0, 3, onClick = onNewSection)
            Choice("Collapse all", ZIcons.Collapse, false, 1, 3, onClick = onCollapseAll)
            Choice("Archived", ZIcons.Archive, false, 2, 3, onClick = onArchived)
        }
    }
}

class RowActions(
    val model: AppModel,
    val onOpen: (String) -> Unit,
    val archive: (SessionRow) -> Unit,
    val sections: List<Pair<String, String>>,
    val newSection: (String?) -> Unit,
    val selected: String? = null,
    val inbox: Boolean = false,
    val icon: (SessionRow) -> ImageBitmap? = { null },
    val onToggleChildren: (String) -> Unit = {},
    val steps: (String) -> Int = { 0 },
)

private class Fold(val collapsed: Boolean, val toggle: () -> Unit)

private fun LazyListScope.group(
    id: String,
    title: String?,
    rows: List<ListEntry>,
    actions: RowActions,
    fold: Fold? = null,
    menu: List<MenuAction> = emptyList(),
    extra: Int = 0,
    tail: LazyListScope.() -> Unit = {},
) {
    val collapsed = fold?.collapsed == true
    if (title != null) {
        val count = rows.count { it.depth == 0 } + extra
        val working = rows.any { it.row.indicator == ChatIndicator.WORKING || it.row.indicator == ChatIndicator.WAITING }
        val asking = rows.any { it.row.indicator == ChatIndicator.AWAITING_INPUT }
        item("h-$id") {
            var open by remember { mutableStateOf(false) }
            Box(Modifier.animateItem()) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClick = { fold?.toggle?.invoke() },
                            onLongClick = if (menu.isNotEmpty()) ({ open = true }) else null,
                        )
                        .padding(start = 28.dp, end = 12.dp, top = 20.dp, bottom = 8.dp)
                        .semantics { contentDescription = "$title, $count" },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                        Text(title, style = MaterialTheme.typography.titleSmallEmphasized, color = MaterialTheme.colorScheme.primary, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        Spacer(Modifier.width(8.dp))
                        Text("$count", style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        if (working || asking) {
                            Spacer(Modifier.width(8.dp))
                            if (working) {
                                LoadingIndicator(Modifier.size(18.dp))
                            } else {
                                Box(Modifier.size(7.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primary))
                            }
                        }
                    }
                    if (menu.isNotEmpty()) {
                        IconButton(onClick = { open = true }, modifier = Modifier.size(32.dp)) {
                            ZIcon(ZIcons.More, "$title options", Modifier.size(18.dp))
                        }
                    }
                    if (fold != null) {
                        IconButton(onClick = fold.toggle, modifier = Modifier.size(32.dp)) {
                            ZIcon(if (collapsed) ZIcons.ChevronDown else ZIcons.ChevronUp, if (collapsed) "Expand" else "Collapse", Modifier.size(18.dp))
                        }
                    }
                }
                Box(Modifier.align(Alignment.TopEnd).padding(end = 12.dp, top = 20.dp)) { ActionMenu(open, { open = false }, menu) }
            }
        }
    } else {
        item("h-$id") { Spacer(Modifier.height(8.dp)) }
    }
    if (collapsed) return
    itemsIndexed(rows, key = { _, e -> "$id/${e.row.id}" }) { i, entry ->
        val railColor = MaterialTheme.colorScheme.outlineVariant
        Box(
            Modifier
                .animateItem()
                .then(
                    if (entry.railed) Modifier.drawBehind {
                        val x = (16.dp + 10.dp).toPx()
                        drawLine(railColor, androidx.compose.ui.geometry.Offset(x, 0f), androidx.compose.ui.geometry.Offset(x, size.height), strokeWidth = 1.dp.toPx())
                    } else Modifier,
                )
                .padding(start = 16.dp + 20.dp * (entry.depth + if (entry.railed) 1 else 0), end = 16.dp)
                .padding(bottom = ListItemDefaults.SegmentedGap),
        ) {
            SwipeableSessionRow(entry, i, rows.size, actions)
        }
    }
    tail()
}

@Composable
private fun PullRequestAttention(pulls: TodayPullRequests, onOpen: () -> Unit) {
    Surface(
        onClick = onOpen,
        shape = RoundedCornerShape(24.dp),
        color = cardColor(),
        modifier = Modifier.padding(horizontal = 16.dp).padding(bottom = ListItemDefaults.SegmentedGap).fillMaxWidth(),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.primary.copy(alpha = 0.12f)), contentAlignment = Alignment.Center) {
                ZIcon(ZIcons.PullRequest, null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
            }
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(pulls.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(pulls.meta, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            ZIcon(ZIcons.ChevronRight, null, Modifier.size(20.dp), tint = MaterialTheme.colorScheme.outline)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SwipeableSessionRow(entry: ListEntry, index: Int, count: Int, actions: RowActions) {
    val row = entry.row
    val state = rememberSwipeToDismissBoxState()
    val scope = rememberCoroutineScope()
    val shape = segmentedShapes(index, count).shape
    SwipeToDismissBox(
        state = state,
        onDismiss = {
            when (it) {
                SwipeToDismissBoxValue.EndToStart -> actions.archive(row)
                SwipeToDismissBoxValue.StartToEnd -> {
                    actions.model.setPinned(row.id, !row.pinned)
                    scope.launch { state.reset() }
                }
                else -> Unit
            }
        },
        backgroundContent = {
            val pinning = state.dismissDirection == SwipeToDismissBoxValue.StartToEnd
            Surface(
                Modifier.fillMaxSize(),
                shape = shape,
                color = if (pinning) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.tertiaryContainer,
            ) {
                Box(
                    Modifier.padding(horizontal = 28.dp),
                    contentAlignment = if (pinning) Alignment.CenterStart else Alignment.CenterEnd,
                ) {
                    if (pinning) {
                        ZIcon(ZIcons.Pin, if (row.pinned) "Unpin" else "Pin", tint = MaterialTheme.colorScheme.onSecondaryContainer)
                    } else {
                        ZIcon(ZIcons.Archive, "Archive", tint = MaterialTheme.colorScheme.onTertiaryContainer)
                    }
                }
            }
        },
    ) {
        SessionItem(row, index, count, actions, entry)
    }
}

@Composable
fun cardColor() = if (LocalDarkTheme.current) MaterialTheme.colorScheme.surfaceContainer else MaterialTheme.colorScheme.surfaceContainerLowest

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun SessionItem(row: SessionRow, index: Int, count: Int, actions: RowActions, entry: ListEntry = ListEntry(row)) {
    var menu by remember { mutableStateOf(false) }
    var moving by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val model = actions.model
    val icon = actions.icon(row)
    Box {
        SegmentedListItem(
            onClick = { actions.onOpen(row.id) },
            onLongClick = {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                menu = true
            },
            shapes = segmentedShapes(index, count),
            colors = ListItemDefaults.segmentedColors(
                containerColor = if (row.id == actions.selected) MaterialTheme.colorScheme.secondaryContainer else cardColor(),
            ),
            leadingContent = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (entry.children > 0) {
                        IconButton(onClick = { actions.onToggleChildren(row.id) }, modifier = Modifier.size(28.dp)) {
                            ZIcon(
                                if (entry.open) ZIcons.ChevronDown else ZIcons.ChevronRight,
                                if (entry.open) "Hide ${entry.children} steps" else "Show ${entry.children} steps",
                                Modifier.size(18.dp),
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Spacer(Modifier.width(4.dp))
                    }
                    if (row.settled) HarnessMarks(marksOf(row), 20.dp, MaterialTheme.colorScheme.onSurfaceVariant, icon) else HarnessTile(row, icon)
                }
            },
            supportingContent = if (row.settled) null else ({ Subline(row) }),
            trailingContent = {
                Column(horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    RowStatus(row)
                    if (!row.settled) row.pullRequest?.let { PrBadge(it.number, it.state) }
                }
            },
        ) {
            Text(
                row.title,
                style = if (row.unseen) MaterialTheme.typography.titleMediumEmphasized else MaterialTheme.typography.titleMedium,
                color = if (row.settled || row.sidechatExpired) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        SessionPreviewMenu(
            menu,
            { menu = false },
            row,
            actions.steps(row.id),
            listOfNotNull(
                MenuAction(if (row.pinned) "Unpin" else "Pin", ZIcons.Pin) { model.setPinned(row.id, !row.pinned) },
                if (actions.inbox) MenuAction(if (row.settled) "Unsettle" else "Settle", if (row.settled) ZIcons.Unarchive else ZIcons.Check) { setSettled(model, row.id, !row.settled) } else null,
                MenuAction("Move to group…", ZIcons.Folder) { moving = true },
                MenuAction("Rename…", ZIcons.Rename) { renaming = true },
                MenuAction("Archive", ZIcons.Archive) { actions.archive(row) },
                MenuAction("Delete", ZIcons.Delete, destructive = true) { deleting = true },
            ),
        )
        ChoiceMenu(
            moving,
            { moving = false },
            listOf(
                MenuSection("Move to group", actions.sections.map { (id, name) ->
                    MenuChoice(name, row.sectionId == id, leading = { ZIcon(ZIcons.Folder, null, Modifier.size(20.dp)) }) { model.move(row.id, id) }
                } + listOf(
                    MenuChoice("No group", row.sectionId == null, leading = { ZIcon(ZIcons.Home, null, Modifier.size(20.dp)) }) { model.move(row.id, null) },
                    MenuChoice("New group…", false, leading = { ZIcon(ZIcons.Plus, null, Modifier.size(20.dp)) }) { actions.newSection(row.id) },
                )),
            ),
        )
    }
    if (renaming) RenameDialog(row.title, onDismiss = { renaming = false }) { model.rename(row.id, it) }
    if (deleting) {
        AlertDialog(
            onDismissRequest = { deleting = false },
            icon = { ZIcon(ZIcons.Delete, null) },
            title = { Text("Delete “${row.title}”?") },
            text = { Text("It goes from every device.") },
            confirmButton = {
                TextButton(onClick = { deleting = false; model.delete(row.id) }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Cancel") } },
        )
    }
}

private fun setSettled(model: AppModel, id: String, settled: Boolean) {
    runCatching { model.client.value?.setSessionSettled(id, settled) }
        .onFailure { android.util.Log.w("Zeron", "settle failed: $it") }
}

private fun marksOf(row: SessionRow): List<String> = row.harnessMarks.ifEmpty { listOf(row.harness ?: "claude-code") }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SessionPreviewMenu(expanded: Boolean, onDismiss: () -> Unit, row: SessionRow, steps: Int, actions: List<MenuAction>) {
    DropdownMenuPopup(expanded = expanded, onDismissRequest = onDismiss) {
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(0, 2)) {
            Column(
                Modifier.widthIn(max = 300.dp).padding(horizontal = 16.dp, vertical = 12.dp).semantics { contentDescription = "Session preview" },
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                val muted = MaterialTheme.colorScheme.onSurfaceVariant
                Text(row.title, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                RowStatus(row)
                row.preview?.takeIf { it.isNotBlank() }?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = muted, maxLines = 4, overflow = TextOverflow.Ellipsis) }
                listOfNotNull(row.project?.name, row.deviceName, row.branch).joinToString(" · ").takeIf { it.isNotEmpty() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                listOfNotNull(row.harnessLabel, row.modelLabel).joinToString(" · ").takeIf { it.isNotEmpty() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = muted, maxLines = 1)
                }
                if (steps > 0) Text("$steps step thread${if (steps == 1) "" else "s"}", style = MaterialTheme.typography.bodySmall, color = muted)
            }
        }
        Spacer(Modifier.size(MenuDefaults.GroupSpacing))
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(1, 2)) {
            actions.forEachIndexed { i, a ->
                val tint = if (a.destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
                DropdownMenuItem(
                    onClick = { onDismiss(); a.onClick() },
                    text = { Text(a.label, color = tint) },
                    shape = MenuDefaults.itemShape(i, actions.size).shape,
                    leadingIcon = { ZIcon(a.icon, null, Modifier.size(20.dp), tint = tint) },
                )
            }
        }
    }
}

@Composable
private fun RowStatus(row: SessionRow) {
    val ring = row.backgroundRing
    @Composable
    fun line(text: String, color: Color, glyph: @Composable () -> Unit) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            glyph()
            Spacer(Modifier.width(5.dp))
            Text(text, style = MaterialTheme.typography.labelLarge, color = color, maxLines = 1)
        }
    }
    @Composable
    fun ringGlyph() = Box(Modifier.size(11.dp).border(BorderStroke(2.dp, MaterialTheme.colorScheme.primary), CircleShape))
    when {
        row.sidechatExpired -> line("Expired", MaterialTheme.colorScheme.outline) {
            Box(Modifier.size(7.dp).clip(CircleShape).background(MaterialTheme.colorScheme.outline))
        }
        row.sendState == uniffi.zeron_core.SendState.FAILED || ring == null -> StatusLabel(row)
        row.indicator == ChatIndicator.WORKING || row.indicator == ChatIndicator.WAITING -> line(row.backgroundLabel ?: "Working", MaterialTheme.colorScheme.onSurface) { ringGlyph() }
        row.indicator == ChatIndicator.COMPLETED && row.unseen -> line("Done", successColor()) { ringGlyph() }
        else -> line(if (ring > 0u) "$ring · ${row.timeLabel}" else row.timeLabel, MaterialTheme.colorScheme.outline) { ringGlyph() }
    }
}

@Composable
fun HarnessTile(row: SessionRow, icon: ImageBitmap? = null) {
    val tone = ProjectColors.color(row.colorIndex(), LocalDarkTheme.current)
    Box(
        Modifier
            .heightIn(min = 48.dp)
            .widthIn(min = 48.dp)
            .height(48.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(tone.copy(alpha = if (LocalDarkTheme.current) 0.18f else 0.12f))
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) { HarnessMarks(marksOf(row), 24.dp, MaterialTheme.colorScheme.onSurface, icon) }
}

internal fun waitingLine(row: SessionRow): String? = waitingParts(row)?.let { (first, more) -> first + more }

internal fun waitingParts(row: SessionRow): Pair<String, String>? {
    val first = row.waitingOn.firstOrNull() ?: return null
    val more = row.waitingOn.size - 1
    return "Waiting on $first" to if (more > 0) " (+$more more)" else ""
}

@Composable
private fun Subline(row: SessionRow) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val waiting = waitingParts(row)
    Row(verticalAlignment = Alignment.CenterVertically) {
        val project = row.project
        if (project != null) {
            ProjectTile(project.name, project.colorIndex.toInt(), 16.dp)
            Spacer(Modifier.width(6.dp))
        }
        if (waiting != null) {
            val (first, more) = waiting
            Text(first, style = MaterialTheme.typography.bodyMedium, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
            if (more.isNotEmpty()) Text(more, style = MaterialTheme.typography.bodyMedium, color = muted, maxLines = 1, softWrap = false)
            return@Row
        }
        Text(
            project?.name ?: row.deviceName ?: "No project",
            style = MaterialTheme.typography.bodyMedium,
            color = muted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        row.branch?.takeIf { it.isNotEmpty() }?.let { branch ->
            Spacer(Modifier.width(10.dp))
            ZIcon(ZIcons.Branch, null, Modifier.size(14.dp), tint = muted.copy(alpha = 0.7f))
            Spacer(Modifier.width(3.dp))
            Text(branch, style = MaterialTheme.typography.bodyMedium, color = muted.copy(alpha = 0.7f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
fun PrBadge(number: ULong, state: PullRequestState) {
    val tone = when (state) {
        PullRequestState.OPEN -> successColor()
        PullRequestState.MERGED -> MaterialTheme.colorScheme.primary
        PullRequestState.CLOSED -> MaterialTheme.colorScheme.error
    }
    Surface(shape = RoundedCornerShape(8.dp), color = tone.copy(alpha = 0.12f), contentColor = tone) {
        Row(Modifier.padding(horizontal = 6.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            ZIcon(ZIcons.PullRequest, null, Modifier.size(13.dp))
            Spacer(Modifier.width(3.dp))
            Text("$number", style = MaterialTheme.typography.labelMediumEmphasized)
        }
    }
}

@Composable
private fun WhatsNewFloatingCard(card: WhatsNewCard, onOpen: () -> Unit, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val entry = card.entry ?: return
    val hero = remember(entry.hero) {
        entry.hero?.let { uniffi.zeron_core.docsImage(it) }?.let { android.graphics.BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap()
    }
    Surface(
        shape = RoundedCornerShape(24.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = modifier
            .widthIn(max = 560.dp)
            .fillMaxWidth()
            .shadow(16.dp, RoundedCornerShape(24.dp))
            .semantics { contentDescription = "What's new" },
    ) {
        Box {
            Column(Modifier.padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (hero != null) {
                    androidx.compose.foundation.Image(
                        hero,
                        null,
                        contentScale = androidx.compose.ui.layout.ContentScale.Crop,
                        modifier = Modifier.fillMaxWidth().height(120.dp).clip(RoundedCornerShape(12.dp)),
                    )
                    Spacer(Modifier.height(8.dp))
                }
                Text("New · v${entry.version}", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                Text(
                    entry.features.firstOrNull()?.title ?: "What's new in v${entry.version}",
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(end = 32.dp),
                )
                TextButton(onClick = onOpen, contentPadding = PaddingValues(0.dp)) { Text("See what's new →") }
            }
            IconButton(onClick = onDismiss, modifier = Modifier.align(Alignment.TopEnd).padding(4.dp)) {
                ZIcon(ZIcons.Close, "Dismiss", Modifier.size(20.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
fun RenameDialog(current: String, onDismiss: () -> Unit, onRename: (String) -> Unit) =
    TextPromptDialog("Rename session", current, "Rename", ZIcons.Rename, onDismiss, onRename)

@Composable
fun TextPromptDialog(title: String, current: String, confirm: String, icon: Int, onDismiss: () -> Unit, onConfirm: (String) -> Unit) {
    var text by remember { mutableStateOf(current) }
    val focus = remember { androidx.compose.ui.focus.FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { ZIcon(icon, null) },
        title = { Text(title) },
        text = {
            OutlinedTextField(
                text, { text = it },
                singleLine = true,
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier.focusRequester(focus),
            )
        },
        confirmButton = {
            TextButton(onClick = { onConfirm(text.trim()); onDismiss() }, enabled = text.isNotBlank()) { Text(confirm) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun ReorderPinsSheet(model: AppModel, pinned: List<SessionRow>, onDismiss: () -> Unit) {
    val sheet = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true)
    androidx.compose.material3.ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
        Text("Reorder pinned", style = MaterialTheme.typography.headlineSmallEmphasized, modifier = Modifier.padding(start = 24.dp, bottom = 16.dp))
        LazyColumn(contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
            itemsIndexed(pinned, key = { _, r -> r.id }) { i, row ->
                SegmentedListItem(
                    onClick = {},
                    shapes = segmentedShapes(i, pinned.size),
                    colors = ListItemDefaults.segmentedColors(containerColor = cardColor()),
                    leadingContent = { HarnessTile(row) },
                    trailingContent = {
                        Row {
                            IconButton(onClick = { model.movePin(row.id, pinned.getOrNull(i - 2)?.id, pinned[i - 1].id) }, enabled = i > 0) {
                                ZIcon(ZIcons.ChevronUp, "Move up", Modifier.size(20.dp))
                            }
                            IconButton(onClick = { model.movePin(row.id, pinned[i + 1].id, pinned.getOrNull(i + 2)?.id) }, enabled = i < pinned.size - 1) {
                                ZIcon(ZIcons.ChevronDown, "Move down", Modifier.size(20.dp))
                            }
                        }
                    },
                    modifier = Modifier.animateItem().padding(bottom = ListItemDefaults.SegmentedGap),
                ) { Text(row.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
        }
    }
}

@Composable
private fun EmptyState(filter: Filter) {
    Column(Modifier.fillMaxWidth().padding(48.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        ZIcon(ZIcons.Chat, null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.outline)
        Spacer(Modifier.height(12.dp))
        Text(
            when (filter) {
                Filter.All -> "No sessions yet"
                Filter.NeedsYou -> "Nothing needs you"
                Filter.Working -> "No agents working"
                Filter.Pinned -> "Nothing pinned"
            },
            style = MaterialTheme.typography.titleLarge,
        )
    }
}
