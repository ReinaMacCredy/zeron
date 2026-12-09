package sh.zeron.android.ui

import android.net.Uri
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipAnchorPosition
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import sh.zeron.android.core.AppModel
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import sh.zeron.android.design.ZeronTheme

@Composable
fun ZeronRoot(model: AppModel) {
    val appearance by model.appearance.collectAsState()
    ZeronTheme(appearance) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            val client by model.client.collectAsState()
            Box(Modifier.fillMaxSize()) {
                AnimatedContent(client != null, transitionSpec = { fadeIn() togetherWith fadeOut() }, label = "root") { signedIn ->
                    if (signedIn) MainNav(model) else SignInScreen(model)
                }
                sh.zeron.android.voice.VoiceHost(model.voice)
            }
        }
    }
}

object Routes {
    const val HOME = "home"
    const val CHAT = "chat/{id}"
    const val SETTINGS = "settings"
    const val ARCHIVED = "archived"
    const val VOICE = "voice"
    const val VOICE_SETTINGS = "voice-settings"
    const val PROVIDERS = "providers?target={target}"
    const val CLOUD = "cloud"
    const val BILLING = "billing"
    const val CLOUD_REPOS = "cloud-repos"
    const val ACCOUNTS = "accounts/{target}?signin={signin}"
    const val WELCOME = "welcome?step={step}"
    const val TERMINAL = "terminal/{chat}?id={id}"
    const val SUBAGENT = "subagent/{parent}/{doc}?title={title}&running={running}"
    const val TASKS = "tasks"
    const val PRS = "prs"
    const val PR = "pr?url={url}&device={device}"
    const val GIT = "git?history={history}"
    const val HOST_PAGE = "host-page/{page}?host={host}"
    const val WHATS_NEW = "whatsnew"
    const val DOCS = "docs"
    const val DOC = "doc/{id}"
    const val APPEARANCE = "appearance"
    fun chat(id: String) = "chat/$id"
    fun providers(target: String?) = "providers" + (target?.let { "?target=${Uri.encode(it)}" } ?: "")
    fun accounts(target: String, signIn: Boolean) = "accounts/${Uri.encode(target)}?signin=$signIn"
    fun welcome(step: String?) = "welcome" + (step?.let { "?step=${Uri.encode(it)}" } ?: "")
    fun terminal(chat: String, id: String?) = "terminal/${Uri.encode(chat)}" + (id?.let { "?id=${Uri.encode(it)}" } ?: "")
    fun subagent(parent: String, doc: String, title: String, running: Boolean) =
        "subagent/${Uri.encode(parent)}/${Uri.encode(doc)}?title=${Uri.encode(title)}&running=$running"
    fun pr(url: String, device: String?) = "pr?url=${Uri.encode(url)}" + (device?.let { "&device=${Uri.encode(it)}" } ?: "")
    fun git(history: Boolean) = "git?history=$history"
    fun hostPage(page: String, host: String?) = "host-page/${Uri.encode(page)}" + (host?.let { "?host=${Uri.encode(it)}" } ?: "")
    fun doc(id: String) = "doc/${Uri.encode(id)}"

    fun settingsPage(route: String): String? = when {
        route == "whatsnew" -> WHATS_NEW
        route == "docs" -> DOCS
        route == "appearance" -> APPEARANCE
        route.startsWith("doc:") -> doc(route.removePrefix("doc:"))
        route.startsWith("page:") -> route.removePrefix("page:").split('@', limit = 2).let { hostPage(it[0].ifEmpty { "mac" }, it.getOrNull(1)) }
        else -> null
    }
}

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun MainNav(model: AppModel) {
    val nav = rememberNavController()
    val context = androidx.compose.ui.platform.LocalContext.current
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize()) {
    val wide = maxWidth >= 700.dp && maxHeight >= 480.dp
    val roomy = maxWidth >= 1100.dp
    val sidebarWidth = if (maxWidth < 1000.dp) 320.dp else 380.dp
    val shell = remember { TabletShellState() }
    val open: (String) -> Unit = { id -> if (wide) shell.select(id) else nav.navigate(Routes.chat(id)) }
    LaunchedEffect(wide) {
        if (!wide) {
            val id = shell.selected ?: return@LaunchedEffect
            shell.select(null)
            nav.navigate(Routes.chat(id))
        } else {
            val entry = nav.currentBackStackEntry ?: return@LaunchedEffect
            if (entry.destination.route == Routes.CHAT) {
                val id = entry.arguments?.getString("id")
                nav.popBackStack(Routes.HOME, inclusive = false)
                shell.select(id)
            }
        }
    }
    val home = remember(model) { sh.zeron.android.core.HomeModel.of(context, model) }
    val tasksPinned by home.tasksPinned.collectAsState()
    val tabs = remember(tasksPinned) { listOfNotNull(PhoneTab.Home, PhoneTab.Bot, if (tasksPinned) PhoneTab.Tasks else null, PhoneTab.More) }
    var tab by rememberSaveable { mutableStateOf(PhoneTab.Home) }
    val shownTab = if (tab in tabs) tab else PhoneTab.More
    var drawerOpen by rememberSaveable { mutableStateOf(false) }
    var drawerSearching by rememberSaveable { mutableStateOf(false) }
    var composePending by remember { mutableStateOf(false) }
    var homeComposing by remember { mutableStateOf(false) }
    LaunchedEffect(wide) { if (wide) drawerOpen = false }
    var underDrawer by remember { mutableStateOf(false) }
    LaunchedEffect(underDrawer) {
        if (underDrawer) {
            delay(400)
            underDrawer = false
        }
    }
    fun showTab(t: PhoneTab) {
        underDrawer = drawerOpen
        drawerOpen = false
        drawerSearching = false
        nav.popBackStack(Routes.HOME, inclusive = false)
        tab = t
    }
    fun openFromDrawer(id: String) {
        underDrawer = drawerOpen
        drawerOpen = false
        drawerSearching = false
        nav.popBackStack(Routes.HOME, inclusive = false)
        nav.navigate(Routes.chat(id))
    }
    fun compose() {
        showTab(PhoneTab.Home)
        composePending = true
    }
    var taskPending by rememberSaveable { mutableStateOf<String?>(null) }
    var needsYou by remember { mutableStateOf(false) }
    var needsYouExcluding by remember { mutableStateOf<String?>(null) }
    var workingOpen by remember { mutableStateOf(false) }
    val workspaceNow by model.workspace.collectAsState()
    val workingRows = remember(workspaceNow) {
        workspaceNow?.let { ws -> frontRows(ws).filter { it.indicator == uniffi.zeron_core.ChatIndicator.WORKING } }.orEmpty()
    }
    // A debug `companion` extra opens over the launch route's chat, once.
    var companionPending by rememberSaveable { mutableStateOf(model.launch.companion) }
    var companionChat by rememberSaveable { mutableStateOf(model.launch.route?.removePrefix("chat:")?.substringBefore('/')) }

    fun openCloudRoute(route: String, parts: List<String>) {
        when (parts[0]) {
            "welcome" -> nav.navigate(Routes.welcome(parts.getOrNull(1)))
            "cloud", "billing", "providers", "accounts" -> {
                val target = when {
                    parts[0] == "cloud" && parts.getOrNull(1) == "billing" -> Routes.BILLING
                    parts[0] == "cloud" && parts.getOrNull(1) == "repos" -> Routes.CLOUD_REPOS
                    parts[0] == "cloud" -> Routes.CLOUD
                    parts[0] == "billing" -> Routes.BILLING
                    parts[0] == "providers" -> Routes.providers(parts.getOrNull(1))
                    else -> Routes.accounts(route.removePrefix("accounts:"), signIn = false)
                }
                if (wide) shell.settings = target else nav.navigate(target)
            }
        }
    }

    fun openTasks(path: String) {
        if (path.startsWith("task:")) taskPending = path.removePrefix("task:")
        if (wide) return shell.openPage("tasks")
        if (tasksPinned) return showTab(PhoneTab.Tasks)
        showTab(PhoneTab.More)
        nav.navigate(Routes.TASKS)
    }

    fun openRoute(route: String) {
        val parts = route.split(':')
        val settingsPage = Routes.settingsPage(route)
        when {
            route == "new" -> if (wide) shell.newSession() else compose()
            route == "search" -> if (wide) shell.searching = true else {
                drawerSearching = true
                drawerOpen = true
            }
            route == "settings" || route == "more" -> if (wide) {
                shell.settings = Routes.SETTINGS
            } else {
                drawerOpen = false
                nav.navigate(Routes.SETTINGS) { launchSingleTop = true }
            }
            route == "archived" -> nav.navigate(Routes.ARCHIVED)
            route == "needs-you" -> {
                needsYouExcluding = null
                needsYou = true
            }
            route.startsWith("chat:") -> {
                val path = route.removePrefix("chat:")
                val id = path.substringBefore('/')
                when (val panel = path.substringAfter('/', "").ifEmpty { null }) {
                    null -> Unit
                    "needs-you" -> {
                        needsYouExcluding = id
                        needsYou = true
                    }
                    else -> {
                        companionChat = id
                        companionPending = panel
                    }
                }
                open(id)
            }
            route == "tasks" || route.startsWith("tasks:") -> openTasks(route.removePrefix("tasks").removePrefix(":"))
            route == "prs" -> if (wide) shell.openPage("prs") else nav.navigate(Routes.PRS)
            route == "git" || route == "git-history" -> if (wide) shell.openPage(route) else nav.navigate(Routes.git(history = route == "git-history"))
            route.startsWith("pr:") -> if (wide) shell.pages.add(route) else nav.navigate(Routes.pr(route.removePrefix("pr:"), null))
            settingsPage != null -> if (wide) {
                shell.settings = settingsPage
            } else {
                drawerOpen = false
                nav.navigate(settingsPage)
            }
            else -> openCloudRoute(route, parts)
        }
    }

    LaunchedEffect(Unit) {
        model.launch.route?.let(::openRoute)
    }
    // First run after signing in: the welcome pages (once per account).
    val client by model.client.collectAsState()
    LaunchedEffect(client) {
        if (client != null && model.launch.route == null && shouldShowOnboarding(context, model)) nav.navigate(Routes.welcome(null))
    }
    LaunchedEffect(Unit) {
        model.voice.stageRequests.collect {
            if (nav.currentDestination?.route != Routes.VOICE) nav.navigate(Routes.VOICE) { launchSingleTop = true }
        }
    }
    // A rig's `send-on-open` is sent to the launch route's chat, once.
    var sendPending by rememberSaveable { mutableStateOf(model.launch.sendOnOpen) }
    /** A session page with its companions wired to the nav stack (phone) or the inspector (large screens). */
    @Composable
    fun Session(id: String, onBack: () -> Unit, beside: Boolean = false, titleOverride: (@Composable (openMenu: () -> Unit) -> Unit)? = null) {
        SessionScreen(
            model,
            id,
            onBack = onBack,
            onOpenVoice = { nav.navigate(Routes.VOICE) { launchSingleTop = true } },
            onVoiceSettings = { nav.navigate(Routes.VOICE_SETTINGS) },
            onOpenSideChat = { side -> if (beside) shell.push(id, InspectorPage.SideChat(side)) else nav.navigate(Routes.chat(side)) },
            onOpenChat = { chat -> if (beside) shell.select(chat) else nav.navigate(Routes.chat(chat)) },
            onOpenTerminal = { chat, terminal -> if (beside) shell.push(chat, InspectorPage.Terminal(terminal)) else nav.navigate(Routes.terminal(chat, terminal)) },
            onOpenSubagent = { parent, doc, title, running ->
                if (beside) shell.push(id, InspectorPage.Subagent(parent, doc, title, running)) else nav.navigate(Routes.subagent(parent, doc, title, running))
            },
            openCompanion = companionPending?.takeIf { id == companionChat }?.also { companionPending = null },
            sendOnOpen = sendPending?.takeIf { id == model.launch.route?.removePrefix("chat:") }?.also { sendPending = null },
            onOpenAccounts = { target, signIn -> nav.navigate(Routes.accounts(target.encode(), signIn)) },
            onOpenBilling = { if (wide) shell.settings = Routes.BILLING else nav.navigate(Routes.BILLING) },
            onShowCompanions = if (beside) ({ section -> shell.toggleCompanions(id, section) }) else null,
            onNeedsYou = {
                needsYouExcluding = id
                needsYou = true
            },
            onOpenRoute = ::openRoute,
            drawerButton = if (beside) null else ({ DrawerButton(rememberDrawerCount(model, id)) { drawerOpen = true } }),
            titleOverride = titleOverride,
        )
    }

    Box(
        Modifier.fillMaxSize().onPreviewKeyEvent { e ->
            if (e.type != KeyEventType.KeyDown || !(e.isCtrlPressed || e.isMetaPressed)) return@onPreviewKeyEvent false
            val chat = if (wide) shell.selected else nav.currentBackStackEntry?.takeIf { it.destination.route == Routes.CHAT }?.arguments?.getString("id")
            when {
                e.key == Key.N -> true.also { openRoute("new") }
                e.key == Key.F && e.isShiftPressed -> true.also { openRoute("search") }
                e.key == Key.B && wide -> true.also { shell.sidebar = !shell.sidebar }
                e.key == Key.J && chat != null -> true.also {
                    val live = model.terminals.tabs(chat).firstOrNull { it.isLive }?.ref?.id
                    if (wide) shell.push(chat, InspectorPage.Terminal(live)) else nav.navigate(Routes.terminal(chat, live))
                }
                e.key == Key.Zero && e.isAltPressed && chat != null && wide -> true.also { shell.toggleCompanions(chat, null) }
                else -> false
            }
        },
    ) {
    val reduceMotion = rememberReduceMotion()
    val behind = androidx.compose.animation.core.animateFloatAsState(if (drawerOpen && !wide) 1f else 0f, shellSpec(360, reduceMotion), label = "drawer-behind")
    Box(
        Modifier
            .fillMaxSize()
            .graphicsLayer {
                val p = behind.value
                alpha = 1f - p
                translationX = 36.dp.toPx() * p
                renderEffect = if (p > 0f && !reduceMotion) androidx.compose.ui.graphics.BlurEffect(12.dp.toPx() * p, 12.dp.toPx() * p) else null
            }
            .then(if (drawerOpen && !wide) Modifier.clearAndSetSemantics {} else Modifier)
            .pointerInput(wide) {
                if (wide) return@pointerInput
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Final)
                    val route = nav.currentBackStackEntry?.destination?.route
                    if (route != Routes.HOME && route != Routes.CHAT) return@awaitEachGesture
                    while (true) {
                        val change = awaitPointerEvent(PointerEventPass.Final).changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed || change.isConsumed) break
                        val dx = change.position.x - down.position.x
                        val dy = kotlin.math.abs(change.position.y - down.position.y)
                        if (dx > viewConfiguration.touchSlop * 3 && dx > dy * 2) {
                            drawerOpen = true
                            break
                        }
                        if (dy > viewConfiguration.touchSlop * 3) break
                    }
                }
            },
    ) {
    NavHost(
        nav,
        startDestination = Routes.HOME,
        enterTransition = { if (underDrawer) EnterTransition.None else fadeIn(tween(700)) },
        exitTransition = { if (underDrawer) ExitTransition.None else fadeOut(tween(700)) },
    ) {
        composable(Routes.HOME) {
            if (!wide) {
                val drawerCount = rememberDrawerCount(model)
                val tasksBadge = sh.zeron.android.ui.tasks.rememberTasksBadge(model)
                val drawerButton: @Composable () -> Unit = { DrawerButton(drawerCount) { drawerOpen = true } }
                val imeUp = androidx.compose.foundation.layout.WindowInsets.isImeVisible
                androidx.activity.compose.BackHandler(enabled = shownTab != PhoneTab.Home) { tab = PhoneTab.Home }
                PhoneShell(
                    tabs,
                    shownTab,
                    onTab = { tab = it },
                    showBar = !imeUp && !(shownTab == PhoneTab.Home && homeComposing),
                    badge = { t ->
                        when (t) {
                            PhoneTab.Tasks -> tasksBadge
                            PhoneTab.More -> if (tasksPinned) 0 else tasksBadge
                            else -> 0
                        }
                    },
                ) { t ->
                    when (t) {
                        PhoneTab.Home -> NewSessionScreen(
                            model,
                            onClose = null,
                            onCreated = open,
                            onOpenBilling = { nav.navigate(Routes.BILLING) },
                            focusOnAppear = composePending,
                            onFocusRequested = { composePending = false },
                            onOpenRoute = ::openRoute,
                            inTab = true,
                            leading = drawerButton,
                            onComposing = { homeComposing = it },
                            needsYou = drawerCount,
                            onNeedsYou = { openRoute("needs-you") },
                            working = workingRows.size,
                            onWorking = { workingOpen = true },
                        )
                        PhoneTab.Bot -> BotPage(
                            model,
                            leading = drawerButton,
                            onOpenChat = open,
                            onOpenBilling = { nav.navigate(Routes.BILLING) },
                            onOpenRoute = ::openRoute,
                        ) { chat, title -> Session(chat, onBack = {}, titleOverride = title) }
                        PhoneTab.Tasks -> sh.zeron.android.ui.tasks.TasksScreen(
                            model,
                            onOpenChat = open,
                            openTask = taskPending?.also { taskPending = null },
                            leading = drawerButton,
                        )
                        PhoneTab.More -> MoreScreen(
                            model,
                            tasksPinned = tasksPinned,
                            tasksBadge = tasksBadge,
                            leading = drawerButton,
                            onPinTasks = home::setTasksPinned,
                            onTasks = { openRoute("tasks") },
                            onSettings = { openRoute("settings") },
                            onOpenRoute = ::openRoute,
                        )
                    }
                }
            } else {
                TabletShell(
                    model,
                    shell,
                    roomy = roomy,
                    sidebarWidth = sidebarWidth,
                    sidebar = {
                        if (shell.searching) {
                            SearchScreen(model, onBack = { shell.searching = false }, onOpen = { id ->
                                shell.searching = false
                                open(id)
                            })
                        } else {
                            SessionsPage(
                                model,
                                open,
                                selected = shell.selected,
                                onSettings = { shell.settings = Routes.SETTINGS },
                                onSearch = { shell.searching = true },
                                onNew = { shell.newSession() },
                                onArchived = { shell.settings = Routes.ARCHIVED },
                                onVoice = { nav.navigate(Routes.VOICE) { launchSingleTop = true } },
                                onVoiceSettings = { nav.navigate(Routes.VOICE_SETTINGS) },
                                onOpenRoute = ::openRoute,
                            )
                        }
                    },
                    session = { id -> Session(id, onBack = { shell.select(null) }, beside = true) },
                    draft = {
                        NewSessionScreen(
                            model,
                            onClose = null,
                            onCreated = { id -> shell.select(id) },
                            onOpenBilling = { shell.settings = Routes.BILLING },
                            focusOnAppear = shell.draftToken > 0,
                            onOpenRoute = ::openRoute,
                        )
                    },
                    page = { chat, page -> InspectorPageContent(model, shell, chat, page) },
                    detail = { route ->
                        when {
                            route == "tasks" -> sh.zeron.android.ui.tasks.TasksScreen(model, onOpenChat = open, openTask = taskPending?.also { taskPending = null })
                            route == "prs" -> sh.zeron.android.ui.git.PullRequestsScreen(model, onBack = shell::popPage, onOpenRoute = ::openRoute)
                            route.startsWith("pr:") -> sh.zeron.android.ui.git.PullRequestScreen(model, route.removePrefix("pr:"), null, onBack = shell::popPage, onOpenChat = open, onOpenRoute = ::openRoute)
                            route == "git" || route == "git-history" -> sh.zeron.android.ui.git.GitScreen(model, route == "git-history", onBack = shell::popPage, onOpenChat = open)
                        }
                    },
                )
            }
        }
        settingsGraph(nav, model, openChat = { id ->
            nav.popBackStack(Routes.HOME, inclusive = false)
            open(id)
        }, openRoute = ::openRoute)
        composable(Routes.TASKS) {
            sh.zeron.android.ui.tasks.TasksScreen(
                model,
                onOpenChat = { id ->
                    nav.popBackStack(Routes.HOME, inclusive = false)
                    open(id)
                },
                openTask = taskPending?.also { taskPending = null },
                onBack = { nav.popBackStack() },
            )
        }
        composable(Routes.PRS) {
            sh.zeron.android.ui.git.PullRequestsScreen(model, onBack = { nav.popBackStack() }, onOpenRoute = ::openRoute)
        }
        composable(
            Routes.PR,
            arguments = listOf(navArgument("url") { type = NavType.StringType }, navArgument("device") { type = NavType.StringType; nullable = true }),
        ) { entry ->
            val url = entry.arguments?.getString("url") ?: return@composable
            sh.zeron.android.ui.git.PullRequestScreen(model, url, entry.arguments?.getString("device"), onBack = { nav.popBackStack() }, onOpenChat = open, onOpenRoute = ::openRoute)
        }
        composable(Routes.GIT, arguments = listOf(navArgument("history") { type = NavType.BoolType; defaultValue = false })) { entry ->
            sh.zeron.android.ui.git.GitScreen(model, entry.arguments?.getBoolean("history") == true, onBack = { nav.popBackStack() }, onOpenChat = open)
        }
        composable(Routes.CHAT) { entry ->
            val id = entry.arguments?.getString("id") ?: return@composable
            val lead = model.row(id)?.parentChatId?.takeIf { model.row(it) != null }
            val below = nav.previousBackStackEntry?.takeIf { it.destination.route == Routes.CHAT }?.arguments?.getString("id")
            val toLead = lead != null && lead != below
            val back = {
                nav.popBackStack()
                if (toLead) nav.navigate(Routes.chat(lead))
            }
            androidx.activity.compose.BackHandler(enabled = toLead) { back() }
            Session(id, onBack = back)
        }
        composable(
            Routes.TERMINAL,
            arguments = listOf(navArgument("chat") { type = NavType.StringType }, navArgument("id") { type = NavType.StringType; nullable = true }),
        ) { entry ->
            val chat = entry.arguments?.getString("chat") ?: return@composable
            TerminalScreen(
                model,
                chat,
                terminalId = entry.arguments?.getString("id"),
                onBack = { nav.popBackStack() },
                script = if (model.launch.terminalDemo) TERMINAL_DEMO else emptyList(),
            )
        }
        composable(
            Routes.SUBAGENT,
            arguments = listOf(
                navArgument("parent") { type = NavType.StringType },
                navArgument("doc") { type = NavType.StringType },
                navArgument("title") { type = NavType.StringType; defaultValue = "Subagent" },
                navArgument("running") { type = NavType.BoolType; defaultValue = false },
            ),
        ) { entry ->
            val args = entry.arguments ?: return@composable
            SubagentScreen(
                model,
                parentId = args.getString("parent") ?: return@composable,
                docId = args.getString("doc") ?: return@composable,
                title = args.getString("title") ?: "Subagent",
                running = args.getBoolean("running"),
                onBack = { nav.popBackStack() },
                onOpenSubagent = { parent, doc, title, running -> nav.navigate(Routes.subagent(parent, doc, title, running)) },
            )
        }
        composable(Routes.VOICE) {
            sh.zeron.android.voice.VoiceStageScreen(
                model.voice,
                onClose = { nav.popBackStack() },
                onOpenChat = { chatId ->
                    nav.popBackStack()
                    open(chatId)
                },
                wallpaper = model.wallpaper,
            )
        }
        composable(Routes.WELCOME, arguments = listOf(navArgument("step") { type = NavType.StringType; nullable = true })) { entry ->
            OnboardingScreen(model, entry.arguments?.getString("step")) { startSession ->
                nav.popBackStack()
                if (startSession) openRoute("new")
            }
        }
    }
    }
    if (!wide) {
        val current = nav.currentBackStackEntryAsState().value?.destination?.route
        SessionsDrawer(
            model,
            open = drawerOpen,
            searching = drawerSearching,
            onSearching = { drawerSearching = it },
            tabs = tabs,
            current = if (current == Routes.HOME) shownTab else null,
            onTab = ::showTab,
            onOpen = ::openFromDrawer,
            onNew = ::compose,
            onSettings = { openRoute("settings") },
            onArchived = {
                drawerOpen = false
                nav.navigate(Routes.ARCHIVED)
            },
            onOpenRoute = { route ->
                drawerOpen = false
                openRoute(route)
            },
            onClose = { drawerOpen = false },
            actions = {
                if (sh.zeron.android.voice.rememberVoiceVisible(model.voice)) {
                    sh.zeron.android.voice.VoiceHeaderButton(
                        model.voice,
                        onOpenStage = { nav.navigate(Routes.VOICE) { launchSingleTop = true } },
                        onOpenSettings = { nav.navigate(Routes.VOICE_SETTINGS) },
                        size = 40.dp,
                        container = Color.Transparent,
                    )
                }
            },
        )
    }
    shell.settings?.let { start ->
        SettingsDialog(model, start, onDismiss = { shell.settings = null }, openChat = { id ->
            shell.settings = null
            open(id)
        }, openRoute = { route ->
            shell.settings = null
            openRoute(route)
        })
    }
    if (workingOpen) WorkingSheet(workingRows, onDismiss = { workingOpen = false }) {
        workingOpen = false
        open(it)
    }
    if (needsYou) {
        NeedsYouSheet(
            model,
            excluding = needsYouExcluding,
            onDismiss = { needsYou = false },
            onOpenChat = { id ->
                needsYou = false
                open(id)
            },
        )
    }
    Toasts(model, nav, tabs = !wide)
    }
    }
}

private val TERMINAL_DEMO = listOf("git log --oneline -5", "cargo test -p zeron-veil")

private fun androidx.navigation.NavGraphBuilder.settingsGraph(
    nav: NavHostController,
    model: AppModel,
    openChat: (String) -> Unit,
    openRoute: (String) -> Unit,
    onClose: (() -> Unit)? = null,
) {
    fun route(route: String) {
        Routes.settingsPage(route)?.let { nav.navigate(it) } ?: openRoute(route)
    }
    fun back() {
        if (!nav.popBackStack()) onClose?.invoke()
    }
    composable(Routes.SETTINGS) {
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
            SettingsScreen(
                model,
                onArchived = { nav.navigate(Routes.ARCHIVED) },
                onOpenVoiceSettings = { nav.navigate(Routes.VOICE_SETTINGS) },
                onBack = ::back,
                onOpenProviders = { nav.navigate(Routes.providers(null)) },
                onOpenCloud = { nav.navigate(Routes.CLOUD) },
                onOpenBilling = { nav.navigate(Routes.BILLING) },
                onOpenRoute = ::route,
            )
        }
    }
    composable(Routes.HOST_PAGE, arguments = listOf(navArgument("page") { type = NavType.StringType }, navArgument("host") { type = NavType.StringType; nullable = true })) { entry ->
        HostPageScreen(model, entry.arguments?.getString("page") ?: "mac", entry.arguments?.getString("host"), onBack = ::back, onOpenRoute = ::route)
    }
    composable(Routes.APPEARANCE) {
        AppearanceScreen(model, onBack = ::back)
    }
    composable(Routes.WHATS_NEW) {
        sh.zeron.android.ui.help.WhatsNewScreen(model, onBack = ::back, onOpenRoute = ::route)
    }
    composable(Routes.DOCS) {
        sh.zeron.android.ui.help.DocsScreen(model, onBack = ::back, onOpenRoute = ::route)
    }
    composable(Routes.DOC, arguments = listOf(navArgument("id") { type = NavType.StringType })) { entry ->
        sh.zeron.android.ui.help.DocScreen(model, entry.arguments?.getString("id") ?: return@composable, onBack = ::back, onOpenRoute = ::route)
    }
    composable(Routes.ARCHIVED) {
        ArchivedScreen(model, onBack = ::back, onOpen = openChat)
    }
    composable(Routes.VOICE_SETTINGS) {
        sh.zeron.android.voice.VoiceSettingsScreen(model.voice, onBack = ::back)
    }
    composable(Routes.PROVIDERS, arguments = listOf(navArgument("target") { type = NavType.StringType; nullable = true })) { entry ->
        ProvidersScreen(
            model,
            entry.arguments?.getString("target"),
            onBack = ::back,
            onOpenAccounts = { target -> nav.navigate(Routes.accounts(target.encode(), signIn = false)) },
            onOpenCloud = { nav.navigate(Routes.CLOUD) },
        )
    }
    composable(Routes.CLOUD) {
        CloudSettingsScreen(
            model,
            onBack = ::back,
            onOpenBilling = { nav.navigate(Routes.BILLING) },
            onOpenAccounts = { target -> nav.navigate(Routes.accounts(target.encode(), signIn = false)) },
            onOpenRepoPicker = { nav.navigate(Routes.CLOUD_REPOS) },
        )
    }
    composable(Routes.BILLING) {
        BillingScreen(model, onBack = ::back)
    }
    composable(Routes.CLOUD_REPOS) {
        CloudRepoPickerScreen(model, onBack = ::back, onCreated = { back() })
    }
    composable(
        Routes.ACCOUNTS,
        arguments = listOf(navArgument("target") { type = NavType.StringType }, navArgument("signin") { type = NavType.BoolType; defaultValue = false }),
    ) { entry ->
        val target = entry.arguments?.getString("target")?.let { AccountsTarget.decode(it, model::deviceName) } ?: return@composable
        AgentAccountsScreen(model, target, signIn = entry.arguments?.getBoolean("signin") == true, onBack = ::back)
    }
}

@Composable
private fun SettingsDialog(model: AppModel, start: String, onDismiss: () -> Unit, openChat: (String) -> Unit, openRoute: (String) -> Unit) {
    androidx.compose.ui.window.Dialog(
        onDismissRequest = onDismiss,
        properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false),
    ) {
        val nav = rememberNavController()
        Surface(
            shape = androidx.compose.foundation.shape.RoundedCornerShape(28.dp),
            color = MaterialTheme.colorScheme.background,
            modifier = Modifier.fillMaxWidth(0.9f).widthIn(max = 720.dp).fillMaxHeight(0.92f),
        ) {
            NavHost(nav, startDestination = start) {
                settingsGraph(nav, model, openChat = openChat, openRoute = openRoute, onClose = onDismiss)
            }
        }
    }
}

@Composable
private fun androidx.compose.foundation.layout.BoxScope.Toasts(model: AppModel, nav: NavHostController, tabs: Boolean) {
    val host = remember { SnackbarHostState() }
    LaunchedEffect(Unit) {
        model.toasts.collect { toast ->
            host.currentSnackbarData?.dismiss()
            launch {
                val result = host.showSnackbar(toast.message, actionLabel = toast.action, withDismissAction = toast.action != null, duration = SnackbarDuration.Long)
                if (result == SnackbarResult.ActionPerformed) toast.run?.invoke()
            }
        }
    }
    val entry by nav.currentBackStackEntryAsState()
    val inset = when (entry?.destination?.route) {
        Routes.HOME -> if (tabs) 176.dp else 96.dp
        Routes.CHAT -> 96.dp
        Routes.TERMINAL, Routes.SUBAGENT -> 72.dp
        Routes.WELCOME -> 120.dp
        else -> 16.dp
    }
    SnackbarHost(host, Modifier.align(Alignment.BottomCenter).imePadding().navigationBarsPadding().padding(bottom = inset))
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class, androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun SessionsPage(
    model: AppModel,
    open: (String) -> Unit,
    selected: String?,
    onSettings: () -> Unit,
    onSearch: () -> Unit,
    onNew: () -> Unit,
    onArchived: () -> Unit,
    onVoice: () -> Unit,
    onVoiceSettings: () -> Unit,
    onOpenRoute: (String) -> Unit,
) {
    var fabExpanded by rememberSaveable { mutableStateOf(true) }
    val fabScroll = remember {
        object : androidx.compose.ui.input.nestedscroll.NestedScrollConnection {
            override fun onPreScroll(available: androidx.compose.ui.geometry.Offset, source: androidx.compose.ui.input.nestedscroll.NestedScrollSource): androidx.compose.ui.geometry.Offset {
                if (available.y < -4f) fabExpanded = false else if (available.y > 4f) fabExpanded = true
                return androidx.compose.ui.geometry.Offset.Zero
            }
        }
    }
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Box(Modifier.fillMaxSize().nestedScroll(fabScroll)) {
            SessionsScreen(
                model,
                onOpen = open,
                onArchived = onArchived,
                selected = selected,
                onSearch = onSearch,
                onSettings = onSettings,
                onOpenRoute = onOpenRoute,
                searchActions = {
                    if (sh.zeron.android.voice.rememberVoiceVisible(model.voice)) {
                        sh.zeron.android.voice.VoiceHeaderButton(
                            model.voice,
                            onOpenStage = onVoice,
                            onOpenSettings = onVoiceSettings,
                            size = 40.dp,
                            container = Color.Transparent,
                        )
                    }
                },
            )
        }
        ExtendedFloatingActionButton(
            text = { Text("New session") },
            icon = { ZIcon(ZIcons.NewSession, null, Modifier.size(24.dp)) },
            onClick = onNew,
            expanded = fabExpanded,
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .navigationBarsPadding()
                .padding(16.dp),
        )
    }
}

@Composable
fun StubPage(title: String, onBack: (() -> Unit)?) {
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).statusBarsPadding()) {
        if (onBack != null) {
            Row(Modifier.padding(start = 12.dp, top = 8.dp)) { TonalCircleButton(ZIcons.Back, "Back", onClick = onBack) }
        }
        ScreenHeader(title, "Not built yet")
    }
}

/** A long-press label for an icon-only control. */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun Tip(text: String, content: @Composable () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Above),
        tooltip = { PlainTooltip { Text(text) } },
        state = rememberTooltipState(),
        content = content,
    )
}
