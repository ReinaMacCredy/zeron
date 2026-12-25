use std::sync::Arc;

use serde_json::{Map, Value};
use zeron_client::model_picks;

use super::{
    AccessMode, ChatConfig, CoreClient, CoreResult, HarnessInfo, ModelInfo, SessionHandle,
    on_runtime,
};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccessModeInfo {
    pub mode: AccessMode,
    pub label: String,
    pub description: String,
    /// False only for the Auto of a chat whose harness has none.
    pub available: bool,
}

fn proto_modes(offered: Option<Vec<AccessMode>>) -> Option<Vec<zeron_proto::AccessMode>> {
    offered.map(|modes| modes.into_iter().map(Into::into).collect())
}

/// The modes a picker lists: those the harness `offered` (`None`, unknown
/// until a live catalog: every mode), and a `chosen` Auto it lacks.
#[uniffi::export]
pub fn access_modes(
    offered: Option<Vec<AccessMode>>,
    chosen: Option<AccessMode>,
) -> Vec<AccessModeInfo> {
    let offered = proto_modes(offered);
    zeron_proto::AccessMode::ALL
        .into_iter()
        .filter_map(|mode| {
            let available = offered
                .as_ref()
                .is_none_or(|offered| zeron_proto::resolve_access(mode, offered) == mode);
            let (label, description) = if available {
                (mode.label(), mode.description())
            } else if mode == zeron_proto::AccessMode::AutoReview
                && chosen == Some(AccessMode::AutoReview)
            {
                (
                    "Auto unavailable",
                    "This agent doesn't support Auto. Choose another access mode or agent.",
                )
            } else {
                return None;
            };
            Some(AccessModeInfo {
                mode: mode.into(),
                label: label.into(),
                description: description.into(),
                available,
            })
        })
        .collect()
}

/// The mode a chat that `wanted` one shows on a harness that `offered`
/// these (`None`: unknown, so `wanted`). Auto stays Auto: a harness with full
/// access alone refuses that chat's runs, so it must not read as Full access.
#[uniffi::export]
pub fn resolve_access(wanted: AccessMode, offered: Option<Vec<AccessMode>>) -> AccessMode {
    match proto_modes(offered) {
        Some(offered) if wanted != AccessMode::AutoReview => {
            zeron_proto::resolve_access(wanted.into(), &offered).into()
        }
        _ => wanted,
    }
}

#[uniffi::export]
pub fn pastes_as_file(pasted: String, draft: String) -> bool {
    zeron_proto::attachment_mentions::pastes_as_file(&pasted, &draft)
}

#[uniffi::export]
pub fn next_pasted_text_name(staged: Vec<String>) -> String {
    zeron_proto::attachment_mentions::next_pasted_text_name(staged.iter().map(String::as_str))
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PastedTextPreview {
    pub title: String,
    pub subtitle: String,
}

#[uniffi::export]
pub fn pasted_text_preview(reference: String, text: String) -> PastedTextPreview {
    use zeron_proto::attachment_mentions::{
        pasted_text_index_from_name, pasted_text_lines_label, pasted_text_pill_label,
    };
    PastedTextPreview {
        title: pasted_text_index_from_name(&reference).map_or_else(
            || "Pasted text".to_owned(),
            |index| pasted_text_pill_label(index, None),
        ),
        subtitle: pasted_text_lines_label(text.lines().count()),
    }
}

#[uniffi::export]
pub fn follow_up_notice(queueing: bool, steer: bool, can_steer: bool) -> Option<String> {
    zeron_proto::steer_queues_notice(queueing, steer, can_steer).map(str::to_owned)
}

#[uniffi::export]
pub fn with_quotes(text: String, quotes: Vec<String>) -> String {
    let quotes: Vec<_> = quotes
        .into_iter()
        .map(zeron_proto::quotes::Quote::new)
        .collect();
    zeron_proto::quotes::with_quotes(&text, &quotes)
}

#[uniffi::export]
pub fn quote_chip_label(count: u32) -> String {
    zeron_proto::badges::selection_label(count as usize)
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ContextCard {
    pub long_context: bool,
    pub short_label: String,
    pub window_label: String,
    pub threshold_label: String,
    pub stops: Vec<String>,
    pub position: u32,
    pub limits: Vec<String>,
    pub limit: u32,
    pub warning: Option<String>,
}

fn options_of(model: &ModelInfo) -> Vec<zeron_proto::ModelOption> {
    model
        .options
        .iter()
        .map(|o| zeron_proto::ModelOption {
            id: o.id.clone(),
            label: o.label.clone(),
            choices: o
                .choices
                .iter()
                .map(|c| zeron_proto::ModelOptionChoice {
                    id: c.id.clone(),
                    label: c.label.clone(),
                })
                .collect(),
            default_choice: o.default_choice.clone(),
        })
        .collect()
}

fn picks_of(config: &ChatConfig) -> Map<String, Value> {
    config
        .model_options
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect()
}

fn repick(
    model: &ModelInfo,
    mut config: ChatConfig,
    change: impl FnOnce(&[zeron_proto::ModelOption], &mut Map<String, Value>),
) -> ChatConfig {
    let mut picks = picks_of(&config);
    change(&options_of(model), &mut picks);
    config.model_options = picks
        .into_iter()
        .map(|(k, v)| {
            let value = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
            (k, value)
        })
        .collect();
    config
}

#[uniffi::export]
pub fn context_card(
    model: ModelInfo,
    config: ChatConfig,
    tokens: Option<u64>,
) -> Option<ContextCard> {
    let card = model_picks::context_card(&options_of(&model), &picks_of(&config), tokens)?;
    Some(ContextCard {
        long_context: card.long_context,
        short_label: card.short_label,
        window_label: card.window_label,
        threshold_label: card.threshold_label,
        stops: card.stops,
        position: card.position as u32,
        limits: card.limits,
        limit: card.limit as u32,
        warning: card.warning,
    })
}

#[uniffi::export]
pub fn pick_context(model: ModelInfo, config: ChatConfig, position: u32) -> ChatConfig {
    repick(&model, config, |options, picks| {
        model_picks::pick_context(options, picks, position as usize)
    })
}

#[uniffi::export]
pub fn pick_context_limit(model: ModelInfo, config: ChatConfig, limit: u32) -> ChatConfig {
    repick(&model, config, |options, picks| {
        model_picks::pick_context_limit(options, picks, limit as usize)
    })
}

#[uniffi::export]
pub fn toggle_long_context(model: ModelInfo, config: ChatConfig) -> ChatConfig {
    repick(&model, config, model_picks::toggle_long_context)
}

#[uniffi::export]
pub fn speed_toggle(model: ModelInfo, config: ChatConfig) -> Option<bool> {
    model_picks::speed_toggle(&options_of(&model), &picks_of(&config))
}

#[uniffi::export]
pub fn toggle_speed(model: ModelInfo, config: ChatConfig) -> ChatConfig {
    repick(&model, config, model_picks::toggle_speed)
}

#[uniffi::export]
pub fn fast_mode_on(model: ModelInfo, config: ChatConfig) -> bool {
    zeron_proto::model_options::fast_mode_on(&options_of(&model), &picks_of(&config))
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadMention {
    pub chat_id: String,
    pub title: String,
    pub link: String,
    pub status: Option<String>,
    pub project: String,
}

#[uniffi::export]
impl CoreClient {
    pub fn thread_mentions(
        &self,
        device_id: String,
        space_id: Option<String>,
        exclude: Option<String>,
        query: String,
    ) -> Vec<ThreadMention> {
        self.client
            .thread_mentions(&device_id, space_id.as_deref(), exclude.as_deref(), &query)
            .into_iter()
            .map(|t| ThreadMention {
                chat_id: t.chat_id,
                title: t.title,
                link: t.link,
                status: t.status,
                project: t.project,
            })
            .collect()
    }
}

/// A private link in a draft, drawn as the chip the sent message shows. Offsets are UTF-16.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ComposerChip {
    pub start: u32,
    pub len: u32,
    pub link: String,
    pub label: String,
    pub icon: String,
    pub says: String,
}

#[uniffi::export]
impl CoreClient {
    pub fn composer_chips(&self, text: String) -> Vec<ComposerChip> {
        let utf16 = |text: &str| text.encode_utf16().count() as u32;
        let (mut at, mut start) = (0, 0);
        crate::layout::draft_chips(&text, &self.client.workspace())
            .into_iter()
            .map(|chip| {
                start += utf16(&text[at..chip.range.start]);
                at = chip.range.start;
                let link = &text[chip.range];
                ComposerChip {
                    start,
                    len: utf16(link),
                    link: link.to_owned(),
                    label: chip.label,
                    icon: chip.icon,
                    says: chip.says,
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ModelSwitchPrompt {
    pub title: String,
    pub lead: String,
    pub body: String,
    pub confirm: String,
    pub confirm_detail: String,
    pub cancel: String,
    pub cancel_detail: String,
    pub note: String,
    pub note_hint: String,
}

impl From<zeron_proto::model_switch::ModelSwitchPrompt> for ModelSwitchPrompt {
    fn from(p: zeron_proto::model_switch::ModelSwitchPrompt) -> Self {
        Self {
            title: p.title,
            lead: p.lead,
            body: p.body,
            confirm: p.confirm,
            confirm_detail: p.confirm_detail,
            cancel: p.cancel,
            cancel_detail: p.cancel_detail,
            note: p.note,
            note_hint: p.note_hint,
        }
    }
}

#[uniffi::export]
impl CoreClient {
    pub fn model_switch_prompt(
        &self,
        chat_id: String,
        to_model: String,
        from_label: String,
        to_label: String,
    ) -> Option<ModelSwitchPrompt> {
        self.client
            .model_switch_prompt(&chat_id, &to_model, &from_label, &to_label)
            .map(Into::into)
    }

    pub fn provider_switch_prompt(
        &self,
        chat_id: String,
        from_provider: String,
        to_provider: String,
        from_model: String,
        to_model: String,
    ) -> Option<ModelSwitchPrompt> {
        self.client
            .provider_switch_prompt(
                &chat_id,
                &from_provider,
                &to_provider,
                &from_model,
                &to_model,
            )
            .map(Into::into)
    }

    pub async fn set_session_config_noted(
        &self,
        chat_id: String,
        config: ChatConfig,
        note: String,
        hint: String,
    ) -> CoreResult<()> {
        let config = config.over(self.client.session_config(&chat_id))?;
        let client = self.client.clone();
        on_runtime(async move {
            client
                .set_session_config_noted(&chat_id, &config, &note, &hint)
                .await
        })
        .await
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StatsRow {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SessionStatsView {
    pub cost: Option<String>,
    pub priced: bool,
    pub cost_note: Option<String>,
    pub tokens: String,
    pub split: Vec<StatsRow>,
    pub rows: Vec<StatsRow>,
}

#[uniffi::export]
impl SessionHandle {
    pub fn stats_view(&self, now_ms: i64) -> Option<SessionStatsView> {
        use zeron_proto::stats_view::{Cache, cost_headline, cost_note, stats_rows, token_split};
        use zeron_proto::usage::format_tokens;
        let stats = self.inner.session_stats()?;
        let cache = Cache::of(&stats, self.inner.snapshot().working, now_ms);
        let row = |label: &str, value: String| StatsRow {
            label: label.to_owned(),
            value,
        };
        Some(SessionStatsView {
            cost: cost_headline(&stats),
            priced: stats.cost_usd().is_some(),
            cost_note: cost_note(&stats),
            tokens: format!("{} tokens", format_tokens(stats.total_tokens())),
            split: token_split(&stats)
                .into_iter()
                .map(|(label, n)| row(label, format_tokens(n)))
                .collect(),
            rows: stats_rows(&stats, cache)
                .into_iter()
                .map(|(label, value)| row(label, value))
                .collect(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CompactSectionView {
    pub heading: String,
    pub note: Option<String>,
    pub rows: Vec<StatsRow>,
}

#[uniffi::export]
impl SessionHandle {
    pub fn compact_section(&self, now_ms: i64) -> Option<CompactSectionView> {
        let _ = now_ms;
        let next = self.inner.next_compaction();
        Some(CompactSectionView {
            heading: next.title,
            note: next.detail,
            rows: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CompactCommand {
    pub focus: Option<String>,
}

#[uniffi::export]
pub fn compact_command(text: String) -> Option<CompactCommand> {
    zeron_proto::app_commands::compact_focus(text.trim()).map(|focus| CompactCommand { focus })
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ResumeOffer {
    pub title: String,
    pub body: String,
}

#[uniffi::export]
impl SessionHandle {
    pub async fn compact(&self, focus: Option<String>) -> CoreResult<Option<String>> {
        let handle = self.inner.clone();
        on_runtime(async move { handle.compact(focus).await }).await
    }

    pub fn keep_full_history(&self) {
        self.inner.keep_full_history();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WorkspaceCommand {
    Model,
    New,
    Resume,
    Settings,
    Diff,
    Files,
    Terminal,
    Rename,
    Stop,
}

impl From<zeron_proto::command_catalog::WorkspaceCommand> for WorkspaceCommand {
    fn from(command: zeron_proto::command_catalog::WorkspaceCommand) -> Self {
        use zeron_proto::command_catalog::WorkspaceCommand as W;
        match command {
            W::Model => Self::Model,
            W::New => Self::New,
            W::Resume => Self::Resume,
            W::Settings => Self::Settings,
            W::Diff => Self::Diff,
            W::Files => Self::Files,
            W::Terminal => Self::Terminal,
            W::Rename => Self::Rename,
            W::Stop => Self::Stop,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct InvocationEntry {
    pub name: String,
    pub title: String,
    pub detail: String,
    pub skill: bool,
    pub insert: String,
    pub link: Option<String>,
    pub workspace_command: Option<WorkspaceCommand>,
    pub blocked: bool,
    pub terminal: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct InvocationCatalog {
    pub entries: Vec<InvocationEntry>,
    pub skill: bool,
    pub supported: bool,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct InvocationMatches {
    pub entries: Vec<InvocationEntry>,
    pub error: Option<String>,
    pub empty: Option<String>,
}

fn invocation_entry(
    candidate: zeron_proto::command_catalog::InvocationCandidate,
    references: bool,
    compact_unsupported: Option<&str>,
    claude: bool,
) -> InvocationEntry {
    use zeron_proto::command_catalog::{
        invocation_detail, invocation_insertion, skill_display_name, zeron_owned_command,
    };
    let skill = candidate.invocation.prefix() == '$';
    let insert = format!("{}{}", candidate.invocation.prefix(), candidate.name);
    let link = (!zeron_owned_command(&candidate.name) && candidate.workspace_command.is_none())
        .then(|| invocation_insertion(&candidate.invocation, references))
        .filter(|link| *link != insert);
    let blocked = compact_unsupported
        .filter(|_| candidate.name == zeron_proto::app_commands::COMPACT_COMMAND && !skill);
    let terminal = claude && zeron_proto::app_commands::terminal_only_command(&candidate);
    InvocationEntry {
        title: if skill {
            skill_display_name(&candidate.name)
        } else {
            insert.clone()
        },
        detail: blocked.map(str::to_owned).unwrap_or_else(|| {
            invocation_detail(&candidate.description, candidate.input_hint.as_deref())
        }),
        name: candidate.name,
        skill,
        insert,
        link,
        terminal,
        workspace_command: candidate.workspace_command.map(Into::into),
        blocked: blocked.is_some(),
    }
}

#[uniffi::export]
impl CoreClient {
    pub async fn invocation_catalog(
        &self,
        device_id: String,
        harness: String,
        chat_id: Option<String>,
        space_id: Option<String>,
        skill: bool,
    ) -> InvocationCatalog {
        let client = self.client.clone();
        let claude = harness == zeron_proto::HarnessId::ClaudeCode.as_str();
        let found = on_runtime(async move {
            Ok(client
                .invocation_catalog(
                    &device_id,
                    &harness,
                    chat_id.as_deref(),
                    space_id.as_deref(),
                    skill,
                )
                .await)
        })
        .await;
        match found {
            Ok(found) => InvocationCatalog {
                entries: found
                    .entries
                    .into_iter()
                    .map(|c| {
                        invocation_entry(
                            c,
                            found.references,
                            found.compact_unsupported.as_deref(),
                            claude,
                        )
                    })
                    .collect(),
                skill,
                supported: found.supported,
                warning: found.warning,
            },
            Err(_) => InvocationCatalog {
                entries: Vec::new(),
                skill,
                supported: true,
                warning: Some(
                    zeron_proto::command_catalog::catalog_error_message(
                        zeron_proto::command_catalog::CatalogFailure::Failed,
                        skill,
                    )
                    .into(),
                ),
            },
        }
    }
}

/// The phone keeps `$` skills out of the `/` menu, the desktop default.
#[uniffi::export]
pub fn filter_invocations(catalog: InvocationCatalog, query: String) -> InvocationMatches {
    let names: Vec<&str> = catalog.entries.iter().map(|e| e.name.as_str()).collect();
    let mut entries: Vec<InvocationEntry> = zeron_proto::view::filter_indices(&query, &names)
        .into_iter()
        .map(|ix| catalog.entries[ix].clone())
        .collect();
    entries.sort_by_key(|e| e.terminal);
    let empty = (entries.is_empty() && catalog.warning.is_none()).then(|| {
        zeron_proto::command_catalog::catalog_empty_message(
            catalog.skill,
            catalog.supported,
            catalog.entries.is_empty(),
            true,
        )
        .into()
    });
    InvocationMatches {
        entries,
        error: catalog.warning,
        empty,
    }
}

#[uniffi::export]
pub fn typed_workspace_command(
    catalog: InvocationCatalog,
    text: String,
) -> Option<WorkspaceCommand> {
    zeron_proto::command_catalog::workspace_command_for_text(
        &text,
        catalog
            .entries
            .iter()
            .map(|e| (e.name.as_str(), e.workspace_command)),
    )
}

/// The phone draws only the empty-draft prediction; the desktop's inline
/// remainder needs a Tab key.
#[uniffi::export]
pub fn prediction_placeholder(prediction: Option<String>, text: String) -> Option<String> {
    zeron_proto::prediction::prediction_display(prediction.as_deref(), &text)
        .0
        .map(Into::into)
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HandoffTarget {
    pub harness: String,
    pub name: String,
    pub model: String,
    pub model_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HandoffLabels {
    pub title: String,
    pub this_thread: String,
    pub new_thread: String,
    pub project: String,
    pub another_device: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MoveTarget {
    pub device_id: String,
    pub name: String,
    pub blocked: Option<String>,
}

#[uniffi::export]
pub fn handoff_labels() -> HandoffLabels {
    use zeron_proto::handoff::*;
    HandoffLabels {
        title: HAND_OFF_THREAD.into(),
        this_thread: CONTINUE_IN_THIS_THREAD.into(),
        new_thread: CONTINUE_IN_A_NEW_THREAD.into(),
        project: HAND_OFF_TO_PROJECT.into(),
        another_device: CONTINUE_ON_ANOTHER_DEVICE.into(),
    }
}

#[uniffi::export]
pub fn move_failed_message(device: String, err: String) -> String {
    zeron_proto::handoff::move_failed_message(&device, &err)
}

#[uniffi::export]
pub fn handoff_failed_message(err: String) -> String {
    zeron_proto::handoff::handoff_failed_message(&err)
}

#[uniffi::export]
impl CoreClient {
    pub async fn handoff_targets(&self, device_id: String) -> Vec<HandoffTarget> {
        let client = self.client.clone();
        on_runtime(async move { Ok(client.handoff_targets(&device_id).await) })
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| HandoffTarget {
                harness: t.harness,
                name: t.name,
                model: t.model,
                model_label: t.model_label,
            })
            .collect()
    }

    pub async fn move_targets(&self, chat_id: String) -> Vec<MoveTarget> {
        let client = self.client.clone();
        on_runtime(async move { Ok(client.move_targets(&chat_id).await) })
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| MoveTarget {
                device_id: t.device_id,
                name: t.name,
                blocked: t.blocked,
            })
            .collect()
    }

    pub async fn move_chat(
        &self,
        source_chat_id: String,
        to_device_id: String,
    ) -> CoreResult<String> {
        let client = self.client.clone();
        on_runtime(async move { client.move_chat(&source_chat_id, &to_device_id).await }).await
    }

    pub async fn cancel_move(&self, chat_id: String) -> CoreResult<()> {
        let client = self.client.clone();
        on_runtime(async move { client.cancel_move(&chat_id).await }).await
    }

    pub async fn continue_in_new_thread(
        &self,
        source_chat_id: String,
        harness: Option<String>,
        model: Option<String>,
        target_space_id: Option<String>,
    ) -> CoreResult<String> {
        let client = self.client.clone();
        on_runtime(async move {
            let target = harness.as_deref().zip(model.as_deref());
            client
                .continue_in_new_thread(&source_chat_id, target, target_space_id.as_deref())
                .await
        })
        .await
    }
}

#[uniffi::export]
impl SessionHandle {
    pub fn handoff_blocked(&self) -> bool {
        self.inner.handoff_blocked()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidechatCommand {
    pub prompt: Option<String>,
}

#[uniffi::export]
pub fn draft_command_refusal(text: String, claude_code: bool) -> Option<String> {
    zeron_proto::app_commands::draft_command_refusal(text.trim(), claude_code).map(Into::into)
}

#[uniffi::export]
pub fn sidechat_command(text: String) -> Option<SidechatCommand> {
    zeron_proto::app_commands::sidechat_prompt(text.trim()).map(|prompt| SidechatCommand { prompt })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AgentRunState {
    Working,
    Completed,
    Stopped,
    Failed,
}

impl From<zeron_proto::background::RunState> for AgentRunState {
    fn from(state: zeron_proto::background::RunState) -> Self {
        use zeron_proto::background::RunState;
        match state {
            RunState::Working => Self::Working,
            RunState::Completed => Self::Completed,
            RunState::Stopped => Self::Stopped,
            RunState::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct AgentRunRow {
    pub task_id: String,
    pub title: String,
    pub line: String,
    pub state: AgentRunState,
    pub can_stop: bool,
    pub delegated: bool,
    pub review: Option<String>,
    pub depth: u32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ShellRow {
    pub task_id: String,
    pub label: String,
    pub line: String,
    pub can_stop: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct BackgroundRosterView {
    pub title: String,
    pub summary: Option<String>,
    pub heading: String,
    pub state: AgentRunState,
    pub agents_section: String,
    pub agents: Vec<AgentRunRow>,
    pub shells_section: String,
    pub shells: Vec<ShellRow>,
}

#[uniffi::export]
impl SessionHandle {
    pub fn background_roster(&self, now_ms: i64) -> BackgroundRosterView {
        use zeron_proto::background::{
            RunState, aggregate, roster_heading, roster_summary, run_depths, shell_line,
            shells_section, stoppable, subagents_section,
        };
        let roster = self.inner.background_roster();
        let stoppable = stoppable(roster.harness);
        let review_of = |task_id: &str| {
            self.inner
                .review_snapshot()?
                .review
                .run
                .filter(|run| run.task_id.as_deref() == Some(task_id))?
                .pill_suffix()
        };
        let summary = match roster.agents.as_slice() {
            [one] => review_of(&one.part_id).map(|suffix| {
                std::iter::once(format!("{} · {suffix}", one.title))
                    .chain(roster_summary(&[], roster.shells.len()))
                    .collect::<Vec<_>>()
                    .join(" · ")
            }),
            _ => None,
        };
        BackgroundRosterView {
            title: "Agents".into(),
            summary: summary.or_else(|| roster_summary(&roster.agents, roster.shells.len())),
            heading: roster_heading(&roster.agents),
            state: if roster.shells.is_empty() {
                aggregate(&roster.agents).into()
            } else {
                RunState::Working.into()
            },
            agents_section: subagents_section(&roster.agents),
            agents: roster
                .agents
                .iter()
                .zip(run_depths(&roster.agents))
                .map(|(run, depth)| AgentRunRow {
                    task_id: run.part_id.clone(),
                    title: run.title.clone(),
                    line: run.line(roster.harness, now_ms),
                    state: run.state.into(),
                    can_stop: run.can_stop(stoppable),
                    delegated: run.delegated,
                    review: review_of(&run.part_id),
                    depth,
                })
                .collect(),
            shells_section: shells_section(roster.shells.len()),
            shells: roster
                .shells
                .iter()
                .map(|task| ShellRow {
                    task_id: task.id.clone(),
                    label: task.command.clone(),
                    line: shell_line(task, now_ms),
                    can_stop: roster.shells_stoppable,
                })
                .collect(),
        }
    }

    pub fn shell_output(&self, task_id: String) -> Vec<String> {
        self.inner.shell_output(&task_id)
    }

    pub fn watch_shell_output(&self, task_id: Option<String>) {
        self.inner.watch_shell_output(task_id);
    }

    pub async fn stop_background_run(&self, task_id: String, delegated: bool) -> CoreResult<()> {
        let handle = self.inner.clone();
        on_runtime(async move { handle.stop_background_run(&task_id, delegated).await }).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderInstanceRow {
    pub id: String,
    pub harness: String,
    pub label: String,
    pub icon_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelProvider {
    pub harness: String,
    pub instance_id: Option<String>,
}

/// `error` and `loading` stand for a list nobody knows yet.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelMenuGroup {
    pub provider: ModelProvider,
    pub account: Option<String>,
    pub models: Vec<ModelInfo>,
    pub loading: bool,
    pub error: Option<String>,
}

#[uniffi::export(with_foreign)]
pub trait ModelMenuListener: Send + Sync {
    fn on_change(&self);
}

#[derive(uniffi::Object)]
pub struct ModelMenu {
    inner: zeron_client::model_menu::ModelMenu,
}

#[uniffi::export]
impl ModelMenu {
    pub fn harnesses(&self) -> Vec<HarnessInfo> {
        self.inner.harnesses().into_iter().map(Into::into).collect()
    }

    pub fn groups(&self) -> Vec<ModelMenuGroup> {
        use zeron_client::model_menu::MenuModels;
        let row = |group: zeron_client::model_menu::MenuGroup| {
            let loading = group.models == MenuModels::Loading;
            let (models, error) = match group.models {
                MenuModels::Loading => (Vec::new(), None),
                MenuModels::Ready(models) => (models, None),
                MenuModels::Failed(why) => {
                    let why = why.unwrap_or_else(|| zeron_client::model_menu::NOT_LOADED.into());
                    (Vec::new(), Some(why))
                }
            };
            ModelMenuGroup {
                provider: ModelProvider {
                    harness: group.provider.harness,
                    instance_id: group.provider.instance_id,
                },
                account: group.account,
                models: models.into_iter().map(Into::into).collect(),
                loading,
                error,
            }
        };
        self.inner.groups().into_iter().map(row).collect()
    }

    pub fn retry(&self, provider: ModelProvider) {
        self.inner.retry(&provider.into());
    }
}

impl From<ModelProvider> for zeron_client::model_menu::ModelProvider {
    fn from(provider: ModelProvider) -> Self {
        Self {
            harness: provider.harness,
            instance_id: provider.instance_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProfileRow {
    pub id: String,
    pub name: String,
    pub line: String,
    pub active: bool,
    pub drift: Option<String>,
    pub savable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProfileMenuLabels {
    pub title: String,
    pub none: String,
    pub none_note: String,
    pub edited: String,
    pub revert: String,
    pub save: String,
    pub retry: String,
}

fn profile_rows(rows: CoreResult<Vec<zeron_client::model_menu::ProfileRow>>) -> Vec<ProfileRow> {
    rows.unwrap_or_default()
        .into_iter()
        .map(|row| ProfileRow {
            id: row.id,
            name: row.name,
            line: row.line,
            active: row.active,
            drift: row.drift,
            savable: row.savable,
        })
        .collect()
}

#[uniffi::export]
pub fn detach_draft_profile(config: ChatConfig) -> CoreResult<ChatConfig> {
    let mut config = config.try_into()?;
    zeron_proto::picker::detach_profile(&mut config);
    Ok((&config).into())
}

#[uniffi::export]
pub fn profile_menu_labels() -> ProfileMenuLabels {
    use zeron_proto::picker as p;
    ProfileMenuLabels {
        title: p::PROFILES.into(),
        none: p::NO_PROFILE.into(),
        none_note: p::NO_PROFILE_NOTE.into(),
        edited: p::EDITED.into(),
        revert: p::REVERT.into(),
        save: p::SAVE.into(),
        retry: p::RETRY.into(),
    }
}

#[uniffi::export]
impl CoreClient {
    pub async fn list_provider_instances(&self, device_id: String) -> Vec<ProviderInstanceRow> {
        let client = self.client.clone();
        on_runtime(async move { client.list_provider_instances(&device_id).await })
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|instance| ProviderInstanceRow {
                icon_path: instance.icon_path().map(str::to_owned),
                id: instance.id,
                harness: zeron_client::model_menu::harness_wire(instance.driver),
                label: instance.label,
            })
            .collect()
    }

    /// Lists `first`, then the device's agents and accounts as asked for.
    pub fn open_model_menu(
        &self,
        device_id: String,
        first: Vec<ModelProvider>,
        agents: bool,
        accounts: bool,
        listener: Arc<dyn ModelMenuListener>,
    ) -> Arc<ModelMenu> {
        let first = first.into_iter().map(Into::into).collect();
        let scope = zeron_client::model_menu::MenuScope { agents, accounts };
        let changed = move || listener.on_change();
        let inner = self
            .client
            .open_model_menu(&device_id, first, scope, changed);
        Arc::new(ModelMenu { inner })
    }

    pub fn known_models(&self, device_id: String, harness: String) -> Vec<ModelInfo> {
        let known = self.client.known_models(&device_id, &harness);
        known.into_iter().map(Into::into).collect()
    }

    pub async fn profile_rows(&self, chat_id: String) -> Vec<ProfileRow> {
        let client = self.client.clone();
        profile_rows(on_runtime(async move { client.profile_rows(&chat_id).await }).await)
    }

    pub async fn draft_profile_rows(
        &self,
        device_id: String,
        config: ChatConfig,
    ) -> Vec<ProfileRow> {
        let Ok(config) = config.try_into() else {
            return Vec::new();
        };
        let client = self.client.clone();
        profile_rows(
            on_runtime(async move { client.draft_profile_rows(&device_id, config).await }).await,
        )
    }

    pub async fn apply_draft_profile(
        &self,
        device_id: String,
        config: ChatConfig,
        profile_id: String,
    ) -> CoreResult<ChatConfig> {
        let config = config.try_into()?;
        let client = self.client.clone();
        let config = on_runtime(async move {
            client
                .apply_draft_profile(&device_id, config, &profile_id)
                .await
        })
        .await?;
        Ok((&config).into())
    }

    pub async fn save_draft_into_profile(
        &self,
        device_id: String,
        config: ChatConfig,
        profile_id: String,
    ) -> CoreResult<()> {
        let config = config.try_into()?;
        let client = self.client.clone();
        on_runtime(async move {
            client
                .save_draft_into_profile(&device_id, &config, &profile_id)
                .await
        })
        .await
    }

    pub async fn profile_switch_prompt(
        &self,
        chat_id: String,
        profile_id: String,
    ) -> CoreResult<Option<ModelSwitchPrompt>> {
        let client = self.client.clone();
        let prompt =
            on_runtime(async move { client.profile_switch_prompt(&chat_id, &profile_id).await })
                .await?;
        Ok(prompt.map(Into::into))
    }

    pub async fn apply_agent_profile(
        &self,
        chat_id: String,
        profile_id: String,
        note: Option<String>,
        hint: Option<String>,
    ) -> CoreResult<()> {
        let client = self.client.clone();
        on_runtime(async move {
            client
                .apply_agent_profile(&chat_id, &profile_id, note.zip(hint))
                .await
        })
        .await
    }

    pub fn detach_agent_profile(&self, chat_id: String) -> CoreResult<()> {
        Ok(self.client.detach_agent_profile(&chat_id)?)
    }

    pub async fn save_chat_into_profile(
        &self,
        chat_id: String,
        profile_id: String,
    ) -> CoreResult<()> {
        let client = self.client.clone();
        on_runtime(async move { client.save_chat_into_profile(&chat_id, &profile_id).await }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_lists_what_the_harness_offers_and_shows_what_it_runs() {
        use AccessMode::*;
        let modes = |offered| -> Vec<AccessMode> {
            access_modes(offered, None)
                .into_iter()
                .map(|m| m.mode)
                .collect()
        };
        assert_eq!(
            modes(None),
            [Supervised, AutoAcceptEdits, AutoReview, FullAccess]
        );
        assert_eq!(
            modes(Some(vec![AutoReview, FullAccess])),
            [AutoReview, FullAccess]
        );
        assert_eq!(modes(Some(vec![FullAccess])), [FullAccess]);
        assert_eq!(modes(Some(Vec::new())), [FullAccess]);
        assert_eq!(resolve_access(Supervised, None), Supervised);
        assert_eq!(
            resolve_access(Supervised, Some(vec![FullAccess])),
            FullAccess
        );
        assert_eq!(
            resolve_access(AutoAcceptEdits, Some(vec![Supervised, FullAccess])),
            Supervised
        );
        let labels = |offered| -> Vec<String> {
            access_modes(offered, Some(AutoReview))
                .into_iter()
                .map(|m| m.label)
                .collect()
        };
        assert_eq!(
            labels(None),
            ["Supervised", "Auto-accept edits", "Auto", "Full access"]
        );
        assert_eq!(
            resolve_access(AutoReview, Some(vec![FullAccess])),
            AutoReview
        );
        assert_eq!(
            labels(Some(vec![FullAccess])),
            ["Auto unavailable", "Full access"]
        );
    }

    #[test]
    fn zerons_own_resume_is_not_tagged_terminal() {
        use zeron_proto::command_catalog::{InvocationCandidate, WorkspaceCommand as W};
        let entry = |name: &str, workspace_command| {
            invocation_entry(
                InvocationCandidate {
                    workspace_command,
                    name: name.into(),
                    description: String::new(),
                    input_hint: None,
                    invocation: zeron_proto::invocation::Invocation::Command { name: name.into() },
                },
                false,
                None,
                true,
            )
        };
        assert!(entry("status", None).terminal);
        assert!(entry("resume", None).terminal);
        assert!(!entry("resume", Some(W::Resume)).terminal);
    }
}
