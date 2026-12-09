package sh.zeron.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.background
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import sh.zeron.android.core.AppModel
import sh.zeron.android.design.HarnessMark
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.ModelInfo
import uniffi.zeron_core.fallbackHarnesses
import uniffi.zeron_core.fallbackModels
import uniffi.zeron_core.modelLabel
import uniffi.zeron_core.harnessLabel
import uniffi.zeron_core.reasoningLabel

private data class ModelChoice(val harness: String, val harnessLabel: String, val model: ModelInfo)

private const val CLOUD_MODELS = "\u0000cloud"

private val modelCache = HashMap<String, List<ModelChoice>>()

private fun catalogModels(): List<ModelChoice> = fallbackHarnesses().filter { it.offered }.flatMap { h ->
    fallbackModels(h.id).map { ModelChoice(h.id, h.label, it) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun NewSessionScreen(
    model: AppModel,
    onClose: (() -> Unit)?,
    onCreated: (String) -> Unit,
    onOpenBilling: () -> Unit = {},
    focusOnAppear: Boolean = true,
    onOpenRoute: (String) -> Unit = {},
    onFocusRequested: () -> Unit = {},
    inTab: Boolean = false,
    leading: (@Composable () -> Unit)? = null,
    onComposing: (Boolean) -> Unit = {},
    needsYou: Int = 0,
    onNeedsYou: () -> Unit = {},
    working: Int = 0,
    onWorking: () -> Unit = {},
    bot: uniffi.zeron_core.BotRow? = null,
    seed: sh.zeron.android.core.NewSessionDraft? = null,
    title: (@Composable () -> Unit)? = null,
) {
    val workspace by model.workspace.collectAsState()
    val client by model.client.collectAsState()
    var draft by remember { mutableStateOf(seed ?: model.lastDraft) }
    val composer = remember { ComposerModel(if (seed == null) model.newSessionText else "").apply { if (seed == null) images.addAll(model.newSessionImages) } }
    var created by remember { mutableStateOf(false) }
    fun rememberDraft() {
        if (created || seed != null) return
        model.lastDraft = draft
        model.newSessionText = composer.text
        model.newSessionImages = composer.images.toList()
    }
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    androidx.compose.runtime.DisposableEffect(lifecycle) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            if (event == androidx.lifecycle.Lifecycle.Event.ON_STOP) rememberDraft()
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            rememberDraft()
        }
    }
    var newProject by remember { mutableStateOf(false) }
    var modelCard by remember { mutableStateOf(false) }
    var contextOpen by remember { mutableStateOf(false) }
    var runIn by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (model.launch.companion == "model-picker") {
            kotlinx.coroutines.delay(600)
            modelCard = true
        }
    }
    val focus = remember { FocusRequester() }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()

    val cloud = model.cloud
    LaunchedEffect(Unit) { if (cloud.info == null) cloud.refresh() }
    val projects = workspace?.projects.orEmpty().filter { !it.isCloud || model.cloudOffered }
    val hosts = workspace?.devices.orEmpty().filter { it.isExecutionHost }
    val project = projects.firstOrNull { it.id == draft.projectId }
    val runsOnCloud = project != null && (project.isCloud || (draft.cloud && (cloud.reaches(project.githubRepo) || model.isDemo && model.cloudOffered)))
    val cloudReach = project != null && model.cloudOffered && (project.isCloud || cloud.reaches(project.githubRepo) || model.isDemo && project.githubRepo != null)
    LaunchedEffect(projects.size) {
        if (model.launch.route == "new:cloud" && !draft.cloud) {
            projects.firstOrNull { it.isCloud || it.githubRepo != null }?.let { draft = draft.copy(projectId = it.id, hostId = null, branch = null, cloud = true) }
        }
    }
    var starting by remember { mutableStateOf(false) }
    var cloudFailure by remember { mutableStateOf<String?>(null) }
    var cloudProject by remember { mutableStateOf(false) }
    LaunchedEffect(workspace) {
        if (draft.projectId == null && draft.hostId == null) {
            draft = draft.copy(projectId = (projects.firstOrNull { it.deviceOnline } ?: projects.firstOrNull())?.id)
        }
        if (draft.projectId == null && draft.hostId == null) {
            draft = draft.copy(hostId = (hosts.firstOrNull { it.online } ?: hosts.firstOrNull())?.id)
        }
    }
    val deviceId = project?.deviceId ?: draft.hostId ?: ""
    val modelsKey = if (runsOnCloud) CLOUD_MODELS else deviceId

    var models by remember(modelsKey) {
        mutableStateOf(modelCache[modelsKey] ?: catalogModels().filter { !runsOnCloud || it.harness in sh.zeron.android.core.CloudStore.harnesses })
    }
    var harnesses by remember(modelsKey) { mutableStateOf<List<uniffi.zeron_core.HarnessInfo>>(emptyList()) }
    LaunchedEffect(modelsKey, models) {
        if (runsOnCloud && models.none { it.harness == draft.harness }) models.firstOrNull()?.let { draft = draft.copy(harness = it.harness, model = null, effort = null) }
    }
    LaunchedEffect(modelsKey, client) {
        val c = client ?: return@LaunchedEffect
        if (runsOnCloud) {
            val fresh = sh.zeron.android.core.CloudStore.agents.flatMap { a ->
                runCatching { c.cloudModels(a.harness) }.getOrNull().orEmpty().map { ModelChoice(a.harness, a.name, it) }
            }
            if (fresh.isNotEmpty()) {
                modelCache[CLOUD_MODELS] = fresh
                models = fresh
            }
            return@LaunchedEffect
        }
        if (deviceId.isEmpty()) return@LaunchedEffect
        val listed = runCatching { c.listHarnesses(deviceId) }.getOrNull() ?: return@LaunchedEffect
        harnesses = listed
        val fresh = listed.filter { it.offered }.flatMap { h ->
            (runCatching { c.listModels(deviceId, h.id) }.getOrNull() ?: fallbackModels(h.id)).map { ModelChoice(h.id, h.label, it) }
        }
        if (fresh.isNotEmpty()) {
            modelCache[deviceId] = fresh
            models = fresh
        }
    }
    val choice = models.firstOrNull { it.harness == draft.harness && it.model.id == draft.model }
        ?: models.firstOrNull { it.harness == draft.harness }

    var profiles by remember { mutableStateOf<List<uniffi.zeron_core.ProfileRow>>(emptyList()) }
    var profilesSaved by remember { mutableStateOf(0) }
    val draftConfig = draft.config()
    LaunchedEffect(client, deviceId, draftConfig, profilesSaved) {
        val c = client ?: return@LaunchedEffect
        if (deviceId.isEmpty()) return@LaunchedEffect
        val rows = c.draftProfileRows(deviceId, draftConfig)
        if (rows != profiles) profiles = rows
    }
    fun profileFailed(e: Exception) {
        scope.launch { snackbar.showSnackbar(e.message ?: "Couldn't change the profile") }
    }
    suspend fun applyProfile(id: String) {
        val c = client ?: return
        try {
            draft = draft.adopt(c.applyDraftProfile(deviceId, draft.config(), id))
        } catch (e: Exception) {
            profileFailed(e)
        }
    }
    suspend fun saveProfile(id: String) {
        val c = client ?: return
        try {
            c.saveDraftIntoProfile(deviceId, draft.config(), id)
            profilesSaved++
        } catch (e: Exception) {
            profileFailed(e)
        }
    }
    fun detachProfile() {
        try {
            draft = draft.adopt(uniffi.zeron_core.detachDraftProfile(draft.config()))
        } catch (e: Exception) {
            profileFailed(e)
        }
    }

    LaunchedEffect(focusOnAppear) {
        if (focusOnAppear) {
            focus.requestFocus()
            onFocusRequested()
        }
    }
    var focused by remember { mutableStateOf(false) }
    val composing = focused || composer.hasContent
    LaunchedEffect(composing) { onComposing(composing) }
    androidx.compose.runtime.DisposableEffect(Unit) { onDispose { onComposing(false) } }

    fun createOnCloud() {
        if (starting) return
        fun outOfCredits() = scope.launch {
            if (snackbar.showSnackbar(sh.zeron.android.core.CloudStore.OUT_OF_CREDITS, "Add credits") == androidx.compose.material3.SnackbarResult.ActionPerformed) onOpenBilling()
        }
        if (cloud.outOfCredits) {
            outOfCredits()
            return
        }
        starting = true
        scope.launch {
            try {
                val id = model.createCloudSession(draft.copy(model = draft.model ?: choice?.model?.id), composer.encoded(), composer.attachments)
                created = true
                if (seed == null) {
                    model.newSessionText = ""
                    model.newSessionImages = emptyList()
                }
                onCreated(id)
            } catch (e: Exception) {
                if (sh.zeron.android.core.CloudStore.isOutOfCredits(e)) outOfCredits() else cloudFailure = sh.zeron.android.core.CloudStore.message(e)
            } finally {
                starting = false
            }
        }
    }

    fun create() {
        if (seed == null) model.lastDraft = draft
        uniffi.zeron_core.draftCommandRefusal(composer.text, draft.harness == "claude-code")?.let {
            scope.launch { snackbar.showSnackbar(it) }
            return
        }
        if (runsOnCloud) return createOnCloud()
        val text = composer.encoded()
        val skills = sh.zeron.android.core.ComposerExtras.skillNames(deviceId, draft.harness)
        val card = draft.harness == "claude-code" && uniffi.zeron_core.isClaudeCardCommand(text, skills)
        val offline = if (project != null) (project.deviceName ?: "Host").takeIf { !project.deviceOnline } else hosts.firstOrNull { it.id == draft.hostId && !it.online }?.name
        if (card && offline != null) {
            scope.launch { snackbar.showSnackbar("$offline is offline, so Claude Code can't answer ${text.trim()}.") }
            return
        }
        val picked = draft.copy(model = draft.model ?: choice?.model?.id)
        val id = if (card) model.createForCard(picked, text, skills) else model.createSession(picked, text, composer.attachments)
        if (id != null) {
            created = true
            if (seed == null) {
                model.newSessionText = ""
                model.newSessionImages = emptyList()
            }
            onCreated(id)
        } else {
            scope.launch { snackbar.showSnackbar("Choose a project or a host that can run it.") }
        }
    }

    var composerBounds by remember { mutableStateOf<androidx.compose.ui.geometry.Rect?>(null) }
    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
    sh.zeron.android.design.WallpaperHero(model.wallpaper, cutout = { composerBounds })
    Scaffold(
        containerColor = androidx.compose.ui.graphics.Color.Transparent,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            if (inTab) ShellTopBar(leading = { leading?.invoke() }, title = title) else TopAppBar(
                title = { Text("New session", style = MaterialTheme.typography.titleLargeEmphasized, modifier = Modifier.padding(start = 12.dp)) },
                navigationIcon = { onClose?.let { TonalCircleButton(ZIcons.Close, "Close", onClick = it, modifier = Modifier.padding(start = 8.dp), size = 44.dp) } },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = androidx.compose.ui.graphics.Color.Transparent),
            )
        },
    ) { padding ->
        Column(
            Modifier
                .padding(top = padding.calculateTopPadding())
                .fillMaxSize()
                .imePadding()
                .navigationBarsPadding(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    if (bot != null) BotBlob(bot, 56.dp) else HarnessMark(draft.harness, 40.dp, tint = MaterialTheme.colorScheme.onSurface)
                    Text(
                        bot?.name ?: "What are we building?",
                        style = MaterialTheme.typography.headlineSmall,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.padding(horizontal = 32.dp),
                    )
                    bot?.instructions?.lineSequence()?.firstOrNull { it.isNotBlank() }?.let { line ->
                        Text(
                            line,
                            style = MaterialTheme.typography.bodyLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                            maxLines = 2,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 32.dp),
                        )
                    }
                    val place = if (project != null) {
                        listOfNotNull(project.groupName, if (runsOnCloud) "Cloud" else null, if (draft.worktree && !runsOnCloud) "worktree" else draft.branch).joinToString(" \u00B7 ")
                    } else {
                        listOfNotNull("No project", hosts.firstOrNull { it.id == draft.hostId }?.name).joinToString(" \u00B7 ")
                    }
                    RunInPill(project, place) { runIn = true }
                }
            }
            androidx.compose.animation.AnimatedVisibility(starting) {
                androidx.compose.material3.Surface(shape = androidx.compose.foundation.shape.RoundedCornerShape(50), color = MaterialTheme.colorScheme.secondaryContainer, modifier = Modifier.padding(bottom = 10.dp)) {
                    androidx.compose.foundation.layout.Row(Modifier.padding(start = 10.dp, end = 18.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                        androidx.compose.material3.LoadingIndicator(Modifier.size(28.dp))
                        androidx.compose.foundation.layout.Spacer(Modifier.size(8.dp))
                        Text("Starting on Cloud…", style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
            sh.zeron.android.ui.composer.ComposerSuggestions(
                composer,
                files = { q ->
                    val c = client
                    if (c == null || project == null) emptyList() else c.searchFiles(project.deviceId, null, project.id, q)
                },
                threads = { q -> project?.let { p -> client?.threadMentions(p.deviceId, p.id, null, q) }.orEmpty() },
                catalog = { skill ->
                    client?.takeIf { deviceId.isNotEmpty() }?.let { sh.zeron.android.core.ComposerExtras.invocationCatalog(it, deviceId, draft.harness, null, project?.id, skill) }
                },
                onInvocation = { q, entry ->
                    when (entry.workspaceCommand) {
                        uniffi.zeron_core.WorkspaceCommand.RESUME -> onOpenRoute("search").also { composer.dropQuery(q) }
                        uniffi.zeron_core.WorkspaceCommand.SETTINGS -> onOpenRoute("settings").also { composer.dropQuery(q) }
                        null -> composer.insertInvocation(q, entry)
                        else -> composer.dropQuery(q)
                    }
                },
                modifier = Modifier.padding(horizontal = 12.dp).widthIn(max = 768.dp),
            )
            val modelInfo = choice?.model
            val modelTitle = modelInfo?.label ?: draft.model?.let { modelLabel(draft.harness, it) }
                ?: fallbackModels(draft.harness).firstOrNull()?.label ?: harnessLabel(draft.harness)
            val efforts = modelInfo?.reasoningLevels.orEmpty()
            val effort = if (efforts.isEmpty()) null else draft.effort?.takeIf { it in efforts } ?: modelInfo?.defaultReasoning ?: efforts[efforts.size / 2]
            val fast = modelInfo?.let { uniffi.zeron_core.fastModeOn(it, draft.config()) } == true
            val contextCard = modelInfo?.let { uniffi.zeron_core.contextCard(it, draft.config(), null) }
            val harness = harnesses.firstOrNull { it.id == draft.harness }
            val offered = harness?.accessModes
            val access = uniffi.zeron_core.resolveAccess(draft.access ?: uniffi.zeron_core.AccessMode.FULL_ACCESS, offered)
            val plan = if (harness?.supportsPlan == true) draft.plan else null
            Box(
                Modifier
                    .padding(horizontal = 12.dp)
                    .padding(bottom = 8.dp)
                    .widthIn(max = 768.dp)
                    .onGloballyPositioned { composerBounds = it.boundsInRoot() },
            ) {
                ComposerSurface(
                    model = composer,
                    placeholder = bot?.let { "Message ${it.name}" } ?: "Describe the task",
                    action = ComposerAction.Send,
                    onAction = ::create,
                    alwaysCard = !inTab,
                    focusRequester = focus,
                    onFocusChange = { focused = it },
                    restTrailing = if (needsYou > 0 || working > 0) ({
                        androidx.compose.foundation.layout.Row(horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(6.dp)) {
                            if (working > 0) WorkingChip(working, onWorking)
                            if (needsYou > 0) NeedsYouChip(needsYou, working > 0, onNeedsYou)
                        }
                    }) else null,
                ) {
                    ModelControl(draft.harness, modelTitle, effort?.let { reasoningLabel(it) + if (fast) " \u00B7 Fast" else "" }, onClick = { modelCard = true })
                    contextCard?.let { c ->
                        ContextRing(null, (listOf(c.shortLabel) + c.stops).getOrNull(c.position.toInt()) ?: c.shortLabel, onClick = { contextOpen = true })
                    }
                    AccessTag(access, offered, plan, onPlan = { draft = draft.copy(plan = it) }) { draft = draft.copy(access = it) }
                }
                if (modelCard) {
                    val order = (listOf(draft.harness) + models.map { it.harness }).distinct()
                    val tabs = order.mapNotNull { h ->
                        val list = models.filter { it.harness == h }
                        val first = list.firstOrNull() ?: return@mapNotNull null
                        val rows = list.map { ModelPickerRow(it.model.id, it.model.label, it.model.description) }
                        ModelPickerTab(h, first.harnessLabel) { rows }
                    }
                    ModelCard(
                        ModelCardState(draft.harness, modelTitle, efforts, effort, modelInfo?.let { uniffi.zeron_core.speedToggle(it, draft.config()) }, access, offered, plan),
                        tabs,
                        draft.harness to (draft.model ?: modelInfo?.id),
                        profiles = if (profiles.isEmpty() || bot != null) null else ({ ProfilesRow(profiles, ::applyProfile, ::saveProfile, { detachProfile() }) }),
                        onEffort = { draft = draft.copy(effort = it) },
                        onFast = { modelInfo?.let { m -> draft = draft.adopt(uniffi.zeron_core.toggleSpeed(m, draft.config())) } },
                        onAccess = { draft = draft.copy(access = it) },
                        onPlan = { draft = draft.copy(plan = it) },
                        onPick = { h, row -> draft = draft.copy(harness = h, model = row.id, effort = if (h != draft.harness) null else draft.effort) },
                        onDismiss = { modelCard = false },
                    )
                }
                if (contextOpen && contextCard != null) modelInfo?.let { info ->
                    ContextCardPopup(
                        usage = "New session",
                        fraction = null,
                        card = contextCard,
                        compact = null,
                        onToggleLong = { draft = draft.adopt(uniffi.zeron_core.toggleLongContext(info, draft.config())) },
                        onPick = { position -> draft = draft.adopt(uniffi.zeron_core.pickContext(info, draft.config(), position)) },
                        onLimit = { limit -> draft = draft.adopt(uniffi.zeron_core.pickContextLimit(info, draft.config(), limit)) },
                        onStats = null,
                        onDismiss = { contextOpen = false },
                    )
                }
            }
        }
    }
    if (runIn) {
        RunInSheet(
            model,
            draft,
            projects,
            hosts,
            runsOnCloud = runsOnCloud,
            cloudReach = cloudReach,
            credits = cloud.credits,
            onPick = { draft = it },
            onNewProject = {
                runIn = false
                newProject = true
            },
            onNewCloudProject = if (model.cloudOffered) ({
                runIn = false
                cloudProject = true
            }) else null,
            onDismiss = { runIn = false },
        )
    }
    if (cloudProject) {
        androidx.compose.ui.window.Dialog(
            onDismissRequest = { cloudProject = false },
            properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
        ) {
            CloudRepoPickerScreen(model, onBack = { cloudProject = false }, onCreated = { id ->
                cloudProject = false
                draft = draft.copy(projectId = id, hostId = null, branch = null, cloud = true)
            })
        }
    }
    cloudFailure?.let { message ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { cloudFailure = null },
            icon = { ZIcon(ZIcons.Cloud, null) },
            title = { Text("Couldn't start on Cloud") },
            text = { Text(message) },
            confirmButton = { androidx.compose.material3.TextButton(onClick = { cloudFailure = null }) { Text("OK") } },
        )
    }
    if (newProject) {
        NewProjectScreen(model, onDismiss = { newProject = false }) { id ->
            draft = draft.copy(projectId = id, hostId = null, branch = null)
        }
    }
}
}

@Composable
private fun WorkingChip(count: Int, onClick: () -> Unit) {
    androidx.compose.material3.Surface(
        onClick = onClick,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.surfaceContainerHighest,
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.height(32.dp).semantics { contentDescription = "$count working" }.testTag("home-working"),
    ) {
        androidx.compose.foundation.layout.Row(Modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            androidx.compose.material3.CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.6.dp)
            androidx.compose.foundation.layout.Spacer(Modifier.size(6.dp))
            Text("$count", style = MaterialTheme.typography.labelLarge)
        }
    }
}

@Composable
private fun NeedsYouChip(count: Int, compact: Boolean, onClick: () -> Unit) {
    val ask = sh.zeron.android.ui.composer.askColor()
    androidx.compose.material3.Surface(
        onClick = onClick,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = ask.copy(alpha = 0.14f),
        contentColor = ask,
        modifier = Modifier.height(32.dp).semantics { contentDescription = "$count need${if (count == 1) "s" else ""} you" },
    ) {
        androidx.compose.foundation.layout.Row(Modifier.padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(7.dp).clip(androidx.compose.foundation.shape.CircleShape).background(ask))
            androidx.compose.foundation.layout.Spacer(Modifier.size(7.dp))
            Text(if (compact) "$count" else "$count need${if (count == 1) "s" else ""} you", style = MaterialTheme.typography.labelLarge)
        }
    }
}

@Composable
private fun ProjectRow(
    selected: Boolean,
    index: Int,
    count: Int,
    leading: @Composable () -> Unit,
    title: String,
    supporting: String,
    mono: Boolean,
    onClick: () -> Unit,
) {
    androidx.compose.material3.SegmentedListItem(
        onClick = onClick,
        shapes = segmentedShapes(index, count),
        colors = androidx.compose.material3.ListItemDefaults.segmentedColors(
            containerColor = if (selected) MaterialTheme.colorScheme.secondaryContainer else cardColor(),
        ),
        leadingContent = leading,
        supportingContent = {
            Text(
                supporting,
                style = MaterialTheme.typography.bodySmall,
                fontFamily = if (mono) sh.zeron.android.design.GeistMono else null,
                maxLines = 1,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
            )
        },
        trailingContent = if (selected) {
            {
                Box(
                    Modifier.size(28.dp).clip(androidx.compose.foundation.shape.CircleShape).background(MaterialTheme.colorScheme.primary),
                    contentAlignment = Alignment.Center,
                ) { ZIcon(ZIcons.Check, "Selected", Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onPrimary) }
            }
        } else {
            null
        },
        modifier = Modifier.padding(horizontal = 16.dp).padding(bottom = androidx.compose.material3.ListItemDefaults.SegmentedGap),
    ) { Text(title, style = MaterialTheme.typography.titleMedium) }
}

@Composable
private fun RunInPill(project: uniffi.zeron_core.ProjectView?, text: String, onClick: () -> Unit) {
    androidx.compose.material3.Surface(
        onClick = onClick,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(50),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        border = androidx.compose.foundation.BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        modifier = Modifier.height(36.dp).semantics { contentDescription = "Run in, $text" },
    ) {
        androidx.compose.foundation.layout.Row(Modifier.padding(start = 8.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            if (project != null) ProjectTile(project.groupName, project.colorIndex.toInt(), 20.dp) else ZIcon(ZIcons.Home, null, Modifier.size(18.dp))
            androidx.compose.foundation.layout.Spacer(Modifier.size(8.dp))
            Text(text, style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 220.dp))
            androidx.compose.foundation.layout.Spacer(Modifier.size(4.dp))
            ZIcon(ZIcons.ChevronDown, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun RunInSheet(
    model: AppModel,
    draft: sh.zeron.android.core.NewSessionDraft,
    projects: List<uniffi.zeron_core.ProjectView>,
    hosts: List<uniffi.zeron_core.DeviceView>,
    runsOnCloud: Boolean,
    cloudReach: Boolean,
    credits: Double?,
    onPick: (sh.zeron.android.core.NewSessionDraft) -> Unit,
    onNewProject: () -> Unit,
    onNewCloudProject: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val sheet = androidx.compose.material3.rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val client by model.client.collectAsState()
    val picked = projects.firstOrNull { it.id == draft.projectId }
    val groups = remember(projects) { projects.groupBy { it.groupKey }.values.sortedBy { it.first().groupName.lowercase() } }
    val repo = picked?.githubRepo?.takeIf { runsOnCloud }
    var cloudBranches by remember(repo) { mutableStateOf<List<String>?>(null) }
    var refs by remember(picked?.deviceId, picked?.path) { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(repo, picked?.id, runsOnCloud) {
        if (repo != null) cloudBranches = runCatching { client?.githubBranches(repo) }.getOrNull().orEmpty()
        else if (picked != null && picked.gitDetected) refs = runCatching { client?.listRefs(picked.deviceId, picked.path) }.getOrNull().orEmpty().sortedByDescending { it.current }.map { it.name }
    }
    val checkouts = remember(picked, projects) {
        if (picked == null) emptyList()
        else projects.filter { it.groupKey == picked.groupKey && !it.isCloud }.sortedWith(compareBy({ (it.deviceName ?: "").lowercase() }, { it.path }))
    }
    androidx.compose.material3.ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
        androidx.compose.foundation.lazy.LazyColumn(contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 24.dp)) {
            item("title") {
                Text("Run in", style = MaterialTheme.typography.headlineSmallEmphasized, modifier = Modifier.padding(start = 24.dp, bottom = 4.dp))
            }
            item("h-project") { RunInHeader("Project") }
            groups.forEachIndexed { i, members ->
                val first = members.first()
                item(first.groupKey) {
                    ProjectRow(
                        selected = first.groupKey == picked?.groupKey,
                        index = i,
                        count = groups.size,
                        leading = { ProjectTile(first.groupName, first.colorIndex.toInt(), 40.dp) },
                        title = first.groupName,
                        supporting = members.map { it.deviceName ?: "Host" }.distinct().sortedBy { it.lowercase() }.joinToString(", "),
                        mono = false,
                    ) {
                        val device = picked?.deviceId ?: draft.hostId
                        val pick = members.firstOrNull { it.id == draft.projectId }
                            ?: members.firstOrNull { it.deviceId == device }
                            ?: members.firstOrNull { it.deviceOnline }
                            ?: first
                        onPick(draft.copy(projectId = pick.id, hostId = null, branch = if (pick.id == draft.projectId && !draft.cloud) draft.branch else null, cloud = pick.isCloud))
                    }
                }
            }
            val extra = if (onNewCloudProject != null) 3 else 2
            item("none") {
                Spacer(Modifier.size(12.dp))
                ProjectRow(
                    selected = draft.projectId == null,
                    index = 0,
                    count = extra,
                    leading = { IconTile(ZIcons.Home) },
                    title = "No project",
                    supporting = "Run in a host's home folder",
                    mono = false,
                ) { onPick(draft.copy(projectId = null, hostId = draft.hostId ?: picked?.deviceId ?: projects.firstOrNull()?.deviceId, worktree = false)) }
            }
            item("new") {
                ProjectRow(
                    selected = false,
                    index = 1,
                    count = extra,
                    leading = { IconTile(ZIcons.Plus) },
                    title = "New project\u2026",
                    supporting = "Pick a folder on one of your computers",
                    mono = false,
                    onClick = onNewProject,
                )
            }
            if (onNewCloudProject != null) {
                item("new-cloud") {
                    ProjectRow(
                        selected = false,
                        index = 2,
                        count = 3,
                        leading = { IconTile(ZIcons.Cloud) },
                        title = "New Cloud project\u2026",
                        supporting = "A GitHub repository, run on Cloud machines",
                        mono = false,
                        onClick = onNewCloudProject,
                    )
                }
            }
            if (repo != null) {
                item("h-start") { RunInHeader("Start from") }
                val branches = listOf<String?>(null) + cloudBranches.orEmpty()
                branches.forEachIndexed { i, b ->
                    item("cloud-branch/${b ?: ""}") {
                        ProjectRow(
                            selected = draft.branch == b,
                            index = i,
                            count = branches.size,
                            leading = { IconTile(ZIcons.Branch) },
                            title = b ?: "Default branch",
                            supporting = if (b == null) repo else "Branch",
                            mono = b != null,
                        ) { onPick(draft.copy(branch = b)) }
                    }
                }
            } else if (picked != null && picked.gitDetected) {
                item("h-start") { RunInHeader("Start from") }
                item("start-mode") {
                    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp)) {
                        listOf("Current branch" to false, "New worktree" to true).forEachIndexed { i, (label, worktree) ->
                            SegmentedButton(
                                selected = draft.worktree == worktree,
                                onClick = { onPick(draft.copy(worktree = worktree)) },
                                shape = SegmentedButtonDefaults.itemShape(i, 2),
                                icon = {},
                            ) { Text(label) }
                        }
                    }
                }
                val branches = refs.orEmpty()
                branches.forEachIndexed { i, b ->
                    item("branch/$b") {
                        ProjectRow(
                            selected = b == (draft.branch ?: branches.firstOrNull()),
                            index = i,
                            count = branches.size,
                            leading = { IconTile(ZIcons.Branch) },
                            title = b,
                            supporting = if (i == 0 && draft.branch == null) "Checked out" else "Branch",
                            mono = true,
                        ) { onPick(draft.copy(branch = b)) }
                    }
                }
            }
            item("h-device") { RunInHeader("Run on") }
            val devices = if (checkouts.isNotEmpty()) {
                checkouts.map { p ->
                    val shared = checkouts.count { it.deviceId == p.deviceId } > 1
                    val selected = p.id == draft.projectId && !runsOnCloud
                    RunOn(p.deviceName ?: "Host", if (selected) "Current device" else if (shared) p.path else if (p.deviceOnline) "Online" else "Offline", selected, false) {
                        onPick(draft.copy(projectId = p.id, hostId = null, branch = if (p.id == draft.projectId && !runsOnCloud) draft.branch else null, cloud = false))
                    }
                }
            } else {
                hosts.map { h ->
                    val selected = h.id == draft.hostId
                    RunOn(h.name, if (selected) "Current device" else if (h.online) "Online" else "Offline", selected, false) { onPick(draft.copy(hostId = h.id)) }
                }
            } + if (cloudReach) {
                listOf(RunOn("Cloud", credits?.let { "${sh.zeron.android.core.CloudStore.credits(it)} credits left" } ?: "Its own machine", runsOnCloud, true) {
                    onPick(draft.copy(cloud = true, branch = null, worktree = false))
                })
            } else {
                emptyList()
            }
            devices.forEachIndexed { i, d ->
                item("device/$i") {
                    ProjectRow(
                        selected = d.selected,
                        index = i,
                        count = devices.size,
                        leading = { IconTile(if (d.cloud) ZIcons.Cloud else ZIcons.Laptop) },
                        title = d.title,
                        supporting = d.supporting,
                        mono = false,
                        onClick = d.pick,
                    )
                }
            }
        }
    }
}

private class RunOn(val title: String, val supporting: String, val selected: Boolean, val cloud: Boolean, val pick: () -> Unit)

@Composable
private fun RunInHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.titleSmallEmphasized,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 28.dp, top = 20.dp, bottom = 8.dp),
    )
}
