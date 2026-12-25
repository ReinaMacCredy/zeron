package sh.zeron.android.ui

import android.content.Intent
import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.animation.animateColorAsState
import sh.zeron.android.design.ZIcon
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import sh.zeron.android.design.ZIcons
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.ImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.foundation.background
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import sh.zeron.android.core.AppModel
import sh.zeron.android.design.Geist
import sh.zeron.android.design.GeistMono
import sh.zeron.android.transcript.Transcript
import sh.zeron.android.transcript.TranscriptActions
import sh.zeron.android.transcript.TranscriptState
import sh.zeron.android.ui.session.runPicture
import uniffi.zeron_core.ComposerState
import uniffi.zeron_core.ConnectivityState
import uniffi.zeron_core.SendState
import uniffi.zeron_core.SessionHandle
import uniffi.zeron_core.TranscriptLoad

private data class TextSheet(val title: String, val text: String, val mono: Boolean, val path: String? = null)

private data class FindingsRequest(val taskId: String?)


private data class ConfigRequest(val tab: uniffi.zeron_core.ConfigTab = uniffi.zeron_core.ConfigTab.CONFIG, val query: String = "")

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun SessionScreen(
    model: AppModel,
    chatId: String,
    onBack: () -> Unit,
    onOpenVoice: () -> Unit = {},
    onVoiceSettings: () -> Unit = {},
    onOpenSideChat: (String) -> Unit = {},
    onOpenChat: (String) -> Unit = {},
    onOpenTerminal: (chatId: String, terminalId: String?) -> Unit = { _, _ -> },
    onOpenSubagent: (parentId: String, docId: String, title: String, running: Boolean) -> Unit = { _, _, _, _ -> },
    openCompanion: String? = null,
    sendOnOpen: String? = null,
    onOpenAccounts: (AccountsTarget, signIn: Boolean) -> Unit = { _, _ -> },
    onOpenBilling: () -> Unit = {},
    onShowCompanions: ((CompanionSection?) -> Unit)? = null,
    onNeedsYou: () -> Unit = {},
    onOpenRoute: (String) -> Unit = {},
    drawerButton: (@Composable () -> Unit)? = null,
    titleOverride: (@Composable (openMenu: () -> Unit) -> Unit)? = null,
) {
    val client by model.client.collectAsState()
    val core = client ?: return
    var opened by remember(chatId) { mutableStateOf(core.session(chatId)) }
    val handle: SessionHandle = opened ?: run {
        var slow by remember(chatId) { mutableStateOf(false) }
        LaunchedEffect(chatId) {
            launch {
                delay(300)
                slow = true
            }
            opened = withContext(Dispatchers.IO) { runCatching { core.openSession(chatId) }.getOrNull() }
            if (opened == null) {
                model.toast("Couldn't open session. Try again.")
                onBack()
            }
        }
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { if (slow) LoadingIndicator() }
        return
    }
    val transcript = remember(chatId) { TranscriptState() }
    val extras = remember(chatId) { sh.zeron.android.core.SessionExtras(model, core, handle, chatId) }
    DisposableEffect(chatId) { onDispose { extras.close() } }
    val density = LocalDensity.current.density
    DisposableEffect(chatId) {
        transcript.hideRuns(model.hiddenRuns.contains(chatId))
        transcript.engine.attach(core, chatId)
        model.row(chatId)?.deviceId?.let { transcript.setVisualSource(core, it, maxOf(2f, density)) }
        handle.setViewAttached(true)
        model.markSeen(chatId)
        model.openChats.add(chatId)
        onDispose {
            model.openChats.remove(chatId)
            handle.setViewAttached(false)
            transcript.close()
            model.markSeen(chatId)
            val unused = runCatching { handle.transcriptStatus().let { it.entryCount == 0u && it.pendingCount == 0u } && handle.composer().queue.isEmpty() }.getOrDefault(false)
            if (model.isFreshSideChat(chatId) && unused && model.drafts.load(chatId).isEmpty() && model.row(chatId)?.preview == null) {
                model.forgetFreshSideChat(chatId)
                model.delete(chatId)
            }
        }
    }

    var composer by remember(chatId) { mutableStateOf(handle.composer()) }
    val workspace by model.workspace.collectAsState()
    val connectivity by model.connectivity.collectAsState()
    LaunchedEffect(chatId) {
        composer = handle.composer()
        model.sessionEvents.collect { if (it == chatId) composer = handle.composer() }
    }
    LaunchedEffect(chatId) { model.workspace.collect { runCatching { transcript.engine.workspaceChanged() } } }
    LaunchedEffect(chatId) {
        val text = sendOnOpen ?: return@LaunchedEffect
        runCatching { handle.send(uniffi.zeron_core.SendRequest(text, emptyList(), null, uniffi.zeron_core.BusyPolicy.QUEUE)) }
        model.noteDeliveryActivity()
    }
    LaunchedEffect(composer.transferProgress) { transcript.uploadProgress = composer.transferProgress }
    val row = remember(workspace, chatId) { model.row(chatId) }

    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var sheet by remember { mutableStateOf<TextSheet?>(null) }
    var opening by rememberSaveable { mutableStateOf<OpenFile?>(null) }
    var claudeConfig by remember(chatId) { mutableStateOf<ConfigRequest?>(null) }
    var reviewOptions by remember(chatId) { mutableStateOf(false) }
    var findings by remember(chatId) { mutableStateOf<FindingsRequest?>(null) }
    var changes by remember(chatId) { mutableStateOf<String?>(null) }
    var info by remember(chatId) { mutableStateOf(false) }
    var projectActions by remember(chatId) { mutableStateOf(false) }
    var limitFor by remember(chatId) { mutableStateOf<String?>(null) }
    var openRun by remember(chatId) { mutableStateOf<String?>(null) }
    fun stopRun() = extras.launch("Couldn't reach the host. Try again.") { handle.stopControl() }
    fun openSkill(name: String, path: String?) = scope.launch {
        try {
            val file = handle.skillFile(name, path)
            sheet = TextSheet(name, file.text, true, file.path)
        } catch (e: Exception) {
            model.toast(sh.zeron.android.core.SessionExtras.failure(e, "Couldn't open $name's SKILL.md. Try again."))
        }
    }
    var branchOffer by remember(chatId) { mutableStateOf<uniffi.zeron_core.BranchOffer?>(null) }
    var handoff by remember(chatId) { mutableStateOf(false) }
    var limitActions by remember(chatId) { mutableStateOf(false) }
    var compactOffer by remember(chatId) { mutableStateOf(false) }
    val clipboard = LocalClipboardManager.current
    val quotes = remember(chatId) { kotlinx.coroutines.flow.MutableSharedFlow<String>(extraBufferCapacity = 4) }
    // The composer's draft outlives the panel that replaces it while the agent asks.
    val draft = remember(chatId) { ComposerModel(model.drafts.load(chatId)) }
    fun performCard(action: uniffi.zeron_core.CardAction) {
        when (action) {
            is uniffi.zeron_core.CardAction.Consent -> runCatching { handle.answerConsent(action.requestId, action.questionId, action.answer) }
            uniffi.zeron_core.CardAction.EnableComputer -> {
                draft.setText(uniffi.zeron_core.computerUseEnablingDraft(draft.text))
                model.drafts.save(chatId, draft.text)
            }
            uniffi.zeron_core.CardAction.OpenClaudeConfig -> claudeConfig = ConfigRequest()
            uniffi.zeron_core.CardAction.OpenClaudeStatus -> claudeConfig = ConfigRequest(tab = uniffi.zeron_core.ConfigTab.STATUS)
            uniffi.zeron_core.CardAction.OpenClaudePermissions -> claudeConfig = ConfigRequest(query = "permission")
            uniffi.zeron_core.CardAction.OpenUsage -> onOpenRoute(usageRoute(handle))
            uniffi.zeron_core.CardAction.OpenSettings -> onOpenRoute("settings")
            uniffi.zeron_core.CardAction.OpenDocs -> onOpenRoute("docs")
            uniffi.zeron_core.CardAction.Compact -> extras.compact()
            is uniffi.zeron_core.CardAction.PickModel -> extras.applyChip(uniffi.zeron_core.ChipWrite(action.id, action.label, null, null))
            is uniffi.zeron_core.CardAction.CopyText -> clipboard.setText(AnnotatedString(action.text))
            is uniffi.zeron_core.CardAction.RetryCard -> extras.launch("Couldn't run that command. Try again.") { core.retryClaudeCard(chatId, action.messageId, action.command) }
            uniffi.zeron_core.CardAction.OpenClaudeHooks -> scope.launch {
                try {
                    val file = core.claudeSettingsFile(chatId)
                    sheet = TextSheet(file.path.substringAfterLast('/'), file.text, true, file.path)
                } catch (e: Exception) {
                    model.toast(sh.zeron.android.core.SessionExtras.failure(e, "Couldn't open Claude Code's settings.json. Try again."))
                }
            }
            uniffi.zeron_core.CardAction.ExportChat -> exportChat(context, handle) { model.toast(it) }
        }
    }
    val actions = remember(chatId) {
        val fit = screenFit(context)
        suspend fun load(ref: String, show: (ImageBitmap) -> Unit) {
            val load = core.openAttachment(handle.composer().host.deviceId, ref, false, fit)
            while (true) decodePicture(load.next() ?: break)?.let(show)
        }
        val open: (String) -> Unit = { ref -> opening = OpenFile(ref.substringAfterLast('/'), ref, handle.composer().host.deviceId) }
        TranscriptActions(
            openUrl = { url ->
                val uri = Uri.parse(url)
                when (uri.scheme) {
                    // An image chip opens its upload full size, as its thumbnail did.
                    "zeron-preview" -> uri.getQueryParameter("ref")?.let(open)
                    "zeron-chat" -> uri.getQueryParameter("id")?.takeIf { it != chatId }?.let(onOpenChat)
                    "zeron-agent" -> uri.getQueryParameter("doc")?.let { doc -> onOpenSubagent(chatId, doc, uri.getQueryParameter("title").orEmpty(), uri.getQueryParameter("running") == "1") }
                    "zeron-limit" -> uri.getQueryParameter("chat")?.let { limitFor = it }
                    "zeron-skill" -> uri.getQueryParameter("name")?.let { name -> openSkill(name, uri.getQueryParameter("path")) }
                    "zeron-blob" -> uri.getQueryParameter("ref")?.let { runCatching { transcript.engine.fetchBlob(it) } }
                    "zeron-file-card" -> {
                        opening = OpenFile(uri.getQueryParameter("name").orEmpty(), uri.getQueryParameter("path").orEmpty())
                    }
                    else -> {
                        val pr = uniffi.zeron_core.pullRequestLink(url)
                        when {
                            pr != null -> onOpenRoute("pr:${pr.url}")
                            uri.scheme == "http" || uri.scheme == "https" -> CustomTabsIntent.Builder().build().launchUrl(context, uri)
                            else -> runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, uri)) }
                        }
                    }
                }
            },
            loadImage = ::load,
            showText = { title, text, mono -> sheet = TextSheet(title, text, mono) },
            openImage = open,
            openSubagent = { doc, title, running -> onOpenSubagent(chatId, doc, title, running) },
            act = { action -> if (action == "sign-in") signInTarget(model, chatId)?.let { onOpenAccounts(it, true) } },
            loadHtml = { device, path -> core.openAttachment(device.ifEmpty { extras.hostDevice }, path, false, null) },
            card = { action -> performCard(action) },
            runPicture = { turn, seq -> handle.runPicture(turn, seq) },
            openRun = { turn -> openRun = turn },
            hideRuns = { hidden -> model.hiddenRuns.set(chatId, hidden) },
            stopRun = { stopRun() },
            quote = { text -> quotes.tryEmit(text) },
            branchBlocked = { rewind -> runCatching { handle.branchBlocked(rewind) }.getOrNull() },
            branch = { branchOffer = it },
        )
    }
    fun append(text: String) {
        val current = draft.text
        draft.setText(if (current.isEmpty()) text else current + (if (current.endsWith("\n")) "" else "\n") + text)
        model.drafts.save(chatId, draft.text)
    }
    // A message the host took and lost may have run there, so it comes back to the composer
    // and only the person sends it again. The rest go out again by themselves.
    var takingBack by remember(chatId) { mutableStateOf(false) }
    fun retry() {
        val lost = handle.composer().pendingSends.filter { it.lost }
        if (lost.isEmpty()) {
            runCatching { handle.retryDelivery() }
            return
        }
        if (takingBack) return
        takingBack = true
        scope.launch {
            try {
                for (send in lost) {
                    val files = try {
                        send.images.map { it to core.readAttachment(handle.composer().host.deviceId, it) }
                    } catch (e: uniffi.zeron_core.CoreException) {
                        return@launch model.toast("Couldn't get this message's files back. Try again when the host is online.")
                    }
                    if (handle.composer().queue.any { (it.gate as? uniffi.zeron_core.QueueGate.Editing)?.mine == true }) return@launch
                    if (draft.staged + files.size > Staging.MAX_IMAGES) return@launch model.toast("This message's files don't fit next to the ones in your draft.")
                    if (!handle.removeSend(send.messageId)) continue
                    if (send.visibleText.isNotEmpty()) append(send.visibleText)
                    files.forEach { (path, bytes) -> draft.addReturned(path.substringAfterLast('/'), bytes) }
                }
                runCatching { handle.retryDelivery() }
            } finally {
                takingBack = false
            }
        }
    }
    // Text handed to this chat (a terminal's output) lands after what's typed.
    DisposableEffect(chatId) {
        model.composerSinks[chatId] = ::append
        onDispose { model.composerSinks.remove(chatId) }
    }

    val parentId = row?.parentChatId
    val openPicker = remember(chatId) { openCompanion == "model-picker" }
    val isCloud = row?.isCloud == true
    val cloudOutOfCredits = isCloud && model.cloud.outOfCredits
    var nudges by remember { mutableIntStateOf(0) }
    LaunchedEffect(isCloud) { if (isCloud && model.cloud.info == null) model.cloud.refresh() }
    val companions by rememberCompanions(model, chatId)
    var companionsSheet by remember { mutableStateOf<CompanionSection?>(null) }
    var showCompanions by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf(false) }
    val view = androidx.compose.ui.platform.LocalView.current
    fun newSideChat() {
        val id = model.newThread(chatId) ?: return model.toast("Couldn't start a thread")
        onOpenSideChat(id)
    }
    fun openThread(prompt: String?) {
        val id = model.openThread(chatId, prompt) ?: return model.toast("Couldn't start a thread")
        onOpenSideChat(id)
    }
    fun fork() {
        model.toast("Forking…")
        scope.launch {
            try {
                val id = model.forkSideChat(chatId)
                view.performHapticFeedback(android.view.HapticFeedbackConstants.CONFIRM)
                onOpenSideChat(id)
            } catch (e: Exception) {
                model.toast(forkError(e))
            }
        }
    }
    fun openTerminal() = onOpenTerminal(chatId, model.terminals.tabs(chatId).firstOrNull { it.isLive }?.ref?.id)
    fun openActivity() {
        onShowCompanions?.invoke(null) ?: run {
            companionsSheet = null
            showCompanions = true
        }
    }
    LaunchedEffect(chatId) {
        val which = openCompanion ?: return@LaunchedEffect
        delay(800)
        when {
            which == "companions" || which == "agents" || which == "agents-sheet" -> openActivity()
            which == "terminal" -> onOpenTerminal(chatId, null)
            which == "config" -> claudeConfig = ConfigRequest()
            which == "review" -> reviewOptions = true
            which == "findings" -> findings = FindingsRequest(null)
            which == "changes" -> changes = "Changes"
            which == "info" -> info = true
            which == "actions" -> projectActions = true
            which == "limit" -> limitFor = chatId
            which == "sidechat" -> openThread(null)
            which.startsWith("side-chat:") -> onOpenSideChat(which.removePrefix("side-chat:"))
            which.startsWith("subagent:") -> {
                val tool = which.removePrefix("subagent:")
                model.sessionSubagents(chatId).firstOrNull { it.id == tool || it.docId?.endsWith(tool) == true }?.let { a ->
                    a.chatId?.let(onOpenSideChat) ?: a.docId?.let { onOpenSubagent(chatId, it, a.title, a.state == uniffi.zeron_core.SubagentState.RUNNING) }
                }
            }
        }
    }

    val parentTitle = remember(workspace, parentId) { parentId?.let { model.row(it)?.title } }
    val headerTitle = if (parentId != null) row?.takeIf { it.hasTitle }?.title ?: childHeading(row) else composer.title
    var overflow by remember { mutableStateOf(false) }
    val roster = sh.zeron.android.ui.session.rememberRoster(model, chatId, handle, ticking = false)
    val activity by remember(chatId, roster) {
        derivedStateOf {
            val runs = roster.value?.agents.orEmpty()
            sh.zeron.android.ui.session.ActivitySummary(
                asks = companions.asking,
                working = runs.count { it.state == uniffi.zeron_core.AgentRunState.WORKING && !it.delegated } + companions.workingThreads,
                shells = roster.value?.shells?.size ?: 0,
                terminals = companions.terminals.size,
                threads = companions.yours,
                review = composer.review?.let { it.busy || it.action == uniffi.zeron_core.ReviewChipAction.OPEN_FINDINGS } == true,
            )
        }
    }
    var shownActivity by remember(chatId) { mutableStateOf(activity) }
    if (!activity.isEmpty) shownActivity = activity
    var queueOpen by remember(chatId) { mutableStateOf(false) }
    LaunchedEffect(composer.queue.isEmpty()) { if (composer.queue.isEmpty()) queueOpen = false }

    val scrolled by remember { derivedStateOf { transcript.offset > 1f } }
    val headerColor by animateColorAsState(
        if (scrolled) MaterialTheme.colorScheme.surfaceContainerHigh else MaterialTheme.colorScheme.background,
        MaterialTheme.motionScheme.defaultEffectsSpec(),
        label = "header",
    )
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
        Surface(color = headerColor) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (drawerButton != null && parentId == null) {
                    drawerButton()
                } else {
                    TonalCircleButton(ZIcons.Back, "Back", onClick = onBack, size = 44.dp, container = MaterialTheme.colorScheme.surfaceContainerHighest)
                }
                Box(Modifier.weight(1f).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
                    if (titleOverride != null) {
                        titleOverride { overflow = true }
                    } else {
                        TitlePill(row?.harness ?: "claude-code", headerTitle, onClick = { overflow = true }) {
                            TitleLine(row, parentTitle?.let { lead -> listOfNotNull(lead, row?.deviceName ?: composer.host.name).joinToString(" \u00B7 ") }, composer.host.name)
                        }
                    }
                    if (overflow) {
                        val compactBlocked = composer.compactBlocked
                        sh.zeron.android.ui.session.SessionMenu(
                            true,
                            { overflow = false },
                            listOf(
                                listOf(
                                    sh.zeron.android.ui.session.SessionMenuItem("New thread from this chat", ZIcons.SideChats) { newSideChat() },
                                    sh.zeron.android.ui.session.SessionMenuItem("Fork this chat", ZIcons.Fork) { fork() },
                                ),
                                listOfNotNull(
                                    row?.let { r -> sh.zeron.android.ui.session.SessionMenuItem(if (r.pinned) "Unpin" else "Pin", ZIcons.Pin) { model.setPinned(chatId, !r.pinned) } },
                                    sh.zeron.android.ui.session.SessionMenuItem("Session Info", ZIcons.Info) { info = true },
                                    sh.zeron.android.ui.session.SessionMenuItem("Terminal", ZIcons.Terminal) { openTerminal() },
                                    sh.zeron.android.ui.session.SessionMenuItem("Project Actions", ZIcons.Command) { projectActions = true },
                                    row?.pullRequest?.let { pr ->
                                        sh.zeron.android.ui.session.SessionMenuItem("Open Pull Request #${pr.number}", ZIcons.PullRequest) { CustomTabsIntent.Builder().build().launchUrl(context, Uri.parse(pr.url)) }
                                    },
                                    row?.pullRequest?.let { pr ->
                                        sh.zeron.android.ui.session.SessionMenuItem("Copy Pull Request Link", ZIcons.Copy) { clipboard.setText(AnnotatedString(pr.url)) }
                                    },
                                    sh.zeron.android.ui.session.SessionMenuItem("Copy Transcript", ZIcons.Copy) { transcript.frame?.let { clipboard.setText(AnnotatedString(it.plainText())) } },
                                    sh.zeron.android.ui.session.SessionMenuItem("Activity", ZIcons.Companions, subtitle = activity.line.ifEmpty { null }) { openActivity() },
                                    composer.review?.let { r -> sh.zeron.android.ui.session.SessionMenuItem(r.menuLabel, ZIcons.Check) { reviewOptions = true } },
                                    remember { runCatching { handle.handoffBlocked() }.getOrDefault(true) }.let { blocked ->
                                        sh.zeron.android.ui.session.SessionMenuItem(uniffi.zeron_core.handoffLabels().title, ZIcons.ArrowRight, enabled = !blocked) { handoff = true }
                                    },
                                    sh.zeron.android.ui.session.SessionMenuItem("Compact Context", ZIcons.Collapse, subtitle = compactBlocked, enabled = compactBlocked == null) { extras.compact() },
                                    row?.let {
                                        sh.zeron.android.ui.session.SessionMenuItem("Archive", ZIcons.Archive) {
                                            model.archive(chatId)
                                            onBack()
                                        }
                                    },
                                ),
                                listOfNotNull(row?.let { sh.zeron.android.ui.session.SessionMenuItem("Delete", ZIcons.Delete, destructive = true) { confirmDelete = true } }),
                            ),
                        )
                    }
                }
                if (sh.zeron.android.voice.rememberVoiceVisible(model.voice)) {
                    sh.zeron.android.voice.VoiceHeaderButton(model.voice, onOpenStage = onOpenVoice, onOpenSettings = onVoiceSettings, size = 44.dp)
                    androidx.compose.foundation.layout.Spacer(Modifier.size(8.dp))
                }
                androidx.compose.material3.BadgedBox(
                    badge = {
                        if (activity.asks > 0) {
                            androidx.compose.material3.Badge(containerColor = warningColor(), contentColor = MaterialTheme.colorScheme.surface) { Text("${activity.asks}") }
                        } else if (activity.working > 0) {
                            androidx.compose.material3.Badge(containerColor = MaterialTheme.colorScheme.primary) { Text("${activity.working}") }
                        }
                    },
                ) {
                    TonalCircleButton(ZIcons.Companions, "Activity", onClick = ::openActivity, size = 44.dp, container = MaterialTheme.colorScheme.surfaceContainerHighest)
                }
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            val density = LocalDensity.current
            var stack by remember { mutableStateOf(0.dp) }
            LaunchedEffect(stack) { transcript.bottomInset = stack.value + 12f }
            sh.zeron.android.design.ChatBackground(model, chatId, Modifier.matchParentSize())
            Transcript(transcript, actions, Modifier.fillMaxSize())
            // Why a transcript with nothing in it has nothing in it.
            androidx.compose.animation.Crossfade(
                EmptyNotice.of(composer.transcriptLoad),
                Modifier.align(Alignment.Center).padding(bottom = stack),
                MaterialTheme.motionScheme.defaultEffectsSpec(),
                label = "empty notice",
            ) { notice -> notice?.let { EmptyTranscriptNotice(it) } }
            val page = MaterialTheme.colorScheme.background
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .height(stack + FADE)
                    .background(Brush.verticalGradient(0f to page.copy(alpha = 0f), FADE / (stack + FADE) to page.copy(alpha = 0.94f), 1f to page)),
            )
            val showJump by remember { derivedStateOf { !transcript.following && transcript.distanceFromBottom > 400f } }
            androidx.compose.animation.AnimatedVisibility(
                showJump,
                enter = fadeIn() + scaleIn(),
                exit = fadeOut() + scaleOut(),
                modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = stack + 12.dp),
            ) {
                SmallFloatingActionButton(
                    onClick = { transcript.scrollToBottom() },
                    shape = CircleShape,
                    containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurface,
                ) { ZIcon(ZIcons.ArrowDown, "Jump to latest", Modifier.size(22.dp)) }
            }
            Column(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .onSizeChanged { stack = with(density) { it.height.toDp() } }
                    .imePadding()
                    .navigationBarsPadding(),
            ) {
                if (cloudOutOfCredits) {
                    CloudCreditsNotice(nudges, onAddCredits = onOpenBilling)
                } else {
                    Banner(
                        composer,
                        connectivity?.state,
                        onRetry = ::retry,
                        onDiscard = { handle.composer().pendingSends.forEach { runCatching { handle.removeSend(it.messageId) } } },
                        cloud = if (isCloud) model.cloud else null,
                        chatId = chatId,
                        deviceId = row?.deviceId,
                        compactNotice = extras.compactNotice,
                        onNotice = { extras.compactNotice = null },
                        onLimit = { limitActions = true },
                        onOffer = { compactOffer = true },
                    )
                }
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    AnimatedVisibility(!activity.isEmpty, enter = fadeIn() + scaleIn(initialScale = 0.92f), exit = fadeOut() + scaleOut(targetScale = 0.92f)) {
                        Box(Modifier.padding(vertical = 4.dp)) { sh.zeron.android.ui.session.ActivityPill(shownActivity, onClick = ::openActivity) }
                    }
                    val queued = composer.queue.size
                    AnimatedVisibility(queued > 0, enter = fadeIn() + scaleIn(initialScale = 0.92f), exit = fadeOut() + scaleOut(targetScale = 0.92f)) {
                        Box(Modifier.padding(vertical = 4.dp)) { sh.zeron.android.ui.session.QueuePill(maxOf(queued, 1), queueOpen) { queueOpen = !queueOpen } }
                    }
                    if (drawerButton == null) NeedsYouPill(model, chatId, onClick = onNeedsYou)
                }
                row?.moveBanner?.let { banner ->
                    MoveNotice(
                        banner,
                        onOpen = row.moveChatId?.let { id -> { onOpenChat(id) } },
                        onCancel = { extras.launch("Couldn't reach the host. Try again.") { core.cancelMove(chatId) } },
                    )
                }
                val input = composer.openInput
                if (input != null) {
                    QuestionPanel(input) { answers -> runCatching { handle.respondInput(input.requestId, answers) } }
                } else {
                    Composer(
                        model, core, handle, composer, row, transcript, draft,
                        openModelPicker = openPicker,
                        beforeSend = {
                            // Out of credits, a Cloud send can't wake its machine: say so instead of a send that never lands.
                            if (cloudOutOfCredits) nudges++ else extras.compactNotice = null
                            !cloudOutOfCredits
                        },
                        onOpenClaudeConfig = { claudeConfig = ConfigRequest() },
                        onNeedsYou = onNeedsYou,
                        onOpenRoute = onOpenRoute,
                        onCompact = { extras.compact(it) },
                        onThread = { openThread(it) },
                        onOpenFindings = { findings = FindingsRequest(null) },
                        onOpenChanges = { changes = it },
                        quotes = quotes,
                        queueOpen = queueOpen,
                        reviewChip = drawerButton == null,
                    )
                }
            }
        }
    }

    opening?.let { file ->
        val load = remember(file) {
            val fit = screenFit(context)
            file.device?.let { core.openAttachment(it, file.path, true, fit) } ?: core.openChatFile(chatId, file.path, fit)
        }
        OpenFileViewer(file, load, actions.openUrl) { opening = null }
    }

    claudeConfig?.let { c -> sh.zeron.android.ui.session.ClaudeConfigSheet(model, chatId, extras, c.tab, c.query, onOpenUsage = { onOpenRoute(usageRoute(handle)) }) { claudeConfig = null } }
    sh.zeron.android.ui.session.SwitchPromptDialog(extras)
    branchOffer?.let { offer ->
        sh.zeron.android.ui.session.BranchDialog(offer, onDismiss = { branchOffer = null }, onConfirm = {
            scope.launch {
                try {
                    if (offer.rewind) {
                        draft.setText(handle.rewindTo(offer.entryId))
                        model.drafts.save(chatId, draft.text)
                    } else {
                        onOpenChat(handle.forkFrom(offer.entryId))
                    }
                } catch (e: Exception) {
                    model.toast((e as? uniffi.zeron_core.CoreException.HostException)?.reason ?: if (offer.rewind) "Couldn't rewind. Try again." else "Couldn't fork. Try again.")
                }
            }
        })
    }
    openRun?.let { turn ->
        // Read again as the transcript repaints: the run may have gone on.
        val run = remember(turn, transcript.frame) { handle.controlRun(turn) }
        if (run != null) {
            sh.zeron.android.ui.session.ControlRunView(run, picture = { seq -> handle.runPicture(turn, seq) }, onStop = { stopRun() }) { openRun = null }
        }
    }
    if (handoff) sh.zeron.android.ui.session.HandoffSheet(extras, onOpenChat = onOpenChat) { handoff = false }
    if (limitActions) {
        composer.limitPill?.let { limit ->
            sh.zeron.android.ui.session.LimitActionsSheet(
                limit,
                onSwitch = { extras.launch("Couldn't reach the host. Try again.") { core.resolveLimitOffer(chatId, "switch") } },
                onToggleResume = { extras.launch("Couldn't reach the host. Try again.") { core.setLimitResume(chatId, !limit.auto) } },
                onDismiss = { limitActions = false },
            )
        } ?: run { limitActions = false }
    }
    if (compactOffer) {
        composer.resumeCompaction?.let { offer ->
            sh.zeron.android.ui.session.CompactOfferDialog(offer.title, offer.body, onCompact = { extras.compact() }, onKeep = { runCatching { handle.keepFullHistory() } }, onDismiss = { compactOffer = false })
        } ?: run { compactOffer = false }
    }
    if (reviewOptions) sh.zeron.android.ui.review.ReviewOptionsSheet(extras) { reviewOptions = false }
    findings?.let { f -> sh.zeron.android.ui.review.ReviewFindingsSheet(extras, f.taskId) { findings = null } }
    changes?.let { t -> sh.zeron.android.ui.review.ChangesSheet(extras, t) { changes = null } }
    if (info) {
        sh.zeron.android.ui.session.SessionInfoSheet(
            extras,
            sources = remember(transcript.frame) { transcript.frame?.sources().orEmpty() },
            onOpenChanges = { changes = it },
            onOpenImage = actions.openImage,
        ) { info = false }
    }
    if (projectActions) sh.zeron.android.ui.session.ProjectActionsSheet(extras) { projectActions = false }
    limitFor?.let { id -> sh.zeron.android.ui.session.LimitCardSheet(extras, id, onOpenChat = { if (it != chatId) onOpenChat(it) }) { limitFor = null } }
    if (showCompanions) {
        CompanionsSheet(
            model,
            chatId,
            title = "Activity",
            initialSection = companionsSheet,
            onDismiss = {
                showCompanions = false
                companionsSheet = null
            },
            onOpenSubagent = { a -> a.docId?.let { onOpenSubagent(chatId, it, a.title, a.state == uniffi.zeron_core.SubagentState.RUNNING) } },
            onOpenSideChat = onOpenSideChat,
            onOpenTerminal = { tab -> onOpenTerminal(chatId, tab?.ref?.id) },
            review = composer.review,
            onReview = {
                when (composer.review?.action) {
                    uniffi.zeron_core.ReviewChipAction.OPEN_FINDINGS -> findings = FindingsRequest(null)
                    uniffi.zeron_core.ReviewChipAction.START -> extras.launch("Couldn't reach the review. Try again.") { handle.startReview() }
                    else -> Unit
                }
            },
            onStopReview = { extras.launch("Couldn't reach the review. Try again.") { handle.stopReview() } },
        )
    }

    if (confirmDelete) {
        val name = row?.takeIf { it.hasTitle }?.title ?: "New session"
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { confirmDelete = false },
            icon = { ZIcon(ZIcons.Delete, null) },
            title = { Text("Delete session?") },
            text = {
                Text(
                    if (row?.isCloud == true) "\u201C$name\u201D and its Cloud machine will be permanently deleted, with anything not pushed from it. This can\u2019t be undone."
                    else "\u201C$name\u201D will be permanently deleted. This can\u2019t be undone.",
                )
            },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = {
                    confirmDelete = false
                    model.delete(chatId)
                    onBack()
                }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
            },
            dismissButton = { androidx.compose.material3.TextButton(onClick = { confirmDelete = false }) { Text("Cancel") } },
        )
    }

    sheet?.takeIf { it.path != null }?.let { s ->
        FileViewer(s.title, s.path.orEmpty(), s.text, openUrl = actions.openUrl, onDismiss = { sheet = null })
    }
    sheet?.takeIf { it.path == null }?.let { s ->
        ModalBottomSheet(onDismissRequest = { sheet = null }) {
            Text(s.title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(horizontal = 24.dp))
            SelectionContainer {
                Text(
                    s.text,
                    fontFamily = if (s.mono) GeistMono else Geist,
                    style = if (s.mono) MaterialTheme.typography.bodySmall else MaterialTheme.typography.bodyLarge,
                    modifier = Modifier
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState())
                        .padding(24.dp),
                )
            }
        }
    }
}

@Composable
private fun TitlePill(harness: String, title: String, onClick: () -> Unit, line: @Composable () -> Unit) {
    Surface(
        onClick = onClick,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.heightIn(min = 44.dp),
    ) {
        Row(Modifier.padding(start = 12.dp, end = 16.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            sh.zeron.android.design.HarnessMark(harness, 18.dp)
            androidx.compose.foundation.layout.Spacer(Modifier.size(8.dp))
            Column {
                Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleSmall.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold))
                line()
            }
        }
    }
}

@Composable
private fun TitleLine(row: uniffi.zeron_core.SessionRow?, lead: String?, host: String?) {
    val muted = MaterialTheme.colorScheme.onSurfaceVariant
    val style = MaterialTheme.typography.labelMedium
    if (lead != null) return Text("\u21B3 $lead", style = style, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
    val pr = row?.pullRequest
    val place = listOfNotNull(row?.project?.name ?: host, if (pr == null) row?.branch?.takeIf { it.isNotEmpty() } else null).joinToString(" \u00B7 ")
    Row(verticalAlignment = Alignment.CenterVertically) {
        if (place.isNotEmpty()) Text(place, style = style, color = muted, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        if (pr != null) {
            val tone = when (pr.state) {
                uniffi.zeron_core.PullRequestState.OPEN -> successColor()
                uniffi.zeron_core.PullRequestState.MERGED -> MaterialTheme.colorScheme.primary
                uniffi.zeron_core.PullRequestState.CLOSED -> MaterialTheme.colorScheme.error
            }
            if (place.isNotEmpty()) Text(" \u00B7 ", style = style, color = muted)
            ZIcon(ZIcons.PullRequest, null, Modifier.size(12.dp), tint = tone)
            Text("${pr.number}", style = style, color = tone, maxLines = 1)
        }
    }
}

private fun usageRoute(handle: SessionHandle): String =
    runCatching { handle.composer().host.name }.getOrNull()?.let { "page:usage@$it" } ?: "page:usage"

private fun exportChat(context: android.content.Context, handle: SessionHandle, fail: (String) -> Unit) {
    val export = runCatching { handle.exportMarkdown() }.getOrNull() ?: return
    val uri = runCatching {
        val dir = java.io.File(context.cacheDir, "shared").apply { mkdirs() }
        val file = java.io.File(dir, export.fileName)
        file.writeText(export.markdown)
        androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.files", file)
    }.getOrElse { return fail("Couldn't export the chat. Try again.") }
    val send = Intent(Intent.ACTION_SEND).apply {
        type = "text/markdown"
        putExtra(Intent.EXTRA_STREAM, uri)
        putExtra(Intent.EXTRA_SUBJECT, export.fileName)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, null))
}

/** A child chat's heading: a subagent when its parent's agent delegated to it, else the person's thread. */
internal fun childHeading(row: uniffi.zeron_core.SessionRow?): String = if (row?.delegated == true) "Subagent" else "Thread"

private val FADE = 44.dp

@Composable
private fun Banner(
    c: ComposerState,
    connectivity: ConnectivityState?,
    onRetry: () -> Unit,
    onDiscard: () -> Unit,
    cloud: sh.zeron.android.core.CloudStore? = null,
    chatId: String = "",
    deviceId: String? = null,
    compactNotice: String? = null,
    onNotice: () -> Unit = {},
    onLimit: () -> Unit = {},
    onOffer: () -> Unit = {},
) {
    // Reconnect countdowns tick each second.
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    val retryAt = c.room.retryAtMs
    if (!c.room.connected && retryAt != null) {
        LaunchedEffect(retryAt) {
            while (true) {
                now = System.currentTimeMillis()
                delay(1_000)
            }
        }
    }
    if (cloud != null && c.sendState == SendState.FAILED) {
        LaunchedEffect(Unit) { cloud.refreshSessions() }
        if (cloud.outOfCredits) return
        cloud.sessionError(chatId, deviceId)?.let { return StatusBanner("Cloud machine: $it", "Retry" to onRetry) }
    }
    compactNotice?.let { return TapBanner(it, onClick = onNotice) }
    if (c.compacting) return TapBanner("Compacting context", working = true)
    val text = bannerText(c.sendState, c.host.name, isCloud = cloud != null, connectivity, c.room.connected, retryAt, now, c.transferProgress, c.transferStalled)
    if (text != null) {
        val discardable = c.sendState == SendState.FAILED || c.sendState == SendState.SENDING && connectivity != ConnectivityState.OFFLINE
        var confirming by remember { mutableStateOf(false) }
        if (confirming) {
            androidx.compose.material3.AlertDialog(
                onDismissRequest = { confirming = false },
                title = { Text("Discard this message?") },
                text = { Text("It has not reached the host yet. Its attachments stop uploading.") },
                confirmButton = {
                    androidx.compose.material3.TextButton(onClick = { confirming = false; onDiscard() }) { Text("Discard", color = MaterialTheme.colorScheme.error) }
                },
                dismissButton = { androidx.compose.material3.TextButton(onClick = { confirming = false }) { Text("Keep") } },
            )
        }
        return StatusBanner(text, if (c.sendState == SendState.FAILED) "Retry" to onRetry else null, if (discardable) ({ confirming = true }) else null)
    }
    c.limitPill?.let { return TapBanner(it.text, onClick = onLimit) }
    c.resumeCompaction?.let { TapBanner("${it.title} \u00B7 ${it.body}", onClick = onOffer) }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun TapBanner(text: String, working: Boolean = false, onClick: (() -> Unit)? = null) {
    Surface(
        onClick = onClick ?: {},
        enabled = onClick != null,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.secondaryContainer,
        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
    ) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            if (working) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = MaterialTheme.colorScheme.onSecondaryContainer)
                androidx.compose.foundation.layout.Spacer(Modifier.size(8.dp))
            }
            Text(text, style = MaterialTheme.typography.labelLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}

internal fun bannerText(
    send: SendState?,
    hostName: String?,
    isCloud: Boolean,
    connectivity: ConnectivityState?,
    roomConnected: Boolean,
    retryAtMs: Long?,
    nowMs: Long,
    progress: Double? = null,
    stalled: Boolean = false,
): String? = when {
    send == SendState.FAILED -> "Not delivered"
    connectivity == ConnectivityState.OFFLINE -> "Offline — sends are saved"
    send == SendState.QUEUED -> if (isCloud) null else "${hostName ?: "Host"} is offline — will send when it's back"
    send == SendState.SENDING && stalled -> "${hostName ?: "Host"} isn't answering, still trying…"
    send == SendState.SENDING -> progress?.let { "Sending to host… ${(it * 100).toInt()}%" } ?: "Sending to host…"
    !roomConnected && retryAtMs != null -> "Reconnecting in ${maxOf(1L, (retryAtMs - nowMs) / 1000)}s"
    else -> null
}

internal enum class EmptyNotice(val text: String, val working: Boolean) {
    Syncing("Syncing…", true),
    Reconnecting("Reconnecting…", true),
    Offline("Offline — this chat loads when you're back online", false),
    HostAway("This chat lives on another device — it loads when that device is back online", false);

    companion object {
        fun of(load: TranscriptLoad): EmptyNotice? = when (load) {
            TranscriptLoad.READY -> null
            TranscriptLoad.SYNCING -> Syncing
            TranscriptLoad.RECONNECTING -> Reconnecting
            TranscriptLoad.OFFLINE -> Offline
            TranscriptLoad.HOST_AWAY -> HostAway
        }
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun EmptyTranscriptNotice(notice: EmptyNotice) {
    Row(
        Modifier.padding(horizontal = 32.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp),
    ) {
        if (notice.working) {
            LoadingIndicator(Modifier.size(24.dp))
        } else {
            Box(Modifier.size(7.dp).background(warningColor(), CircleShape))
        }
        Text(
            notice.text,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}

fun signInTarget(model: AppModel, chatId: String): AccountsTarget? {
    val row = model.row(chatId) ?: return null
    val harness = row.harness ?: "claude-code"
    if (row.isCloud) return sh.zeron.android.core.CloudStore.agents.firstOrNull { it.harness == harness }?.let { AccountsTarget.Cloud(it) }
    val label = row.harnessLabel ?: uniffi.zeron_core.agentLoginRules(harness).name.ifEmpty { harness }
    return AccountsTarget.Device(row.deviceId, model.deviceName(row.deviceId), harness, label)
}

@Composable
private fun MoveNotice(banner: uniffi.zeron_core.MoveBanner, onOpen: (() -> Unit)?, onCancel: () -> Unit) {
    Surface(
        shape = androidx.compose.foundation.shape.RoundedCornerShape(20.dp),
        color = if (banner.failed) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = if (banner.failed) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp).fillMaxWidth(),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 6.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(banner.title, style = MaterialTheme.typography.labelLarge)
                banner.detail?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
            }
            banner.cancel?.let { androidx.compose.material3.TextButton(onClick = onCancel) { Text(it) } }
            if (onOpen != null) banner.open?.let { androidx.compose.material3.Button(onClick = onOpen, contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 14.dp)) { Text(it) } }
        }
    }
}

/** "Out of Cloud credits" with its one way forward; a refused send shakes it. */
@Composable
private fun CloudCreditsNotice(nudges: Int, onAddCredits: () -> Unit) {
    val shake = remember { androidx.compose.animation.core.Animatable(0f) }
    val view = androidx.compose.ui.platform.LocalView.current
    LaunchedEffect(nudges) {
        if (nudges == 0) return@LaunchedEffect
        view.performHapticFeedback(android.view.HapticFeedbackConstants.REJECT)
        for (x in listOf(-8f, 8f, -5f, 5f, -2f, 0f)) shake.animateTo(x, androidx.compose.animation.core.tween(50))
    }
    Surface(
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.errorContainer,
        contentColor = MaterialTheme.colorScheme.onErrorContainer,
        modifier = Modifier
            .padding(horizontal = 16.dp, vertical = 6.dp)
            .graphicsLayer { translationX = shake.value * density },
    ) {
        Row(Modifier.padding(start = 16.dp, end = 6.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            ZIcon(ZIcons.Warning, null, Modifier.size(18.dp))
            androidx.compose.foundation.layout.Spacer(Modifier.size(10.dp))
            Text(sh.zeron.android.core.CloudStore.OUT_OF_CREDITS, style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
            androidx.compose.material3.Button(onClick = onAddCredits, contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 14.dp)) { Text("Add credits") }
        }
    }
}
