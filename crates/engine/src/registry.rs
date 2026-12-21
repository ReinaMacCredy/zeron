use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use zeron_harness::{Harness, HarnessError, LaunchOverrides, mock::MockHarness};
use zeron_proto::{
    AccessMode, AgentEvent, DoneStatus, HarnessId, Model, ModelCatalog, ProviderInstance,
    ReasoningLevel, SteeringMode,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessDescriptor {
    pub id: HarnessId,
    pub name: String,
    pub supports_steering: bool,
    pub steering_mode: SteeringMode,
    pub reasoning_levels: Vec<ReasoningLevel>,
    #[serde(default = "default_installed")]
    pub installed: bool,
    #[serde(default)]
    pub can_install: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub access_modes: Vec<AccessMode>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_plan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub probe_inconclusive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe_retry_after_ms: Option<u64>,
}

impl HarnessDescriptor {
    pub fn steers_mid_turn(&self) -> bool {
        self.supports_steering && self.steering_mode == SteeringMode::StepBoundary
    }
}

fn default_installed() -> bool {
    true
}

fn auto_enabled(id: HarnessId) -> bool {
    id != HarnessId::Mock
}

pub fn descriptor_enabled(descriptor: &HarnessDescriptor) -> bool {
    descriptor
        .enabled
        .unwrap_or_else(|| descriptor.installed && auto_enabled(descriptor.id))
}

fn describe(harness: &dyn Harness) -> HarnessDescriptor {
    HarnessDescriptor {
        id: harness.id(),
        name: harness.display_name().to_string(),
        supports_steering: harness.supports_steering(),
        steering_mode: harness.steering_mode(),
        reasoning_levels: harness.reasoning_levels().to_vec(),
        installed: harness.installed(),
        can_install: false,
        enabled: None,
        access_modes: harness.access_modes().to_vec(),
        supports_plan: harness.supports_plan(),
        icon: None,
        probe_inconclusive: false,
        probe_retry_after_ms: None,
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct HarnessPrefsFile {
    disabled: Vec<HarnessId>,
    titles: TitleSettings,
    advisor: AdvisorSettings,
    predictions: PredictionSettings,
    delegation: DelegationSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    supervisor: Option<serde_json::Value>,
    #[serde(alias = "idleCompaction")]
    compaction: CompactionSettings,
    tools: zeron_proto::tools::ToolSettings,
    review: Option<crate::review::ReviewSettings>,
    routing: crate::routing::RoutingSettings,
    sidebar: zeron_proto::SidebarSettings,
    system_prompt: String,
    seen_models: Vec<SeenModels>,
    /// Harnesses the user turned Code Mode on for.
    code_mode_on: Vec<HarnessId>,
    zeron_mcp_only_on: Vec<HarnessId>,
    /// Harnesses that stay on the login in use when it runs out.
    account_switch_off: Vec<HarnessId>,
    #[serde(skip_serializing)]
    enabled: Option<Vec<HarnessId>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SeenModels {
    harness: Option<HarnessId>,
    ids: Vec<String>,
    arrived: Vec<ArrivedModel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ArrivedModel {
    id: String,
    at_ms: i64,
}

const NEW_MODEL_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Per-device automatic session title preferences.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TitleSettings {
    pub harness: Option<HarnessId>,
    pub model: Option<String>,
}

/// Zeron's `advisor` tool for harnesses without a native one (Claude Code has its own).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AdvisorSettings {
    pub enabled: bool,
    pub harness: Option<HarnessId>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PredictionSettings {
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DelegationSettings {
    pub max_depth: u32,
    pub max_running_children: u32,
}

impl Default for DelegationSettings {
    fn default() -> Self {
        Self {
            max_depth: 2,
            max_running_children: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CompactionSettings {
    pub enabled: bool,
    pub min_tokens: u64,
    /// 0 turns the nudge off.
    pub nudge_tokens: u64,
    pub missions: bool,
    pub before_resume: bool,
}

impl Default for CompactionSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            min_tokens: 100_000,
            nudge_tokens: 150_000,
            missions: true,
            before_resume: true,
        }
    }
}

/// Per-device native subagent preferences (Settings → Providers).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NativeSubagentSettings {
    pub switchable: Vec<HarnessId>,
    pub off: Vec<HarnessId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ZeronMcpOnlySettings {
    pub supported: Vec<HarnessId>,
    pub on: Vec<HarnessId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CodeModeSettings {
    pub supported: Vec<HarnessId>,
    pub enabled: Vec<HarnessId>,
}

/// Harnesses that move to another signed-in account when the one in use hits its limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountSwitchSettings {
    pub supported: Vec<HarnessId>,
    pub on: Vec<HarnessId>,
}

type Factory = Box<dyn Fn() -> Result<Arc<dyn Harness>, HarnessError> + Send + Sync>;
type InstalledProbe = Box<dyn Fn() -> bool + Send + Sync>;

pub const CLOUD_HARNESS_IDS: &[HarnessId] = &[
    HarnessId::Codex,
    HarnessId::ClaudeCode,
    HarnessId::Cursor,
    HarnessId::Devin,
    HarnessId::Grok,
    HarnessId::Hermes,
    HarnessId::Fx,
    HarnessId::Pi,
    HarnessId::Opencode,
    HarnessId::Antigravity,
    HarnessId::Muse,
];

const RUN_ENVIRONMENT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

#[async_trait::async_trait]
pub trait RunEnvironment: Send + Sync {
    async fn prepare(
        &self,
        harness: HarnessId,
        chat_id: Option<&str>,
        request: &mut zeron_proto::RunRequest,
    ) -> Result<(), String>;

    async fn credential(&self, _harness: HarnessId, _chat_id: Option<&str>) -> Option<String> {
        None
    }

    async fn record_usage(
        &self,
        _harness: HarnessId,
        _credential: &str,
        _windows: Vec<zeron_proto::AgentUsageWindow>,
        _plan_label: Option<String>,
    ) {
    }
}

enum Slot {
    Ready(Arc<dyn Harness>),
    Lazy {
        descriptor: HarnessDescriptor,
        installed: InstalledProbe,
        factory: Factory,
    },
}

pub struct HarnessRegistry {
    pub(crate) installs: crate::rpc::Installations,
    slots: Mutex<HashMap<HarnessId, Slot>>,
    instances: Mutex<HashMap<String, (ProviderInstance, Arc<dyn Harness>)>>,
    order: Mutex<Vec<HarnessId>>,
    prefs: Mutex<HarnessPrefsFile>,
    prefs_path: Mutex<Option<PathBuf>>,
    gates: Mutex<HashMap<HarnessId, Arc<tokio::sync::RwLock<()>>>>,
    pending_updates: Mutex<std::collections::HashSet<HarnessId>>,
    update_generation: tokio::sync::watch::Sender<u64>,
    run_environment: Mutex<Option<Arc<dyn RunEnvironment>>>,
    run_environment_ready: tokio::sync::watch::Sender<bool>,
    account_environment: Mutex<Option<Arc<dyn RunEnvironment>>>,
    commit_credit: std::sync::OnceLock<Arc<crate::commit_credit::CommitCredit>>,
    catalog_publisher: std::sync::OnceLock<Arc<dyn CatalogPublisher>>,
    cloud_choices: std::sync::OnceLock<Box<CloudChoices>>,
}

type CloudChoices = dyn Fn(HarnessId) -> zeron_doc::CloudAgentChoices + Send + Sync;

pub trait CatalogPublisher: Send + Sync {
    fn prepared(&self, harness: HarnessId, env: &std::collections::BTreeMap<String, String>);
}

impl Default for HarnessRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl HarnessRegistry {
    pub async fn discover_models(
        &self,
        id: HarnessId,
    ) -> Result<Vec<zeron_proto::Model>, HarnessError> {
        let lease = Arc::new(self.execution_lease(id).await);
        self.discover_models_with_lease(id, lease).await
    }

    pub async fn discover_catalog(
        &self,
        id: HarnessId,
    ) -> Result<zeron_harness::ModelCatalog, HarnessError> {
        let lease = Arc::new(self.execution_lease(id).await);
        let harness = self.resolve(id)?;
        tokio::spawn(async move {
            let _lease = lease;
            harness.model_catalog(true).await
        })
        .await
        .map_err(|error| HarnessError::Protocol(format!("model discovery task failed: {error}")))?
    }

    pub(crate) async fn discover_models_with_lease(
        &self,
        id: HarnessId,
        lease: Arc<tokio::sync::OwnedRwLockReadGuard<()>>,
    ) -> Result<Vec<zeron_proto::Model>, HarnessError> {
        models_with_lease(self.resolve(id)?, lease).await
    }

    pub async fn discover_commands(
        &self,
        harness: Arc<dyn Harness>,
        cwd: &Path,
    ) -> Result<Vec<zeron_proto::SlashCommand>, HarnessError> {
        let cwd = cwd.to_owned();
        let lease = self.execution_lease(harness.id()).await;
        tokio::spawn(async move {
            let _lease = lease;
            harness.commands_for(&cwd).await
        })
        .await
        .map_err(|error| {
            HarnessError::Protocol(format!("command discovery task failed: {error}"))
        })?
    }

    pub async fn discover_tool_inventory(
        &self,
        id: HarnessId,
        cwd: &Path,
    ) -> Result<zeron_proto::tools::HarnessToolInventory, HarnessError> {
        let cwd = cwd.to_owned();
        let lease = self.execution_lease(id).await;
        let harness = self.resolve(id)?;
        tokio::spawn(async move {
            let _lease = lease;
            harness.tool_inventory(&cwd).await
        })
        .await
        .map_err(|error| HarnessError::Protocol(format!("tool discovery task failed: {error}")))?
    }

    pub async fn discover_skills(
        &self,
        harness: Arc<dyn Harness>,
        cwd: &Path,
    ) -> Result<Option<Vec<zeron_proto::invocation::Skill>>, HarnessError> {
        let cwd = cwd.to_owned();
        let lease = self.execution_lease(harness.id()).await;
        tokio::spawn(async move {
            // Retain the read lease through the adapter's deadline and cleanup,
            // even when the requesting RPC is dropped.
            let _lease = lease;
            harness.skills(&cwd).await
        })
        .await
        .map_err(|error| HarnessError::Protocol(format!("skill discovery task failed: {error}")))?
    }

    pub fn new() -> Self {
        let (update_generation, _) = tokio::sync::watch::channel(0);
        Self {
            installs: Default::default(),
            slots: Mutex::new(HashMap::new()),
            instances: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            prefs: Mutex::new(HarnessPrefsFile::default()),
            prefs_path: Mutex::new(None),
            gates: Mutex::new(HashMap::new()),
            pending_updates: Mutex::new(std::collections::HashSet::new()),
            update_generation,
            run_environment: Mutex::new(None),
            run_environment_ready: tokio::sync::watch::channel(true).0,
            account_environment: Mutex::new(None),
            commit_credit: std::sync::OnceLock::new(),
            catalog_publisher: std::sync::OnceLock::new(),
            cloud_choices: std::sync::OnceLock::new(),
        }
    }

    pub fn set_run_environment(&self, environment: Arc<dyn RunEnvironment>) {
        *self
            .run_environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(environment);
        self.run_environment_ready.send_replace(true);
    }

    pub fn expect_run_environment(&self) {
        self.run_environment_ready.send_replace(false);
    }

    pub fn set_account_environment(&self, environment: Arc<dyn RunEnvironment>) {
        *self
            .account_environment
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(environment);
    }

    fn environments(&self) -> Vec<Arc<dyn RunEnvironment>> {
        [&self.run_environment, &self.account_environment]
            .into_iter()
            .filter_map(|slot| slot.lock().unwrap_or_else(PoisonError::into_inner).clone())
            .collect()
    }

    pub fn set_commit_credit(&self, credit: Arc<crate::commit_credit::CommitCredit>) {
        let _ = self.commit_credit.set(credit);
    }

    pub fn commit_credit(&self) -> Option<&Arc<crate::commit_credit::CommitCredit>> {
        self.commit_credit.get()
    }

    pub async fn prepare_run(
        &self,
        harness: HarnessId,
        chat_id: Option<&str>,
        request: &mut zeron_proto::RunRequest,
    ) -> Result<(), String> {
        let mut ready = self.run_environment_ready.subscribe();
        if tokio::time::timeout(RUN_ENVIRONMENT_WAIT, ready.wait_for(|ready| *ready))
            .await
            .is_err()
        {
            return Err("This machine's agent logins aren't ready yet. Send again in a moment.".into());
        }
        for environment in self.environments() {
            environment.prepare(harness, chat_id, request).await?;
        }
        if let Some(credit) = self.commit_credit.get() {
            credit.apply(&mut request.env);
        }
        if let Some(publisher) = self.catalog_publisher.get() {
            publisher.prepared(harness, &request.env);
        }
        Ok(())
    }

    pub fn set_catalog_publisher(&self, publisher: Arc<dyn CatalogPublisher>) {
        let _ = self.catalog_publisher.set(publisher);
    }

    pub fn follow_cloud_choices(&self, choices: impl Fn(HarnessId) -> zeron_doc::CloudAgentChoices + Send + Sync + 'static) {
        let _ = self.cloud_choices.set(Box::new(choices));
    }

    fn cloud_choice(&self, id: HarnessId, choice: zeron_doc::CloudAgentChoice) -> Option<Option<bool>> {
        self.cloud_choices.get().map(|choices| choices(id).get(choice))
    }

    pub async fn run_credential(
        &self,
        harness: HarnessId,
        chat_id: Option<&str>,
    ) -> Option<String> {
        for environment in self.environments() {
            if let Some(credential) = environment.credential(harness, chat_id).await {
                return Some(credential);
            }
        }
        None
    }

    pub async fn record_plan_usage(
        &self,
        harness: HarnessId,
        credential: &str,
        windows: Vec<zeron_proto::AgentUsageWindow>,
        plan_label: Option<String>,
    ) {
        for environment in self.environments() {
            environment
                .record_usage(harness, credential, windows.clone(), plan_label.clone())
                .await;
        }
    }

    pub fn is_registered(&self, id: HarnessId) -> bool {
        self.slots().contains_key(&id)
    }

    fn retain(&self, keep: impl Fn(HarnessId) -> bool) {
        self.slots().retain(|id, _| keep(*id));
        self.order().retain(|id| keep(*id));
    }

    fn gate(&self, id: HarnessId) -> Arc<tokio::sync::RwLock<()>> {
        self.gates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id)
            .or_insert_with(|| Arc::new(tokio::sync::RwLock::new(())))
            .clone()
    }

    pub async fn execution_lease(&self, id: HarnessId) -> tokio::sync::OwnedRwLockReadGuard<()> {
        let mut updates = self.update_generation.subscribe();
        loop {
            if self.update_pending(id) {
                let _ = updates.changed().await;
                continue;
            }
            let lease = self.gate(id).read_owned().await;
            if !self.update_pending(id) {
                return lease;
            }
            drop(lease);
        }
    }

    pub async fn update_lease(&self, id: HarnessId) -> tokio::sync::OwnedRwLockWriteGuard<()> {
        self.gate(id).write_owned().await
    }

    pub fn try_update_lease(&self, id: HarnessId) -> Option<tokio::sync::OwnedRwLockWriteGuard<()>> {
        self.gate(id).try_write_owned().ok()
    }

    pub fn begin_update(&self, id: HarnessId) {
        self.pending_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
    }

    pub fn end_update(&self, id: HarnessId) {
        self.pending_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        self.update_generation
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    pub fn update_pending(&self, id: HarnessId) -> bool {
        self.pending_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&id)
    }

    pub(crate) fn while_update_clear<T>(
        &self,
        id: HarnessId,
        action: impl FnOnce() -> T,
    ) -> Option<T> {
        let pending = self
            .pending_updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if pending.contains(&id) {
            None
        } else {
            Some(action())
        }
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<HarnessId, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn order(&self) -> MutexGuard<'_, Vec<HarnessId>> {
        self.order.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn registered(&self) -> Vec<HarnessId> {
        self.order().clone()
    }

    fn chosen_or(&self, prefs: impl FnOnce(&HarnessPrefsFile) -> Vec<HarnessId>) -> Vec<HarnessId> {
        match self.cloud_choices.get() {
            Some(_) => self.registered(),
            None => prefs(&self.prefs()),
        }
    }

    fn prefs(&self) -> MutexGuard<'_, HarnessPrefsFile> {
        self.prefs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn load_prefs(&self, data_dir: &Path) {
        let path = data_dir.join("harness-prefs.json");
        let loaded = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<HarnessPrefsFile>(&text).ok())
            .unwrap_or_default();
        *self.prefs() = loaded;
        *self
            .prefs_path
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(path);
        self.migrate_legacy_prefs();
        self.adopt_ui_review_settings(data_dir);
    }

    /// Review settings lived in ui-settings.json before the engine owned them.
    fn adopt_ui_review_settings(&self, data_dir: &Path) {
        if self.prefs().review.is_some() {
            return;
        }
        let Some(ui) = std::fs::read_to_string(data_dir.join("ui-settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        else {
            return;
        };
        let reviewer = ui
            .get("reviewReviewer")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok());
        let instructions = ui.get("reviewInstructions").and_then(|v| v.as_str());
        if reviewer.is_none() && instructions.is_none() {
            return;
        }
        self.prefs().review = Some(crate::review::ReviewSettings {
            reviewer: reviewer.unwrap_or_default(),
            instructions: instructions.unwrap_or_default().to_string(),
        });
        self.persist_prefs();
    }

    fn migrate_legacy_prefs(&self) {
        let legacy = { self.prefs().enabled.take() };
        let Some(legacy) = legacy else { return };
        let registered: Vec<HarnessId> = self.order().iter().copied().collect();
        let disabled: Vec<HarnessId> = registered
            .into_iter()
            .filter(|id| auto_enabled(*id) && !legacy.contains(id))
            .collect();
        self.prefs().disabled = disabled;
        self.persist_prefs();
    }

    pub fn ids(&self) -> Vec<HarnessId> {
        self.order().clone()
    }

    /// What this device offers: every harness whose CLI is FOUND, minus the
    /// user's explicit opt-outs. Enablement follows detection, so installing
    /// an agent is all it takes for it to appear in the composer.
    pub fn enabled_set(&self) -> Vec<HarnessId> {
        let registered: Vec<HarnessId> = self.order().iter().copied().collect();
        let disabled = self.prefs().disabled.clone();
        registered
            .into_iter()
            .filter(|id| auto_enabled(*id) && !disabled.contains(id) && self.installed_for(*id))
            .collect()
    }

    /// Whether this device's CLI probe passes for `id` (no spawn, no resolve).
    pub(crate) fn installed_for(&self, id: HarnessId) -> bool {
        match self.slots().get(&id) {
            Some(Slot::Ready(harness)) => harness.installed(),
            Some(Slot::Lazy { installed, .. }) => installed(),
            None => false,
        }
    }

    pub fn set_enabled(&self, id: HarnessId, on: bool) -> Result<(), String> {
        if !self.slots().contains_key(&id) {
            return Err(format!("unknown harness {id:?}"));
        }
        if on && !auto_enabled(id) {
            return Err(format!("{id:?} cannot be enabled from Settings"));
        }
        if on && !self.installed_for(id) {
            return Err(format!("{id:?} CLI is not installed on this device"));
        }
        let enabled = self.enabled_set();
        match (on, enabled.contains(&id)) {
            (true, false) => {
                let mut prefs = self.prefs();
                prefs.disabled.retain(|h| *h != id);
            }
            (false, true) => {
                if enabled.len() == 1 {
                    return Err("cannot disable the last enabled harness".into());
                }
                let mut prefs = self.prefs();
                prefs.disabled.push(id);
            }
            _ => return Ok(()),
        }
        self.persist_prefs();
        Ok(())
    }

    fn persist_prefs(&self) {
        let Some(path) = self
            .prefs_path
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        let json = match serde_json::to_string_pretty(&*self.prefs()) {
            Ok(json) => json,
            Err(err) => {
                tracing::warn!(error = %err, "harness-prefs serialize failed");
                return;
            }
        };
        let tmp = path.with_extension("json.tmp");
        if let Err(err) = std::fs::write(&tmp, json).and_then(|()| std::fs::rename(&tmp, &path)) {
            tracing::warn!(error = %err, "harness-prefs save failed");
        }
    }

    pub fn title_settings(&self) -> TitleSettings {
        self.prefs().titles.clone()
    }

    pub fn set_title_settings(&self, mut settings: TitleSettings) -> Result<(), String> {
        if let Some(id) = settings.harness {
            if !zeron_harness::supports_titles(id) || !self.enabled_set().contains(&id) {
                return Err("Choose an enabled harness that supports title generation".into());
            }
        } else if settings.model.is_some() {
            return Err("Choose a title harness before choosing a model".into());
        }
        settings.model = settings.model.filter(|model| !model.trim().is_empty());
        self.prefs().titles = settings;
        self.persist_prefs();
        Ok(())
    }

    pub fn advisor_settings(&self) -> AdvisorSettings {
        self.prefs().advisor.clone()
    }

    pub fn set_advisor_settings(&self, mut settings: AdvisorSettings) -> Result<(), String> {
        if let Some(id) = settings.harness {
            if !zeron_harness::one_shot_by_default(id) || !self.enabled_set().contains(&id) {
                return Err("Choose an enabled agent that can answer as the advisor".into());
            }
        } else if settings.model.is_some() {
            return Err("Choose the advisor's agent before choosing a model".into());
        }
        settings.model = settings.model.filter(|model| !model.trim().is_empty());
        self.prefs().advisor = settings;
        self.persist_prefs();
        Ok(())
    }

    /// Whether a chat on `harness` gets Zeron's `advisor` tool.
    pub fn advisor_on_for(&self, harness: Option<HarnessId>) -> bool {
        harness.is_some_and(|harness| harness != HarnessId::ClaudeCode) && self.prefs().advisor.enabled
    }

    pub fn prediction_settings(&self) -> PredictionSettings {
        self.prefs().predictions.clone()
    }

    pub fn set_prediction_settings(&self, settings: PredictionSettings) {
        self.prefs().predictions = settings;
        self.persist_prefs();
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        self.prefs_path
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|path| path.parent().map(Path::to_path_buf))
    }

    pub fn delegation_settings(&self) -> DelegationSettings {
        self.prefs().delegation
    }

    pub fn set_delegation_settings(&self, settings: DelegationSettings) -> Result<(), String> {
        if settings.max_depth == 0 || settings.max_running_children == 0 {
            return Err("Delegation limits must be at least 1".into());
        }
        self.prefs().delegation = settings;
        self.persist_prefs();
        Ok(())
    }

    pub fn routing_settings(&self) -> crate::routing::RoutingSettings {
        self.prefs().routing.clone()
    }

    pub fn set_routing_settings(
        &self,
        settings: crate::routing::RoutingSettings,
    ) -> Result<(), String> {
        for target in settings.targets() {
            crate::routing::check_target(target, |id| self.slots().contains_key(&id))?;
        }
        self.prefs().routing = settings;
        self.persist_prefs();
        Ok(())
    }

    pub fn compaction_settings(&self) -> CompactionSettings {
        self.prefs().compaction.clone()
    }

    pub fn set_compaction_settings(&self, settings: CompactionSettings) -> Result<(), String> {
        if settings.min_tokens == 0 {
            return Err("Compaction thresholds are out of range".into());
        }
        self.prefs().compaction = settings;
        self.persist_prefs();
        Ok(())
    }

    pub fn sidebar_settings(&self) -> zeron_proto::SidebarSettings {
        self.prefs().sidebar
    }

    pub fn system_prompt(&self) -> String {
        self.prefs().system_prompt.clone()
    }

    pub fn set_system_prompt(&self, prompt: &str) -> Result<(), String> {
        let prompt = prompt.trim();
        if prompt.chars().count() > crate::agent_profiles::MAX_INSTRUCTIONS_CHARS {
            return Err(format!(
                "The system prompt must not exceed {} characters",
                crate::agent_profiles::MAX_INSTRUCTIONS_CHARS
            ));
        }
        self.prefs().system_prompt = prompt.to_string();
        self.persist_prefs();
        Ok(())
    }

    pub fn review_settings(&self) -> crate::review::ReviewSettings {
        self.prefs().review.clone().unwrap_or_default()
    }

    pub fn set_review_settings(
        &self,
        settings: crate::review::ReviewSettings,
    ) -> Result<(), String> {
        if settings.instructions.chars().count() > crate::agent_profiles::MAX_INSTRUCTIONS_CHARS {
            return Err(format!(
                "Review instructions must not exceed {} characters",
                crate::agent_profiles::MAX_INSTRUCTIONS_CHARS
            ));
        }
        self.prefs().review = Some(crate::review::ReviewSettings {
            instructions: settings.instructions.trim().to_string(),
            ..settings
        });
        self.persist_prefs();
        Ok(())
    }

    pub fn tool_settings(&self) -> zeron_proto::tools::ToolSettings {
        self.prefs().tools.clone()
    }

    pub fn tool_settings_state(
        &self,
        devices_on: bool,
        chat_disabled: &[String],
        chat_harness: Option<HarnessId>,
        may_tandem: bool,
    ) -> zeron_proto::tools::ToolSettingsState {
        let also_off: &[zeron_proto::tools::ToolGroup] = if devices_on {
            &[]
        } else {
            &[zeron_proto::tools::ToolGroup::Devices]
        };
        let mut state = self.tool_settings().for_chat(chat_disabled).state(also_off);
        state.settings = self.tool_settings();
        if !self.advisor_on_for(chat_harness) {
            state.disabled.push(zeron_proto::ADVISOR_TOOL.to_owned());
        }
        // Not by whether the mode is on: an agent keeps the tool list its session opened with.
        if !may_tandem {
            for tool in [zeron_proto::tandem::HANDOFF_TOOL, zeron_proto::tandem::RETURN_TOOL] {
                if !state.disabled.iter().any(|name| name == tool) {
                    state.disabled.push(tool.to_owned());
                }
            }
        }
        state
    }

    pub fn set_tool_settings(&self, settings: zeron_proto::tools::ToolSettings) {
        self.prefs().tools = settings;
        self.persist_prefs();
    }

    /// The first listing for a harness seeds silently; otherwise every model
    /// on a fresh install would read as new.
    pub fn model_catalog(
        &self,
        harness: HarnessId,
        models: Vec<Model>,
        now_ms: i64,
    ) -> ModelCatalog {
        let mut prefs = self.prefs();
        let (new_ids, announce_ids, changed) = match prefs
            .seen_models
            .iter_mut()
            .find(|entry| entry.harness == Some(harness))
        {
            Some(entry) => {
                let announce_ids: Vec<String> = models
                    .iter()
                    .map(|model| &model.id)
                    .filter(|id| !entry.ids.contains(id))
                    .cloned()
                    .collect();
                // Ids the listing dropped stay: a model returning after a
                // failed probe is not news.
                entry.ids.extend(announce_ids.iter().cloned());
                let before = entry.arrived.len();
                entry
                    .arrived
                    .retain(|arrived| now_ms - arrived.at_ms < NEW_MODEL_WINDOW_MS);
                let pruned = entry.arrived.len() != before;
                entry
                    .arrived
                    .extend(announce_ids.iter().map(|id| ArrivedModel {
                        id: id.clone(),
                        at_ms: now_ms,
                    }));
                let new_ids = models
                    .iter()
                    .map(|model| &model.id)
                    .filter(|id| entry.arrived.iter().any(|arrived| &arrived.id == *id))
                    .cloned()
                    .collect();
                let changed = pruned || !announce_ids.is_empty();
                (new_ids, announce_ids, changed)
            }
            None => {
                prefs.seen_models.push(SeenModels {
                    harness: Some(harness),
                    ids: models.iter().map(|model| model.id.clone()).collect(),
                    arrived: Vec::new(),
                });
                (Vec::new(), Vec::new(), true)
            }
        };
        drop(prefs);
        if changed {
            self.persist_prefs();
        }
        ModelCatalog {
            models,
            new_ids,
            announce_ids,
        }
    }

    /// Whether runs of `id` keep the provider's own subagent tools: off only
    /// under the routing native policy Off, for a driver that can launch
    /// without them.
    pub fn native_subagents(&self, id: HarnessId) -> bool {
        !(zeron_harness::switches_native_subagents(id) && self.native_subagents_off(id))
    }

    fn native_subagents_off(&self, id: HarnessId) -> bool {
        match self.cloud_choice(id, zeron_doc::CloudAgentChoice::NativeSubagents) {
            Some(on) => on == Some(false),
            None => self.prefs().routing.native == crate::routing::NativePolicy::Off,
        }
    }

    pub fn native_subagent_settings(&self) -> NativeSubagentSettings {
        let switchable: Vec<HarnessId> = self
            .order()
            .iter()
            .copied()
            .filter(|id| zeron_harness::switches_native_subagents(*id))
            .collect();
        let off = switchable
            .iter()
            .copied()
            .filter(|id| !self.native_subagents(*id))
            .collect();
        NativeSubagentSettings { switchable, off }
    }

    /// The upstream per-harness switch, kept as a view of the routing native
    /// policy so there is one setting: off sets the policy to Off, on puts
    /// back the default.
    pub fn set_native_subagents(&self, id: HarnessId, on: bool) -> Result<(), String> {
        if !zeron_harness::switches_native_subagents(id) {
            return Err(format!("{id:?} has no native subagents to turn off"));
        }
        {
            let mut prefs = self.prefs();
            let off = prefs.routing.native == crate::routing::NativePolicy::Off;
            prefs.routing.native = match (on, off) {
                (true, true) => crate::routing::NativePolicy::default(),
                (false, false) => crate::routing::NativePolicy::Off,
                _ => return Ok(()),
            };
        }
        self.persist_prefs();
        Ok(())
    }

    pub fn code_mode(&self, id: HarnessId) -> bool {
        zeron_harness::supports_code_mode(id)
            && match self.cloud_choice(id, zeron_doc::CloudAgentChoice::CodeMode) {
                Some(on) => on == Some(true),
                None => self.prefs().code_mode_on.contains(&id),
            }
    }

    pub fn code_mode_settings(&self) -> CodeModeSettings {
        let registered: Vec<HarnessId> = self.order().iter().copied().collect();
        CodeModeSettings {
            supported: registered
                .into_iter()
                .filter(|id| zeron_harness::supports_code_mode(*id))
                .collect(),
            enabled: self
                .chosen_or(|prefs| prefs.code_mode_on.clone())
                .into_iter()
                .filter(|id| self.code_mode(*id))
                .collect(),
        }
    }

    pub fn set_code_mode(&self, id: HarnessId, on: bool) -> Result<(), String> {
        if !zeron_harness::supports_code_mode(id) {
            return Err(format!("{id:?} does not support Code Mode"));
        }
        {
            let mut prefs = self.prefs();
            match (on, prefs.code_mode_on.contains(&id)) {
                (true, false) => prefs.code_mode_on.push(id),
                (false, true) => prefs.code_mode_on.retain(|h| *h != id),
                _ => return Ok(()),
            }
        }
        self.persist_prefs();
        Ok(())
    }

    pub fn account_switch(&self, id: HarnessId) -> bool {
        id == HarnessId::Codex && !self.prefs().account_switch_off.contains(&id)
    }

    pub fn account_switch_settings(&self) -> AccountSwitchSettings {
        AccountSwitchSettings {
            supported: vec![HarnessId::Codex],
            on: [HarnessId::Codex]
                .into_iter()
                .filter(|id| self.account_switch(*id))
                .collect(),
        }
    }

    pub fn set_account_switch(&self, id: HarnessId, on: bool) -> Result<(), String> {
        if id != HarnessId::Codex {
            return Err(format!("{} can't switch accounts by itself", id.display_name()));
        }
        {
            let mut prefs = self.prefs();
            prefs.account_switch_off.retain(|h| *h != id);
            if !on {
                prefs.account_switch_off.push(id);
            }
        }
        self.persist_prefs();
        Ok(())
    }

    pub fn zeron_mcp_only(&self, id: HarnessId) -> bool {
        zeron_harness::supports_zeron_mcp_only(id)
            && match self.cloud_choice(id, zeron_doc::CloudAgentChoice::ZeronMcpOnly) {
                Some(on) => on == Some(true),
                None => self.prefs().zeron_mcp_only_on.contains(&id),
            }
    }

    pub fn zeron_mcp_only_settings(&self) -> ZeronMcpOnlySettings {
        let supported: Vec<HarnessId> = self
            .order()
            .iter()
            .copied()
            .filter(|id| zeron_harness::supports_zeron_mcp_only(*id))
            .collect();
        let on = self
            .chosen_or(|prefs| prefs.zeron_mcp_only_on.clone())
            .into_iter()
            .filter(|id| self.zeron_mcp_only(*id))
            .collect();
        ZeronMcpOnlySettings { supported, on }
    }

    pub fn set_zeron_mcp_only(&self, id: HarnessId, on: bool) -> Result<(), String> {
        if !zeron_harness::supports_zeron_mcp_only(id) {
            return Err(format!("{id:?} can't hide its own MCP servers"));
        }
        {
            let mut prefs = self.prefs();
            match (on, prefs.zeron_mcp_only_on.contains(&id)) {
                (true, false) => prefs.zeron_mcp_only_on.push(id),
                (false, true) => prefs.zeron_mcp_only_on.retain(|h| *h != id),
                _ => return Ok(()),
            }
        }
        self.persist_prefs();
        Ok(())
    }

    pub fn register(&self, harness: Arc<dyn Harness>) {
        let id = harness.id();
        if self.slots().insert(id, Slot::Ready(harness)).is_none() {
            self.order().push(id);
        }
    }

    pub fn register_lazy(
        &self,
        descriptor: HarnessDescriptor,
        installed: InstalledProbe,
        factory: Factory,
    ) {
        let id = descriptor.id;
        if self
            .slots()
            .insert(
                id,
                Slot::Lazy {
                    descriptor,
                    installed,
                    factory,
                },
            )
            .is_none()
        {
            self.order().push(id);
        }
    }

    pub fn register_registry_agent(&self, record: &zeron_harness::acp_registry::Record) {
        let Some(agent) = zeron_proto::RegistryAgent::new(&record.id) else {
            return;
        };
        let name = record.name.clone();
        let harness = zeron_harness::AcpHarness::registry(agent, &name);
        let descriptor = HarnessDescriptor {
            icon: record.icon_svg.clone(),
            ..describe(&harness)
        };
        let id = descriptor.id;
        let slot = Slot::Lazy {
            descriptor,
            installed: Box::new(move || zeron_harness::acp_registry::installed(agent)),
            factory: Box::new(move || {
                Ok(Arc::new(zeron_harness::AcpHarness::registry(agent, &name)) as Arc<dyn Harness>)
            }),
        };
        if self.slots().insert(id, slot).is_none() {
            self.order().push(id);
        }
    }

    pub fn unregister(&self, id: HarnessId) {
        if id.registry().is_none() {
            return;
        }
        self.slots().remove(&id);
        self.order().retain(|h| *h != id);
        let changed = {
            let mut prefs = self.prefs();
            let before =
                prefs.disabled.len() + prefs.code_mode_on.len() + prefs.zeron_mcp_only_on.len();
            prefs.disabled.retain(|h| *h != id);
            prefs.code_mode_on.retain(|h| *h != id);
            prefs.zeron_mcp_only_on.retain(|h| *h != id);
            before
                != prefs.disabled.len() + prefs.code_mode_on.len() + prefs.zeron_mcp_only_on.len()
        };
        if changed {
            self.persist_prefs();
        }
    }

    pub fn descriptors_for(&self, include_registry: bool) -> Vec<HarnessDescriptor> {
        let mut list = self.descriptors();
        if !include_registry {
            list.retain(|d| d.id.registry().is_none());
        }
        list
    }

    pub fn resolve(&self, id: HarnessId) -> Result<Arc<dyn Harness>, HarnessError> {
        let mut slots = self.slots();
        match slots.get(&id) {
            Some(Slot::Ready(harness)) => Ok(harness.clone()),
            Some(Slot::Lazy { factory, .. }) => {
                let harness = factory()?;
                slots.insert(id, Slot::Ready(harness.clone()));
                Ok(harness)
            }
            None => Err(HarnessError::NotInstalled(format!("{id:?}"))),
        }
    }

    pub(crate) fn resolve_instance(
        &self,
        instance: &ProviderInstance,
        data_dir: &Path,
    ) -> Result<Arc<dyn Harness>, crate::EngineError> {
        let mut instances = self
            .instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((cached, harness)) = instances.get(&instance.id)
            && crate::provider_instances::same_launch(cached, instance)
        {
            return Ok(harness.clone());
        }
        let harness: Arc<dyn Harness> = match instance.driver {
            driver if crate::provider_instances::runs_over_acp(driver) => {
                Arc::new(crate::provider_instances::acp_harness(instance, data_dir)?)
            }
            driver => {
                let launch = crate::provider_instances::launch_overrides(instance, data_dir)?;
                native_instance(driver, launch).map_err(|reason| {
                    crate::EngineError::Other(format!(
                        "Provider instance '{}': {reason}",
                        instance.id
                    ))
                })?
            }
        };
        instances.insert(instance.id.clone(), (instance.clone(), harness.clone()));
        Ok(harness)
    }

    #[cfg(test)]
    pub(crate) fn register_instance(&self, instance: ProviderInstance, harness: Arc<dyn Harness>) {
        self.instances
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(instance.id.clone(), (instance, harness));
    }

    /// Installed and enabled harnesses a child may run on; the mock only under `ZERON_HARNESS=mock`.
    pub fn offered(&self) -> Vec<HarnessDescriptor> {
        let mock = std::env::var("ZERON_HARNESS").is_ok_and(|v| v.trim() == "mock");
        self.descriptors()
            .into_iter()
            .filter(|d| {
                d.installed
                    && (descriptor_enabled(d) || (mock && d.id == HarnessId::Mock))
                    && (mock || d.id != HarnessId::Mock)
            })
            .collect()
    }

    /// Catalog for `ListHarnesses` — never forces a lazy resolve.
    pub fn descriptors(&self) -> Vec<HarnessDescriptor> {
        let disabled = self.prefs().disabled.clone();
        let slots = self.slots();
        self.order()
            .iter()
            .filter_map(|id| {
                let shell_ready_before = zeron_harness::shell_env::has_snapshot();
                let mut descriptor = match slots.get(id) {
                    Some(Slot::Ready(harness)) => describe(harness.as_ref()),
                    Some(Slot::Lazy {
                        descriptor,
                        installed,
                        ..
                    }) => HarnessDescriptor {
                        installed: installed(),
                        ..descriptor.clone()
                    },
                    None => return None,
                };
                let allowed = auto_enabled(*id) && !disabled.contains(id);
                let mut probe_retry_after_ms = None;
                if !descriptor.installed && allowed {
                    let retry_after = zeron_harness::shell_env::retry_after_ms();
                    if retry_after.is_none()
                        && !shell_ready_before
                        && zeron_harness::shell_env::has_snapshot()
                    {
                        descriptor.installed = match slots.get(id) {
                            Some(Slot::Ready(harness)) => harness.installed(),
                            Some(Slot::Lazy { installed, .. }) => installed(),
                            None => false,
                        };
                    } else {
                        probe_retry_after_ms = retry_after;
                    }
                }
                descriptor.enabled = Some(allowed && descriptor.installed);
                descriptor.probe_inconclusive =
                    !descriptor.installed && allowed && probe_retry_after_ms.is_some();
                descriptor.probe_retry_after_ms =
                    descriptor.probe_inconclusive.then_some(probe_retry_after_ms).flatten();
                descriptor.can_install = zeron_harness::install::can_install(*id);
                if descriptor.icon.is_none()
                    && let Some(agent) = id.registry()
                {
                    descriptor.icon =
                        zeron_harness::acp_registry::record(agent).and_then(|r| r.icon_svg);
                }
                Some(descriptor)
            })
            .collect()
    }
}

fn native_instance(driver: HarnessId, launch: LaunchOverrides) -> Result<Arc<dyn Harness>, String> {
    let name = driver.display_name();
    Ok(match driver {
        HarnessId::ClaudeCode => Arc::new(zeron_harness::ClaudeHarness::new().with_launch(launch)),
        HarnessId::Codex => Arc::new(zeron_harness::CodexHarness::new().with_launch(launch)),
        HarnessId::Pi => Arc::new(zeron_harness::PiHarness::new().with_launch(launch)),
        HarnessId::Opencode => Arc::new(zeron_harness::OpencodeHarness::new().with_launch(launch)),
        HarnessId::Cursor => Arc::new(zeron_harness::CursorHarness::new().with_launch(launch)),
        _ => return Err(format!("{name} does not run as a provider instance yet")),
    })
}

pub(crate) async fn models_with_lease(
    harness: Arc<dyn Harness>,
    lease: Arc<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Vec<zeron_proto::Model>, HarnessError> {
    tokio::spawn(async move {
        // An RPC cancellation must not drop the gate before the probe's
        // own deadline and child cleanup finish.
        let _lease = lease;
        harness.models().await
    })
    .await
    .map_err(|error| HarnessError::Protocol(format!("model discovery task failed: {error}")))?
}

/// The production registry for this engine's platform (see
/// [`registry_for_platform`]).
pub fn default_registry() -> HarnessRegistry {
    registry_for_platform(&crate::runner::device_platform())
}

pub fn registry_for_platform(platform: &str) -> HarnessRegistry {
    let registry = full_registry();
    if platform == zeron_proto::CLOUD_PLATFORM {
        registry.retain(|id| id == HarnessId::Mock || CLOUD_HARNESS_IDS.contains(&id));
    }
    registry
}

fn full_registry() -> HarnessRegistry {
    zeron_harness::shell_env::prewarm();
    let registry = HarnessRegistry::new();
    registry.register(Arc::new(MockHarness {
        script: vec![
            AgentEvent::TextDelta {
                text: "## Streaming pipeline\n\nEvery turn flows through the same path:\n\n".into(),
            },
            AgentEvent::TextDelta {
                text: "1. **Doc command** — the composer queues a durable `run` entry\n2. **Host executor** — the chat's host device marks it processed, then dispatches\n3. **Fold** — events fold into parts and diff into the Loro doc every 120ms\n\n".into(),
            },
            AgentEvent::ToolCall {
                id: "mock-tool-1".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "cargo test --workspace".into(),
                },
            },
            AgentEvent::ToolResult {
                id: "mock-tool-1".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
            AgentEvent::ToolCall {
                id: "mock-tool-2".into(),
                call: zeron_proto::ToolCall::Exec {
                    command: "git log -5 --oneline --decorate && git merge-base HEAD origin/main"
                        .into(),
                },
            },
            AgentEvent::ToolResult {
                id: "mock-tool-2".into(),
                is_error: false,
                output: None,
                diff: None,
                preview_paths: Vec::new(),
                image_payloads: Vec::new(),
                exit_code: None,
            },
            AgentEvent::TextDelta {
                text: "The `SegmentWriter` appends into `LoroText` so the oplog stays RLE-merged:\n\n```rust\nfolded = fold_event_into_parts(&folded, &event);\nwriter.sync(&folded)?; // 120ms coalesced commits\n```\n\nSynced to every device through the session room. *Mock harness reporting in.*".into(),
            },
            AgentEvent::Done {
                status: DoneStatus::Completed,
                result: None,
                error: None,
                session_id: None,
            },
        ],
    }));
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::ClaudeCode,
            name: "Claude Code".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: vec![
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
                ReasoningLevel::XHigh,
                ReasoningLevel::Max,
            ],
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: AccessMode::ALL.to_vec(),
            supports_plan: true,
        },
        Box::new(|| zeron_harness::ClaudeHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::ClaudeHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Codex,
            name: "Codex".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: vec![
                ReasoningLevel::Minimal,
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
                ReasoningLevel::XHigh,
                ReasoningLevel::Max,
                ReasoningLevel::Ultra,
                ReasoningLevel::Persistent,
            ],
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: AccessMode::ALL.to_vec(),
            supports_plan: true,
        },
        Box::new(|| zeron_harness::CodexHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::CodexHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Cursor,
            name: "Cursor".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::CursorHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::CursorHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Devin,
            name: "Devin".into(),
            supports_steering: true,
            steering_mode: SteeringMode::TurnBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::AcpHarness::devin().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::AcpHarness::devin()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Grok,
            name: "Grok".into(),
            supports_steering: true,
            steering_mode: SteeringMode::TurnBoundary,
            reasoning_levels: vec![
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
            ],
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::AutoReview, AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::AcpHarness::grok().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::AcpHarness::grok()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Hermes,
            name: "Hermes".into(),
            supports_steering: true,
            steering_mode: SteeringMode::TurnBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::AcpHarness::hermes().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::AcpHarness::hermes()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Fx,
            name: "fx".into(),
            supports_steering: true,
            steering_mode: SteeringMode::TurnBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::Supervised, AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::AcpHarness::fx().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::AcpHarness::fx()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Pi,
            name: "Pi".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::PiHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::PiHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
            probe_retry_after_ms: None,
            id: HarnessId::Omp,
            name: "Oh My Pi".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::OmpHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::OmpHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Opencode,
            name: "OpenCode".into(),
            supports_steering: true,
            steering_mode: SteeringMode::TurnBoundary,
            reasoning_levels: vec![
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
                ReasoningLevel::XHigh,
                ReasoningLevel::Max,
            ],
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: AccessMode::ALL.to_vec(),
            supports_plan: true,
        },
        Box::new(|| zeron_harness::OpencodeHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::OpencodeHarness::new()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Antigravity,
            name: "Antigravity".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: AccessMode::ALL.to_vec(),
            supports_plan: false,
        },
        Box::new(|| zeron_harness::AcpHarness::antigravity().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::AcpHarness::antigravity()) as Arc<dyn Harness>)),
    );
    registry.register_lazy(
        HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Muse,
            name: "Muse Code".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: None,
            access_modes: vec![AccessMode::Supervised, AccessMode::FullAccess],
            supports_plan: false,
        },
        Box::new(|| zeron_harness::MuseHarness::new().installed()),
        Box::new(|| Ok(Arc::new(zeron_harness::MuseHarness::new()) as Arc<dyn Harness>)),
    );
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> Model {
        Model {
            default: false,
            id: id.into(),
            label: id.into(),
            provider: None,
            description: None,
            reasoning_levels: Vec::new(),
            options: Vec::new(),
        }
    }

    #[test]
    fn new_models_announce_once_and_stay_new_for_the_window() {
        let registry = HarnessRegistry::new();
        let list = |ids: &[&str]| ids.iter().map(|id| model(id)).collect::<Vec<_>>();
        let day = 24 * 60 * 60 * 1000;

        let seeded = registry.model_catalog(
            HarnessId::ClaudeCode,
            list(&["claude-opus-5", "claude-sonnet-5"]),
            0,
        );
        assert!(seeded.new_ids.is_empty() && seeded.announce_ids.is_empty());

        let current = ["claude-opus-5-5", "claude-opus-5", "claude-sonnet-5"];
        let arrived = registry.model_catalog(HarnessId::ClaudeCode, list(&current), day);
        assert_eq!(arrived.announce_ids, vec!["claude-opus-5-5".to_string()]);
        assert_eq!(arrived.new_ids, vec!["claude-opus-5-5".to_string()]);

        // Reopening the picker must not clear the badge or re-announce.
        let reopened = registry.model_catalog(HarnessId::ClaudeCode, list(&current), 3 * day);
        assert!(reopened.announce_ids.is_empty());
        assert_eq!(reopened.new_ids, vec!["claude-opus-5-5".to_string()]);

        let expired = registry.model_catalog(HarnessId::ClaudeCode, list(&current), 9 * day);
        assert!(expired.new_ids.is_empty() && expired.announce_ids.is_empty());

        // A model the listing drops and later restores is not news again.
        registry.model_catalog(HarnessId::ClaudeCode, list(&["claude-opus-5-5"]), 10 * day);
        let restored = registry.model_catalog(HarnessId::ClaudeCode, list(&current), 10 * day);
        assert!(restored.announce_ids.is_empty());

        // Newness is tracked per harness, so another agent still seeds.
        let other = registry.model_catalog(HarnessId::Codex, list(&["gpt-6"]), 10 * day);
        assert!(other.new_ids.is_empty() && other.announce_ids.is_empty());
    }

    #[test]
    fn mid_turn_steering_requires_support_and_a_step_boundary() {
        let mut descriptor = HarnessDescriptor {
            icon: None,
            probe_inconclusive: false,
        probe_retry_after_ms: None,
            id: HarnessId::Mock,
            name: "Mock".into(),
            supports_steering: true,
            steering_mode: SteeringMode::StepBoundary,
            reasoning_levels: Vec::new(),
            installed: true,
            can_install: false,
            enabled: Some(true),
            access_modes: Vec::new(),
            supports_plan: false,
        };
        assert!(descriptor.steers_mid_turn());

        descriptor.steering_mode = SteeringMode::TurnBoundary;
        assert!(!descriptor.steers_mid_turn());

        descriptor.steering_mode = SteeringMode::StepBoundary;
        descriptor.supports_steering = false;
        assert!(!descriptor.steers_mid_turn());
    }

    #[test]
    fn lazy_slot_lists_without_resolving() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let registry = HarnessRegistry::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        registry.register_lazy(
            HarnessDescriptor {
                icon: None,
                probe_inconclusive: false,
        probe_retry_after_ms: None,
                id: HarnessId::Mock,
                name: "Lazy Mock".into(),
                supports_steering: true,
                steering_mode: SteeringMode::StepBoundary,
                reasoning_levels: vec![],
                installed: true,
                can_install: false,
                enabled: None,
                access_modes: Vec::new(),
                supports_plan: false,
            },
            Box::new(|| false),
            Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                Err(HarnessError::NotInstalled("nope".into()))
            }),
        );
        let listed = registry.descriptors();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Lazy Mock");
        assert!(!listed[0].installed);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "listing must not force a resolve"
        );
        assert!(registry.resolve(HarnessId::Mock).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn lazy_descriptors_offer_the_modes_their_harness_honors() {
        let registry = full_registry();
        for described in registry.descriptors() {
            let harness = registry.resolve(described.id).unwrap();
            assert_eq!(
                (described.access_modes.as_slice(), described.supports_plan),
                (harness.access_modes(), harness.supports_plan()),
                "{:?}",
                described.id
            );
        }
    }

    #[test]
    fn default_registry_lists_mock_claude_codex_and_grok_slots() {
        let registry = default_registry();
        let ids: Vec<HarnessId> = registry.descriptors().iter().map(|d| d.id).collect();
        assert_eq!(
            ids,
            vec![
                HarnessId::Mock,
                HarnessId::ClaudeCode,
                HarnessId::Codex,
                HarnessId::Cursor,
                HarnessId::Devin,
                HarnessId::Grok,
                HarnessId::Hermes,
                HarnessId::Fx,
                HarnessId::Pi,
                HarnessId::Omp,
                HarnessId::Opencode,
                HarnessId::Antigravity,
                HarnessId::Muse
            ]
        );
        assert!(registry.resolve(HarnessId::Mock).is_ok());
        assert!(registry.resolve(HarnessId::ClaudeCode).is_ok());
        let codex = registry.resolve(HarnessId::Codex).unwrap();
        assert_eq!(codex.id(), HarnessId::Codex);
        let grok = registry.resolve(HarnessId::Grok).unwrap();
        assert_eq!(grok.id(), HarnessId::Grok);
        assert_eq!(grok.display_name(), "Grok");
        assert_eq!(grok.steering_mode(), SteeringMode::StepBoundary);
        assert_eq!(
            grok.reasoning_levels(),
            &[
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High
            ]
        );
        assert_eq!(
            grok.access_modes(),
            &[AccessMode::AutoReview, AccessMode::FullAccess]
        );
        let cursor = registry.resolve(HarnessId::Cursor).unwrap();
        assert_eq!(cursor.id(), HarnessId::Cursor);
        assert_eq!(cursor.display_name(), "Cursor");
        assert_eq!(cursor.steering_mode(), SteeringMode::StepBoundary);
        assert!(cursor.reasoning_levels().is_empty());
        let devin = registry.resolve(HarnessId::Devin).unwrap();
        assert_eq!(devin.id(), HarnessId::Devin);
        assert_eq!(devin.display_name(), "Devin");
        assert_eq!(devin.steering_mode(), SteeringMode::StepBoundary);
        assert!(devin.reasoning_levels().is_empty());
        let hermes = registry.resolve(HarnessId::Hermes).unwrap();
        assert_eq!(hermes.id(), HarnessId::Hermes);
        assert_eq!(hermes.display_name(), "Hermes");
        assert_eq!(hermes.steering_mode(), SteeringMode::TurnBoundary);
        assert!(hermes.reasoning_levels().is_empty());
        let opencode = registry.resolve(HarnessId::Opencode).unwrap();
        assert_eq!(opencode.id(), HarnessId::Opencode);
        assert_eq!(opencode.display_name(), "OpenCode");
        assert_eq!(opencode.steering_mode(), SteeringMode::StepBoundary);
        assert_eq!(
            opencode.reasoning_levels(),
            &[
                ReasoningLevel::Low,
                ReasoningLevel::Medium,
                ReasoningLevel::High,
                ReasoningLevel::XHigh,
                ReasoningLevel::Max,
            ]
        );
        let antigravity = registry.resolve(HarnessId::Antigravity).unwrap();
        assert_eq!(antigravity.id(), HarnessId::Antigravity);
        assert_eq!(antigravity.display_name(), "Antigravity");
        assert_eq!(antigravity.steering_mode(), SteeringMode::StepBoundary);
        assert!(antigravity.reasoning_levels().is_empty());
        let pi = registry.resolve(HarnessId::Pi).unwrap();
        assert_eq!(pi.id(), HarnessId::Pi);
        assert_eq!(pi.display_name(), "Pi");
        assert_eq!(pi.steering_mode(), SteeringMode::StepBoundary);
        assert!(pi.reasoning_levels().is_empty());
        let omp = registry.resolve(HarnessId::Omp).unwrap();
        assert_eq!(omp.id(), HarnessId::Omp);
        assert_eq!(omp.display_name(), "Oh My Pi");
        assert_eq!(omp.steering_mode(), SteeringMode::StepBoundary);
        assert!(omp.reasoning_levels().is_empty());
    }

    #[test]
    fn descriptor_without_new_fields_parses_with_fallbacks() {
        let parse = |id: &str| -> HarnessDescriptor {
            serde_json::from_str(&format!(
                r#"{{
                    "id": "{id}",
                    "name": "x",
                    "supportsSteering": true,
                    "steeringMode": "step-boundary",
                    "reasoningLevels": []
                }}"#
            ))
            .unwrap()
        };
        let claude = parse("claude-code");
        assert!(claude.installed);
        assert!(!claude.can_install);
        assert_eq!(claude.enabled, None);
        assert!(descriptor_enabled(&claude));
        let missing = HarnessDescriptor {
            installed: false,
            can_install: false,
            ..parse("grok")
        };
        assert!(!descriptor_enabled(&missing));
    }

    fn test_slot(registry: &HarnessRegistry, id: HarnessId, installed: bool) {
        registry.register_lazy(
            HarnessDescriptor {
                icon: None,
                probe_inconclusive: false,
        probe_retry_after_ms: None,
                id,
                name: format!("{id:?}"),
                supports_steering: true,
                steering_mode: SteeringMode::StepBoundary,
                reasoning_levels: vec![],
                installed: true,
                can_install: false,
                enabled: None,
                access_modes: Vec::new(),
                supports_plan: false,
            },
            Box::new(move || installed),
            Box::new(|| Err(HarnessError::NotInstalled("test slot".into()))),
        );
    }

    #[test]
    fn a_chats_tool_set_narrows_the_global_one_and_keeps_its_settings() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        let mut global = zeron_proto::tools::ToolSettings::default();
        global.set_tool("html_render", false);
        registry.set_tool_settings(global.clone());
        let chat = vec!["mcp__zeron__ask_user".to_owned(), "WebFetch".to_owned()];
        let state = registry.tool_settings_state(false, &chat, None, false);
        assert_eq!(
            state.settings, global,
            "Settings > Tools shows the global switches"
        );
        assert!(state.disabled.iter().any(|t| t == "html_render"));
        assert!(state.disabled.iter().any(|t| t == "ask_user"));
        assert!(
            state.disabled.iter().any(|t| t == "device_list"),
            "agent access off"
        );
        assert!(!state.disabled.iter().any(|t| t == "WebFetch"));
        assert!(
            !registry
                .tool_settings_state(true, &[], None, false)
                .disabled
                .iter()
                .any(|t| t == "device_list")
        );
    }

    #[test]
    fn enablement_stamps_guards_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        test_slot(&registry, HarnessId::Grok, true);
        test_slot(&registry, HarnessId::Hermes, false);

        let flags: Vec<(HarnessId, Option<bool>)> = registry
            .descriptors()
            .into_iter()
            .map(|d| (d.id, d.enabled))
            .collect();
        assert_eq!(
            flags,
            vec![
                (HarnessId::ClaudeCode, Some(true)),
                (HarnessId::Codex, Some(true)),
                (HarnessId::Grok, Some(true)),
                (HarnessId::Hermes, Some(false)),
            ]
        );

        assert!(registry.set_enabled(HarnessId::Hermes, true).is_err());
        assert!(registry.set_enabled(HarnessId::Pi, true).is_err());
        assert!(registry.set_enabled(HarnessId::Mock, true).is_err());
        registry.set_enabled(HarnessId::Grok, true).unwrap();
        registry.set_enabled(HarnessId::Grok, true).unwrap();
        registry.set_enabled(HarnessId::Codex, false).unwrap();
        registry.set_enabled(HarnessId::ClaudeCode, false).unwrap();
        assert!(registry.set_enabled(HarnessId::Grok, false).is_err());
        assert_eq!(registry.enabled_set(), vec![HarnessId::Grok]);

        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        test_slot(&reloaded, HarnessId::ClaudeCode, true);
        test_slot(&reloaded, HarnessId::Codex, true);
        test_slot(&reloaded, HarnessId::Grok, true);
        assert_eq!(reloaded.enabled_set(), vec![HarnessId::Grok]);
    }

    #[test]
    fn newly_found_harnesses_enable_themselves_without_reviving_opt_outs() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        let found = Arc::new(AtomicBool::new(false));
        let probe = Arc::clone(&found);
        registry.register_lazy(
            HarnessDescriptor {
                icon: None,
                probe_inconclusive: false,
        probe_retry_after_ms: None,
                id: HarnessId::Grok,
                name: "Grok".into(),
                supports_steering: true,
                steering_mode: SteeringMode::TurnBoundary,
                reasoning_levels: vec![],
                installed: true,
                can_install: false,
                enabled: None,
                access_modes: Vec::new(),
                supports_plan: false,
            },
            Box::new(move || probe.load(Ordering::SeqCst)),
            Box::new(|| Err(HarnessError::NotInstalled("test slot".into()))),
        );
        registry.set_enabled(HarnessId::Codex, false).unwrap();
        assert_eq!(registry.enabled_set(), vec![HarnessId::ClaudeCode]);

        found.store(true, Ordering::SeqCst);
        assert_eq!(
            registry.enabled_set(),
            vec![HarnessId::ClaudeCode, HarnessId::Grok]
        );
        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        test_slot(&reloaded, HarnessId::ClaudeCode, true);
        test_slot(&reloaded, HarnessId::Codex, true);
        test_slot(&reloaded, HarnessId::Grok, true);
        assert_eq!(
            reloaded.enabled_set(),
            vec![HarnessId::ClaudeCode, HarnessId::Grok]
        );
    }

    #[test]
    fn antigravity_detection_ignores_legacy_opt_in_and_preserves_opt_out() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Antigravity, true);
        let prefs: HarnessPrefsFile =
            serde_json::from_str(r#"{"optedIn":["antigravity"],"disabled":["antigravity"]}"#)
                .unwrap();
        *registry.prefs() = prefs;
        assert_eq!(registry.enabled_set(), vec![HarnessId::ClaudeCode]);

        registry.set_enabled(HarnessId::Antigravity, true).unwrap();
        let both = vec![HarnessId::ClaudeCode, HarnessId::Antigravity];
        assert_eq!(registry.enabled_set(), both);

        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        test_slot(&reloaded, HarnessId::ClaudeCode, true);
        test_slot(&reloaded, HarnessId::Antigravity, true);
        assert_eq!(reloaded.enabled_set(), both);

        reloaded.set_enabled(HarnessId::Antigravity, false).unwrap();
        assert_eq!(reloaded.enabled_set(), vec![HarnessId::ClaudeCode]);
    }

    #[cfg(unix)]
    #[test]
    fn antigravity_detection_subprocess() {
        let Ok(expected) = std::env::var("ZERON_TEST_AGY_INSTALLED") else {
            return;
        };
        let registry = HarnessRegistry::new();
        let data = tempfile::tempdir().unwrap();
        registry.load_prefs(data.path());
        registry.register(Arc::new(zeron_harness::AcpHarness::antigravity()));
        let expected = expected == "true";
        assert_eq!(registry.descriptors()[0].installed, expected);
        assert_eq!(
            registry.enabled_set().contains(&HarnessId::Antigravity),
            expected
        );
        assert_eq!(descriptor_enabled(&registry.descriptors()[0]), expected);
    }

    #[cfg(unix)]
    #[test]
    fn antigravity_server_path_controls_detection_and_enablement() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let cli = bin.join("agy");
        std::fs::write(&cli, "#!/bin/sh\nexit 91\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        let server = bin.join("agy_acp_server.par");
        for installed in [false, true] {
            if installed {
                std::fs::write(&server, "#!/bin/sh\nexit 91\n").unwrap();
                std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "registry::tests::antigravity_detection_subprocess",
                    "--nocapture",
                ])
                .env("HOME", home.path())
                .env("PATH", &bin)
                .env_remove("ANTIGRAVITY_ACP_EXECUTABLE")
                .env_remove("ZERON_ADAPTERS_DIR")
                .env_remove("ZERON_DATA_DIR")
                .env("ZERON_NO_LOGIN_SHELL", "1")
                .env("ZERON_TEST_AGY_INSTALLED", installed.to_string())
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }

    #[test]
    fn detection_never_enables_the_mock() {
        let registry = default_registry();
        let enabled = registry.enabled_set();
        assert!(!enabled.contains(&HarnessId::Mock), "{enabled:?}");
        let mock = registry
            .descriptors()
            .into_iter()
            .find(|d| d.id == HarnessId::Mock)
            .expect("mock slot");
        assert!(mock.installed);
        assert_eq!(mock.enabled, Some(false));
    }

    #[test]
    fn legacy_allow_list_migrates_to_opt_outs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("harness-prefs.json"),
            r#"{ "enabled": ["claude-code"] }"#,
        )
        .unwrap();
        let registry = HarnessRegistry::new();
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        test_slot(&registry, HarnessId::Grok, true);
        registry.load_prefs(dir.path());
        assert_eq!(registry.enabled_set(), vec![HarnessId::ClaudeCode]);

        let text = std::fs::read_to_string(dir.path().join("harness-prefs.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(json.get("enabled").is_none(), "{text}");
        assert!(json.get("supervisor").is_none(), "{text}");
        assert!(text.contains("codex") && text.contains("grok"), "{text}");
        test_slot(&registry, HarnessId::Cursor, true);
        assert_eq!(
            registry.enabled_set(),
            vec![HarnessId::ClaudeCode, HarnessId::Cursor]
        );
    }

    #[test]
    fn routing_settings_persist_and_refuse_unknown_harnesses() {
        use crate::routing::{Role, RoleRoute, RoutingSettings};
        let dir = tempfile::tempdir().unwrap();
        let supervisor = serde_json::json!({ "decideForMe": true, "heartbeatMinutes": 30 });
        std::fs::write(
            dir.path().join("harness-prefs.json"),
            serde_json::json!({ "supervisor": supervisor }).to_string(),
        )
        .unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::Codex, true);
        let target = |harness| {
            RoleRoute::Target(zeron_proto::RouteTarget {
                harness,
                model: Some("gpt-6-luna".into()),
                reasoning: None,
            })
        };
        let mut settings = RoutingSettings::default();
        settings.roles.insert(Role::Worker, target(HarnessId::Grok));
        assert!(registry.set_routing_settings(settings.clone()).is_err());
        settings
            .roles
            .insert(Role::Worker, target(HarnessId::Codex));
        registry.set_routing_settings(settings.clone()).unwrap();

        let written = std::fs::read_to_string(dir.path().join("harness-prefs.json")).unwrap();
        let written: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(written["routing"]["roles"]["worker"]["harness"], "codex");
        assert_eq!(written["supervisor"], supervisor);
        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        assert_eq!(reloaded.routing_settings(), settings);
    }

    #[test]
    fn machine_without_clis_enables_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, false);
        test_slot(&registry, HarnessId::Codex, false);

        assert_eq!(registry.enabled_set(), Vec::<HarnessId>::new());
        registry.set_enabled(HarnessId::Codex, false).unwrap();
        registry.set_enabled(HarnessId::ClaudeCode, false).unwrap();
        assert_eq!(registry.enabled_set(), Vec::<HarnessId>::new());

        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        assert_eq!(reloaded.enabled_set(), Vec::<HarnessId>::new());
    }

    #[test]
    fn codex_lazy_descriptor_matches_resolved_harness() {
        let registry = default_registry();
        let before = registry
            .descriptors()
            .into_iter()
            .find(|d| d.id == HarnessId::Codex)
            .unwrap();
        registry.resolve(HarnessId::Codex).unwrap();
        let after = registry
            .descriptors()
            .into_iter()
            .find(|d| d.id == HarnessId::Codex)
            .unwrap();
        assert_eq!(before.name, after.name);
        assert_eq!(before.supports_steering, after.supports_steering);
        assert_eq!(before.steering_mode, after.steering_mode);
        assert_eq!(before.reasoning_levels, after.reasoning_levels);
    }

    #[test]
    fn native_subagents_switch_off_per_harness_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        test_slot(&registry, HarnessId::Opencode, true);
        assert!(registry.native_subagents(HarnessId::ClaudeCode));
        assert_eq!(
            registry.native_subagent_settings().switchable,
            vec![HarnessId::ClaudeCode]
        );
        assert!(
            registry
                .set_native_subagents(HarnessId::Codex, false)
                .is_err()
        );

        registry
            .set_native_subagents(HarnessId::ClaudeCode, false)
            .unwrap();
        registry
            .set_native_subagents(HarnessId::ClaudeCode, false)
            .unwrap();
        assert!(
            registry
                .set_native_subagents(HarnessId::Opencode, false)
                .is_err()
        );
        assert!(!registry.native_subagents(HarnessId::ClaudeCode));
        assert!(registry.native_subagents(HarnessId::Codex));

        // One setting: the switch is the routing native policy.
        assert_eq!(
            registry.routing_settings().native,
            crate::routing::NativePolicy::Off
        );
        assert!(registry.native_subagents(HarnessId::Opencode));

        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        test_slot(&reloaded, HarnessId::ClaudeCode, true);
        assert_eq!(
            reloaded.native_subagent_settings().off,
            vec![HarnessId::ClaudeCode]
        );
        reloaded
            .set_native_subagents(HarnessId::ClaudeCode, true)
            .unwrap();
        assert!(reloaded.native_subagents(HarnessId::ClaudeCode));
        assert_eq!(
            reloaded.routing_settings().native,
            crate::routing::NativePolicy::default()
        );
    }

    #[test]
    fn zeron_mcp_only_is_off_until_turned_on_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        test_slot(&registry, HarnessId::Opencode, true);

        assert!(!registry.zeron_mcp_only(HarnessId::Codex));
        let settings = registry.zeron_mcp_only_settings();
        assert_eq!(settings.supported, vec![HarnessId::ClaudeCode, HarnessId::Codex]);
        assert!(settings.on.is_empty());

        assert!(registry.set_zeron_mcp_only(HarnessId::Opencode, true).is_err());

        registry.set_zeron_mcp_only(HarnessId::Codex, true).unwrap();
        registry.set_zeron_mcp_only(HarnessId::Codex, true).unwrap();
        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        test_slot(&reloaded, HarnessId::ClaudeCode, true);
        test_slot(&reloaded, HarnessId::Codex, true);
        assert!(reloaded.zeron_mcp_only(HarnessId::Codex));
        assert!(!reloaded.zeron_mcp_only(HarnessId::ClaudeCode));
        assert_eq!(reloaded.zeron_mcp_only_settings().on, vec![HarnessId::Codex]);

        reloaded.set_zeron_mcp_only(HarnessId::Codex, false).unwrap();
        assert!(!reloaded.zeron_mcp_only(HarnessId::Codex));

        *reloaded.prefs() = serde_json::from_str(r#"{"zeronMcpOnlyOn":["opencode"]}"#).unwrap();
        assert!(!reloaded.zeron_mcp_only(HarnessId::Opencode));
        assert!(reloaded.zeron_mcp_only_settings().on.is_empty());
    }

    #[test]
    fn a_cloud_machine_runs_each_agent_as_chosen_for_cloud_not_as_its_prefs_say() {
        use zeron_doc::CloudAgentChoices;
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        registry.set_code_mode(HarnessId::Codex, true).unwrap();
        registry.set_zeron_mcp_only(HarnessId::ClaudeCode, true).unwrap();
        registry.follow_cloud_choices(|harness| match harness {
            HarnessId::Codex => CloudAgentChoices {
                zeron_mcp_only: Some(true),
                code_mode: Some(false),
                native_subagents: None,
            },
            HarnessId::ClaudeCode => CloudAgentChoices {
                native_subagents: Some(false),
                ..Default::default()
            },
            _ => CloudAgentChoices::default(),
        });
        assert!(registry.zeron_mcp_only(HarnessId::Codex));
        assert!(!registry.code_mode(HarnessId::Codex));
        assert!(!registry.zeron_mcp_only(HarnessId::ClaudeCode));
        assert!(!registry.native_subagents(HarnessId::ClaudeCode));
        assert!(registry.native_subagents(HarnessId::Codex));
        assert_eq!(registry.zeron_mcp_only_settings().on, vec![HarnessId::Codex]);
        assert!(registry.code_mode_settings().enabled.is_empty());
        assert_eq!(registry.native_subagent_settings().off, vec![HarnessId::ClaudeCode]);
    }

    #[test]
    fn code_mode_switches_on_per_harness_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        test_slot(&registry, HarnessId::ClaudeCode, true);
        test_slot(&registry, HarnessId::Codex, true);
        test_slot(&registry, HarnessId::Muse, true);
        test_slot(&registry, HarnessId::Opencode, true);
        assert!(!registry.code_mode(HarnessId::ClaudeCode));
        assert!(!registry.code_mode(HarnessId::Codex));
        assert!(!registry.code_mode(HarnessId::Muse));
        assert_eq!(
            registry.code_mode_settings().supported,
            vec![HarnessId::ClaudeCode, HarnessId::Codex, HarnessId::Muse]
        );
        assert!(registry.code_mode_settings().enabled.is_empty());

        // Unsupported harnesses are refused.
        assert!(registry.set_code_mode(HarnessId::Opencode, true).is_err());

        registry.set_code_mode(HarnessId::Codex, true).unwrap();
        registry.set_code_mode(HarnessId::Codex, true).unwrap();
        registry.set_code_mode(HarnessId::Muse, true).unwrap();
        registry.set_code_mode(HarnessId::ClaudeCode, true).unwrap();
        assert!(registry.code_mode(HarnessId::Codex));
        assert!(registry.code_mode(HarnessId::Muse));
        assert!(registry.code_mode(HarnessId::ClaudeCode));

        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        assert_eq!(
            reloaded.code_mode_settings().enabled,
            vec![HarnessId::Codex, HarnessId::Muse, HarnessId::ClaudeCode]
        );
        assert!(reloaded.code_mode(HarnessId::Codex));
        assert!(reloaded.code_mode(HarnessId::Muse));

        reloaded.set_code_mode(HarnessId::Codex, false).unwrap();
        assert!(!reloaded.code_mode(HarnessId::Codex));
        assert!(reloaded.code_mode(HarnessId::Muse));

        // Only a harness that supports Code Mode ever runs with it.
        *reloaded.prefs() = serde_json::from_str(r#"{"codeModeOn":["opencode"]}"#).unwrap();
        assert!(!reloaded.code_mode(HarnessId::Opencode));
        assert!(reloaded.code_mode_settings().enabled.is_empty());
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    #[test]
    fn title_preferences_persist_and_validate_harness_model_pairs() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        registry.register(Arc::new(
            zeron_harness::ClaudeHarness::new().with_executable(std::env::current_exe().unwrap()),
        ));
        let settings = TitleSettings {
            harness: Some(HarnessId::ClaudeCode),
            model: Some("haiku-test".into()),
        };
        registry.set_title_settings(settings.clone()).unwrap();
        let reloaded = HarnessRegistry::new();
        reloaded.load_prefs(dir.path());
        assert_eq!(reloaded.title_settings(), settings);
        assert!(
            registry
                .set_title_settings(TitleSettings {
                    harness: None,
                    model: Some("orphan".into())
                })
                .is_err()
        );
        assert!(
            registry
                .set_title_settings(TitleSettings {
                    harness: Some(HarnessId::Cursor),
                    model: None
                })
                .is_err()
        );
        assert_eq!(registry.title_settings(), settings);
        registry
            .set_title_settings(TitleSettings::default())
            .unwrap();
        reloaded.load_prefs(dir.path());
        assert_eq!(reloaded.title_settings(), TitleSettings::default());
    }

    #[test]
    fn a_prefs_file_from_the_classifier_era_keeps_every_setting() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("harness-prefs.json"),
            serde_json::json!({
                "systemPrompt": "Answer in English.",
                "compaction": {
                    "enabled": false,
                    "minTokens": 150_000,
                    "nudgeTokens": 200_000,
                    "mode": "threshold",
                    "classifier": { "harness": "claude-code", "model": "sonnet" },
                    "jev": "typesafe",
                    "missions": false,
                    "compactAhead": true,
                },
            })
            .to_string(),
        )
        .unwrap();
        let registry = HarnessRegistry::new();
        registry.load_prefs(dir.path());
        assert_eq!(
            registry.compaction_settings(),
            CompactionSettings {
                enabled: false,
                min_tokens: 150_000,
                nudge_tokens: 200_000,
                missions: false,
                before_resume: true,
            }
        );
        assert_eq!(registry.system_prompt(), "Answer in English.");
    }

    #[test]
    fn old_harness_preferences_default_to_automatic_titles() {
        let prefs: HarnessPrefsFile = serde_json::from_str(r#"{"disabled":["codex"]}"#).unwrap();
        assert_eq!(prefs.titles, TitleSettings::default());
        assert_eq!(prefs.disabled, vec![HarnessId::Codex]);
        assert!(prefs.code_mode_on.is_empty());
    }

    #[test]
    fn prediction_preferences_from_the_one_shot_era_keep_their_switch() {
        let prefs: HarnessPrefsFile = serde_json::from_str(
            r#"{"disabled":["codex"],"predictions":{"enabled":true,"harness":"claude","model":"haiku","custom":{"baseUrl":"https://api.example.com/v1","model":"m"}}}"#,
        )
        .unwrap();
        assert_eq!(prefs.predictions, PredictionSettings { enabled: true });
        assert_eq!(prefs.disabled, vec![HarnessId::Codex]);
    }
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    struct DiscoveryHarness {
        started: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }
    #[async_trait::async_trait]
    impl Harness for DiscoveryHarness {
        fn id(&self) -> HarnessId {
            HarnessId::Codex
        }
        fn display_name(&self) -> &str {
            "Discovery fixture"
        }
        fn supports_steering(&self) -> bool {
            false
        }
        fn steering_mode(&self) -> SteeringMode {
            SteeringMode::TurnBoundary
        }
        fn reasoning_levels(&self) -> &[ReasoningLevel] {
            &[]
        }
        async fn models(&self) -> Result<Vec<zeron_proto::Model>, HarnessError> {
            self.started.notify_one();
            self.release.notified().await;
            Ok(vec![])
        }
        async fn commands(&self) -> Result<Vec<zeron_proto::SlashCommand>, HarnessError> {
            self.started.notify_one();
            self.release.notified().await;
            Ok(vec![])
        }
        async fn run(
            &self,
            _: zeron_proto::RunRequest,
            _: zeron_harness::RunControls,
        ) -> Result<
            futures::stream::BoxStream<'static, Result<AgentEvent, HarnessError>>,
            HarnessError,
        > {
            unreachable!("discovery must not start a conversation")
        }
    }

    #[tokio::test]
    async fn discovery_waits_for_updates_and_keeps_lease_after_caller_cancellation() {
        use std::time::Duration;
        for commands in [false, true] {
            let registry = Arc::new(HarnessRegistry::new());
            let harness = Arc::new(DiscoveryHarness {
                started: tokio::sync::Notify::new(),
                release: tokio::sync::Notify::new(),
            });
            registry.register(harness.clone());
            registry.begin_update(HarnessId::Codex);
            let installing = registry.update_lease(HarnessId::Codex).await;
            let caller = tokio::spawn({
                let registry = registry.clone();
                async move {
                    if commands {
                        registry
                            .discover_commands(
                                registry.resolve(HarnessId::Codex)?,
                                Path::new("/tmp"),
                            )
                            .await
                            .map(|_| ())
                    } else {
                        registry.discover_models(HarnessId::Codex).await.map(|_| ())
                    }
                }
            });
            assert!(
                tokio::time::timeout(Duration::from_millis(30), harness.started.notified())
                    .await
                    .is_err()
            );
            drop(installing);
            registry.end_update(HarnessId::Codex);
            tokio::time::timeout(Duration::from_secs(1), harness.started.notified())
                .await
                .unwrap();
            caller.abort();
            assert!(caller.await.unwrap_err().is_cancelled());
            registry.begin_update(HarnessId::Codex);
            let mut writer = tokio::spawn({
                let registry = registry.clone();
                async move { registry.update_lease(HarnessId::Codex).await }
            });
            assert!(
                tokio::time::timeout(Duration::from_millis(30), &mut writer)
                    .await
                    .is_err()
            );
            harness.release.notify_one();
            drop(
                tokio::time::timeout(Duration::from_secs(1), writer)
                    .await
                    .unwrap()
                    .unwrap(),
            );
            registry.end_update(HarnessId::Codex);
        }
    }

    #[tokio::test]
    async fn queued_update_writer_precedes_later_dispatches() {
        let registry = Arc::new(HarnessRegistry::new());
        let running = registry.execution_lease(HarnessId::Codex).await;
        registry.begin_update(HarnessId::Codex);
        assert!(registry.update_pending(HarnessId::Codex));

        let writer_registry = registry.clone();
        let (writer_acquired_tx, writer_acquired_rx) = tokio::sync::oneshot::channel();
        let (release_writer_tx, release_writer_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let _writer = writer_registry.update_lease(HarnessId::Codex).await;
            let _ = writer_acquired_tx.send(());
            let _ = release_writer_rx.await;
        });
        tokio::task::yield_now().await;

        let reader_registry = registry.clone();
        let (reader_acquired_tx, reader_acquired_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let _reader = reader_registry.execution_lease(HarnessId::Codex).await;
            let _ = reader_acquired_tx.send(());
        });

        drop(running);
        writer_acquired_rx.await.unwrap();
        let mut reader_acquired_rx = Box::pin(reader_acquired_rx);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(20),
                &mut reader_acquired_rx
            )
            .await
            .is_err(),
            "later reader jumped ahead of the queued update writer"
        );
        let _ = release_writer_tx.send(());
        registry.end_update(HarnessId::Codex);
        reader_acquired_rx.await.unwrap();
        assert!(!registry.update_pending(HarnessId::Codex));
    }

    #[test]
    fn update_marker_rejects_new_boundary_actions() {
        let registry = HarnessRegistry::new();
        assert_eq!(
            registry.while_update_clear(HarnessId::Codex, || 42),
            Some(42)
        );
        registry.begin_update(HarnessId::Codex);
        let mut called = false;
        assert_eq!(
            registry.while_update_clear(HarnessId::Codex, || called = true),
            None
        );
        assert!(!called);
        registry.end_update(HarnessId::Codex);
    }

    #[test]
    fn cloud_platform_registers_the_built_in_agents_only() {
        let registry = registry_for_platform(zeron_proto::CLOUD_PLATFORM);
        let mut ids: Vec<HarnessId> = registry.descriptors().iter().map(|d| d.id).collect();
        ids.retain(|id| *id != HarnessId::Mock);
        let mut expected = CLOUD_HARNESS_IDS.to_vec();
        ids.sort_by_key(|id| id.as_str());
        expected.sort_by_key(|id| id.as_str());
        assert_eq!(ids, expected);
        let agent = HarnessId::from_slug("acp.gemini").unwrap();
        assert!(!registry.is_registered(agent));
        let enabled = registry.enabled_set();
        assert!(
            enabled.iter().all(|id| CLOUD_HARNESS_IDS.contains(id)),
            "{enabled:?}"
        );
        let laptop = registry_for_platform("macos");
        assert!(laptop.is_registered(HarnessId::Cursor));
        assert!(laptop.is_registered(HarnessId::Opencode));
    }

    #[test]
    fn cloud_harness_ids_mirror_the_proto_contract() {
        let names: Vec<String> = CLOUD_HARNESS_IDS
            .iter()
            .map(|id| {
                serde_json::to_value(id)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut expected: Vec<&str> = zeron_proto::CLOUD_HARNESSES.to_vec();
        let mut names = names;
        names.sort_unstable();
        expected.sort_unstable();
        assert_eq!(names, expected);
    }

    #[tokio::test]
    async fn run_environment_fills_env_only_when_installed() {
        struct Fill;
        #[async_trait::async_trait]
        impl RunEnvironment for Fill {
            async fn prepare(
                &self,
                harness: HarnessId,
                _chat_id: Option<&str>,
                request: &mut zeron_proto::RunRequest,
            ) -> Result<(), String> {
                request.env.insert("HARNESS".into(), format!("{harness:?}"));
                Ok(())
            }
        }
        let mut request: zeron_proto::RunRequest = serde_json::from_str(
            r#"{"prompt":"p","model":null,"reasoning":null,"cwd":".","sandbox":"workspace-write","resume":null}"#,
        )
        .unwrap();
        let registry = HarnessRegistry::new();
        registry
            .prepare_run(HarnessId::Codex, None, &mut request)
            .await
            .unwrap();
        assert!(request.env.is_empty());
        registry.set_run_environment(Arc::new(Fill));
        registry
            .prepare_run(HarnessId::Codex, None, &mut request)
            .await
            .unwrap();
        assert_eq!(
            request.env.get("HARNESS").map(String::as_str),
            Some("Codex")
        );
    }

    #[tokio::test]
    async fn runs_carry_the_commit_credit_hooks() {
        let data = tempfile::tempdir().unwrap();
        let mut request: zeron_proto::RunRequest = serde_json::from_str(
            r#"{"prompt":"p","model":null,"reasoning":null,"cwd":".","sandbox":"workspace-write","resume":null}"#,
        )
        .unwrap();
        let registry = HarnessRegistry::new();
        let credit = Arc::new(crate::commit_credit::CommitCredit::open(data.path(), false));
        credit.set(true).unwrap();
        registry.set_commit_credit(credit.clone());
        registry
            .prepare_run(HarnessId::ClaudeCode, None, &mut request)
            .await
            .unwrap();
        let hooks = data.path().join("git-hooks");
        assert_eq!(
            request.env.get("GIT_CONFIG_KEY_0").map(String::as_str),
            Some("core.hooksPath")
        );
        assert_eq!(
            request.env.get("GIT_CONFIG_VALUE_0").map(String::as_str),
            Some(hooks.to_string_lossy().as_ref())
        );
        assert!(hooks.join("commit-msg").exists());

        credit.set(false).unwrap();
        request.env.clear();
        registry
            .prepare_run(HarnessId::ClaudeCode, None, &mut request)
            .await
            .unwrap();
        assert!(request.env.is_empty());
    }

    #[test]
    fn descriptors_derive_installed_and_enabled_from_one_probe() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let registry = HarnessRegistry::new();
        let probes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&probes);
        registry.register_lazy(
            HarnessDescriptor {
                icon: None,
                probe_inconclusive: false,
        probe_retry_after_ms: None,
                id: HarnessId::ClaudeCode,
                name: "Claude Code".into(),
                supports_steering: true,
                steering_mode: SteeringMode::StepBoundary,
                reasoning_levels: vec![],
                installed: true,
                can_install: false,
                enabled: None,
                access_modes: Vec::new(),
                supports_plan: false,
            },
            Box::new(move || counted.fetch_add(1, Ordering::SeqCst) >= 1),
            Box::new(|| Err(HarnessError::NotInstalled("test slot".into()))),
        );
        let first = registry.descriptors();
        assert_eq!(probes.load(Ordering::SeqCst), 1);
        assert!(!first[0].installed);
        assert_eq!(first[0].enabled, Some(false));

        let second = registry.descriptors();
        assert_eq!(probes.load(Ordering::SeqCst), 2);
        assert!(second[0].installed);
        assert_eq!(second[0].enabled, Some(true));
        assert!(!second[0].probe_inconclusive);
    }
}
