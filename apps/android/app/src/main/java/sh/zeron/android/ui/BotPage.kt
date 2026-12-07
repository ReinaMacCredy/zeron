package sh.zeron.android.ui

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import sh.zeron.android.core.AppModel
import sh.zeron.android.core.HomeModel
import sh.zeron.android.core.NewSessionDraft
import sh.zeron.android.design.ZIcon
import sh.zeron.android.design.ZIcons
import uniffi.zeron_core.BotRow

fun botDraft(model: AppModel, bot: BotRow): NewSessionDraft {
    val draft = model.lastDraft.adopt(bot.config)
    return bot.projectId?.let { draft.copy(projectId = it, hostId = null, branch = null, worktree = false) } ?: draft
}

@Composable
fun BotPage(
    model: AppModel,
    leading: @Composable () -> Unit,
    onOpenChat: (String) -> Unit,
    onOpenBilling: () -> Unit,
    onOpenRoute: (String) -> Unit,
    conversation: @Composable (chatId: String, title: @Composable (openMenu: () -> Unit) -> Unit) -> Unit,
) {
    val home = HomeModel.of(LocalContext.current, model)
    val client by model.client.collectAsState()
    val workspace by model.workspace.collectAsState()
    val chosen by home.botId.collectAsState()
    val bots = remember(client, workspace) { client?.bots().orEmpty().filter { !it.archived && !it.draft } }
    val bot = bots.firstOrNull { it.id == chosen } ?: bots.firstOrNull()
    if (bot == null) {
        Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
            ShellTopBar(leading = leading, title = { Text("Bots", style = MaterialTheme.typography.titleMedium) })
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                Text(
                    "No Bots yet. Make one in Zeron on your Mac.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 32.dp),
                )
            }
        }
        return
    }
    var drafting by rememberSaveable(bot.id) { mutableStateOf(false) }
    var fresh by rememberSaveable(bot.id) { mutableStateOf<String?>(null) }
    LaunchedEffect(bot.chatIds, fresh) { if (fresh != null && fresh in bot.chatIds) fresh = null }
    val shown = if (drafting) null else fresh ?: bot.chatIds.firstOrNull()
    val earlier = remember(bot.chatIds, shown, workspace) { bot.chatIds.filter { it != shown }.mapNotNull { model.row(it) } }
    val pill: @Composable (openMenu: (() -> Unit)?) -> Unit = { openMenu ->
        BotNamePill(
            bot,
            bots,
            earlier,
            onPick = {
                home.setBotId(it.id)
                drafting = false
                fresh = null
            },
            onOpenChat = onOpenChat,
            onNew = {
                drafting = true
                fresh = null
            },
            onChatMenu = openMenu,
        )
    }
    val reduce = rememberReduceMotion()
    AnimatedContent(
        bot.id to shown,
        transitionSpec = { fadeIn(shellSpec(240, reduce)) togetherWith fadeOut(shellSpec(240, reduce)) },
        label = "bot-page",
    ) { (_, id) ->
        if (id == null) {
            NewSessionScreen(
                model,
                onClose = null,
                onCreated = {
                    fresh = it
                    drafting = false
                },
                onOpenBilling = onOpenBilling,
                focusOnAppear = false,
                onOpenRoute = onOpenRoute,
                inTab = true,
                leading = leading,
                bot = bot,
                seed = remember(bot.id) { botDraft(model, bot) },
                title = { pill(null) },
            )
        } else {
            key(id) { conversation(id) { openMenu -> pill(openMenu) } }
        }
    }
}

@Composable
private fun BotNamePill(
    bot: BotRow,
    bots: List<BotRow>,
    earlier: List<uniffi.zeron_core.SessionRow>,
    onPick: (BotRow) -> Unit,
    onOpenChat: (String) -> Unit,
    onNew: () -> Unit,
    onChatMenu: (() -> Unit)?,
) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(verticalAlignment = Alignment.CenterVertically) {
            BotBlob(bot, 30.dp)
            Spacer(Modifier.width(6.dp))
            Surface(
                onClick = { open = true },
                shape = RoundedCornerShape(50),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.semantics { contentDescription = "${bot.name}, choose a Bot" },
            ) {
                Row(Modifier.padding(start = 12.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        bot.name,
                        style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 160.dp),
                    )
                    Spacer(Modifier.width(2.dp))
                    ZIcon(ZIcons.ChevronDown, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        ChoiceMenu(
            open,
            { open = false },
            listOf(
                MenuSection("Bots", bots.map { b -> MenuChoice(b.name, b.id == bot.id, leading = { BotBlob(b, 20.dp) }) { onPick(b) } }),
                MenuSection("Earlier chats", earlier.take(12).map { row -> MenuChoice(row.title, supporting = row.timeLabel) { onOpenChat(row.id) } }),
                MenuSection(
                    null,
                    listOfNotNull(
                        MenuChoice("New conversation", leading = { ZIcon(ZIcons.Plus, null, Modifier.size(20.dp)) }, onClick = onNew),
                        onChatMenu?.let { MenuChoice("This chat\u2026", leading = { ZIcon(ZIcons.More, null, Modifier.size(20.dp)) }, onClick = it) },
                    ),
                ),
            ),
        )
    }
}
