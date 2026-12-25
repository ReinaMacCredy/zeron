//! [`Client`] — the account-scoped root object.

pub(crate) mod chat_files;
mod host_git;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use chrono::{TimeZone, Utc};
use tokio_util::sync::CancellationToken;
use zeron_doc::RegistryDoc;
use zeron_proto::{
    Chat, ChatConfig, ChatIndicator, SessionStatus, SidebarPinChange, SidebarSectionChange,
    SidebarSettle, clear_out,
};

use crate::attachments::{self, AttachmentCache, Place, Remote};
use crate::auth::TokenProvider;
use crate::catalog::{self, HarnessInfo, ModelInfo};
use crate::config::{AuthTokens, ClientConfig, Credentials};
use crate::connectivity::{
    Connectivity, ConnectivityState, ConnectivityTracker, RawConnectivity, SendState,
};
use crate::demo::DemoHost;
use crate::error::{ClientError, Result};
use crate::events::{ClientEvent, ClientListener, EventPump};
use crate::live::LiveBackend;
use crate::model_menu::ModelProvider;
use crate::rpc::{FolderListing, ProgressFn, QUEUED_ATTACHMENTS_MIN, RepoRef, capability};
use crate::session::{HostCapabilities, OutgoingAttachment, RoomState, SessionCore, SessionHandle};
use crate::workspace::{
    SearchHit, SidebarView, TaskDetail, TaskDraft, WorkspaceChange, WorkspaceSnapshot, WorkspaceStore,
};
use crate::{lock, now_ms, read, write};

const ATTACHMENT_CACHE_BYTES: usize = 48 * 1024 * 1024;
const TICK: Duration = Duration::from_secs(1);
/// What other devices write comes in bursts: it is taken in this long after the first of it, all at once.
const HEARD_WINDOW: Duration = Duration::from_millis(100);
pub const WARM_SESSION_CAP: usize = 6;
const SUSPENSION_CUTS_SOCKETS: std::time::Duration = std::time::Duration::from_secs(8);
pub const PRELOAD_CAP: usize = 4;
const TODAY_FRESH_MS: i64 = 30_000;
const TODAY_PRS_FRESH_MS: i64 = 3 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionTarget {
    Project { space_id: String },
    Projectless { device_id: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub trimmed: bool,
    /// An MCP call's input; a command has none.
    pub input: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewSession {
    pub target: SessionTarget,
    pub config: Option<ChatConfig>,
    pub branch: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
}

pub(crate) enum Backend {
    Demo(Arc<DemoHost>),
    Live(Box<LiveBackend>),
}

pub(crate) struct ClientInner {
    pub(crate) config: ClientConfig,
    pub(crate) credentials: Credentials,
    pub(crate) events: Arc<EventPump>,
    pub(crate) workspace: WorkspaceStore,
    pub(crate) tokens: TokenProvider,
    pub(crate) attachment_cache: AttachmentCache,
    backend: OnceLock<Backend>,
    sessions: Mutex<HashMap<String, Arc<SessionCore>>>,
    /// Chats on their way into `sessions`; whoever opens one meanwhile waits for that load.
    loading: Mutex<HashSet<String>>,
    load_ended: std::sync::Condvar,
    pub(crate) cancel: CancellationToken,
    connectivity_tracker: Mutex<ConnectivityTracker>,
    connectivity: RwLock<Connectivity>,
    path_online: AtomicBool,
    path_report: tokio::sync::watch::Sender<Option<bool>>,
    started_at: tokio::time::Instant,
    foreground: AtomicBool,
    synced: AtomicBool,
    /// Something is heard and waits out [`HEARD_WINDOW`]; the second, that rows are among it.
    heard: AtomicBool,
    heard_rows: AtomicBool,
    pub(crate) harness_catalogs: Mutex<HashMap<String, Vec<HarnessInfo>>>,
    pub(crate) cloud_repos: Mutex<HashMap<String, crate::cloud::CloudRepoRef>>,
    tree_stats: Mutex<HashMap<String, zeron_proto::SessionStats>>,
    /// What Cloud machines say they are doing (updating), read while a send
    /// waits on one ([`crate::cloud_stage`]).
    pub(crate) cloud_stages: Mutex<crate::cloud_stage::CloudStages>,
    pub(crate) remote_terminals: zeron_term_link::remote::RemoteTerminals,
    pub(crate) terminals_wake: Arc<tokio::sync::Notify>,
    backgrounded_at: Mutex<Option<zeron_sync::wake::Moment>>,
    foregrounded_ms: AtomicI64,
    pub(crate) device_keys: crate::device_key::DeviceKeys,
    today_asked: Mutex<HashMap<String, TodayAsked>>,
    checkouts: Mutex<HashMap<String, host_git::Checkouts>>,
}

/// When a host was asked for its share of Today. The list asks each time it comes on screen.
#[derive(Default)]
struct TodayAsked {
    /// Held while the list's own question is out.
    turn: Arc<tokio::sync::Mutex<()>>,
    day_start: i64,
    sent: i64,
    /// When the figures shown, and the pull requests, were asked for.
    runs_of: i64,
    prs_of: i64,
}

fn fresh(at: i64, since: i64) -> bool {
    at > since && at <= now_ms()
}

impl Drop for ClientInner {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Loading<'a> {
    client: &'a ClientInner,
    chat_id: &'a str,
}

impl Drop for Loading<'_> {
    fn drop(&mut self) {
        lock(&self.client.loading).remove(self.chat_id);
        self.client.load_ended.notify_all();
    }
}

impl ClientInner {
    pub(crate) fn backend(&self) -> &Backend {
        self.backend.get().expect("backend initialized")
    }

    pub(crate) fn demo(&self) -> Option<&Arc<DemoHost>> {
        match self.backend() {
            Backend::Demo(demo) => Some(demo),
            Backend::Live(_) => None,
        }
    }

    pub(crate) fn is_demo(&self) -> bool {
        self.demo().is_some()
    }

    pub(crate) fn live(&self) -> Option<&LiveBackend> {
        match self.backend.get()? {
            Backend::Live(live) => Some(live),
            Backend::Demo(_) => None,
        }
    }

    pub(crate) fn session_core(&self, chat_id: &str) -> Option<Arc<SessionCore>> {
        lock(&self.sessions).get(chat_id).cloned()
    }

    pub(crate) fn cores(&self) -> Vec<Arc<SessionCore>> {
        lock(&self.sessions).values().cloned().collect()
    }

    pub(crate) fn network_online(&self) -> bool {
        self.path_online.load(Ordering::Acquire)
    }

    pub(crate) fn is_foreground(&self) -> bool {
        self.foreground.load(Ordering::Acquire)
    }

    pub(crate) fn recompute_workspace(self: &Arc<Self>) {
        let send_states: HashMap<String, SendState> = self
            .cores()
            .iter()
            .filter_map(|core| core.send_state().map(|s| (core.chat_id.clone(), s)))
            .collect();
        let asks: HashMap<String, crate::workspace::Ask> = self
            .cores()
            .iter()
            .filter_map(|core| core.ask().map(|ask| (core.chat_id.clone(), ask)))
            .collect();
        let synced = self.synced.load(Ordering::Acquire);
        if let Some(revision) =
            self.workspace
                .recompute(&self.config.device_id, &send_states, &asks, synced)
        {
            self.events.workspace(revision);
            for core in self.cores() {
                core.refresh();
            }
        }
    }

    pub(crate) fn after_registry_write(self: &Arc<Self>) {
        if let Backend::Live(live) = self.backend() {
            live.registry_written();
        }
        self.recompute_workspace();
    }

    pub(crate) fn registry_changed(self: &Arc<Self>) {
        let Some(live) = self.live() else { return };
        live.mark_registry_dirty();
        self.recompute_connectivity();
        self.heard_rows.store(true, Ordering::Release);
        self.presence_changed();
    }

    pub(crate) fn presence_changed(self: &Arc<Self>) {
        if self.heard.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = Arc::downgrade(self);
        crate::runtime::shared().spawn(async move {
            tokio::time::sleep(HEARD_WINDOW).await;
            if let Some(inner) = inner.upgrade() {
                inner.take_in_heard();
            }
        });
    }

    fn take_in_heard(self: &Arc<Self>) {
        self.heard.store(false, Ordering::Release);
        let rows = self.heard_rows.swap(false, Ordering::AcqRel);
        let Some(live) = self.live() else { return };
        if rows && live.registry_posture().synced {
            self.synced.store(true, Ordering::Release);
            match self
                .workspace
                .mutate(|doc| doc.reconcile_sidebar_pins(true))
            {
                Ok(true) => live.registry_written(),
                Ok(false) => {}
                Err(err) => tracing::warn!(error = %err, "sidebar pin reconcile failed"),
            }
        }
        if let Some(presence) = live.presence() {
            self.adopt_presence(live, presence);
        }
        self.recompute_workspace();
        self.reconcile_watches();
        if rows {
            // New rows may flip a chat's roomGen / host: attach rooms.
            for core in self.cores() {
                core.ensure_room(self);
                core.refresh_relay(self);
            }
        }
    }

    pub(crate) fn path_gate(&self) -> crate::live::path_gate::PathGate {
        crate::live::path_gate::PathGate::new(self.path_report.subscribe(), self.started_at)
    }

    pub(crate) fn presence_fresh(&self, device: &str) -> bool {
        self.workspace
            .presence()
            .get(device)
            .is_some_and(|at| now_ms() - at < crate::connectivity::PRESENCE_FRESH_MS)
    }

    fn adopt_presence(&self, live: &LiveBackend, presence: HashMap<String, i64>) {
        let before = self.workspace.presence();
        let back = newly_fresh(&before, &presence, now_ms());
        self.workspace.replace_presence(presence);
        let front = self.foregrounded_ms.load(Ordering::Relaxed);
        for device in &back {
            live.relay.peer_alive(device);
            // While the phone rests every beat runs out; a device was away only when its last one did so in front of it.
            if before.get(device).is_some_and(|at| at + crate::connectivity::PRESENCE_FRESH_MS > front) {
                live.relay.watch_again(|key| key.device_id == *device);
            }
        }
    }

    pub(crate) fn connectivity_changed(self: &Arc<Self>) {
        self.recompute_connectivity();
    }

    /// PR-status streams for every active chat with a branch (per
    /// `(device, repo root, branch)`) and every host's sessions, only while
    /// foregrounded.
    pub(crate) fn reconcile_watches(self: &Arc<Self>) {
        let Some(live) = self.live() else { return };
        if !self.foreground.load(Ordering::Acquire) {
            live.relay.stop_watches();
            return;
        }
        let (state, _) = self.workspace.state();
        let targets = state
            .chats
            .iter()
            .filter(|c| !c.archived && c.is_person_opened())
            .filter_map(crate::live::relay::WatchKey::of)
            .collect();
        let at_work = self.folders_at_work();
        live.relay.watch_again(|key| at_work.contains(key));
        live.relay.reconcile_watches(self, targets);
        let hosts = self
            .workspace
            .snapshot()
            .devices
            .iter()
            .filter(|d| d.is_execution_host && !d.is_self)
            .map(|d| d.id.clone())
            .collect();
        live.relay.reconcile_hosts(self, hosts);
        let limits = self
            .workspace
            .snapshot()
            .devices
            .iter()
            .filter(|d| {
                d.online
                    && d.capabilities
                        .iter()
                        .any(|c| c == zeron_proto::capabilities::LIMIT_RESUME_V1)
            })
            .map(|d| d.id.clone())
            .collect();
        live.relay.reconcile_limit_watches(self, limits);
    }

    /// The folders of running turns. A turn makes a deleted one again, so a watch there is not over.
    pub(crate) fn folders_at_work(&self) -> HashSet<crate::live::relay::WatchKey> {
        let (state, _) = self.workspace.state();
        let working: HashSet<&str> = state
            .sessions
            .iter()
            .filter(|s| s.status == SessionStatus::Working)
            .map(|s| s.chat_id.as_str())
            .collect();
        state
            .chats
            .iter()
            .filter(|c| working.contains(c.id.as_str()))
            .filter_map(crate::live::relay::WatchKey::of)
            .collect()
    }

    pub(crate) fn limits_changed(
        self: &Arc<Self>,
        device_id: &str,
        limits: zeron_proto::LimitResumes,
    ) {
        if self.workspace.put_limits(device_id, limits) {
            for core in self.cores() {
                core.refresh();
            }
        }
    }

    pub(crate) fn nudge_host(self: &Arc<Self>, chat_id: &str) {
        let Some(live) = self.live() else { return };
        if let Err(err) = live
            .store
            .schedule_sync_job(chat_id, crate::live::delivery::JOB)
        {
            tracing::warn!(chat = %chat_id, error = %err, "host wake persistence failed");
        }
        live.delivery_wake.notify_one();
    }

    pub(crate) fn resume_delivery(self: &Arc<Self>, chat_id: &str) -> Result<SessionHandle> {
        Client {
            inner: self.clone(),
        }
        .open_session(chat_id)
    }

    pub(crate) fn registry_write<R>(
        self: &Arc<Self>,
        f: impl FnOnce(&mut RegistryDoc) -> std::result::Result<R, zeron_doc::DocError>,
    ) -> Result<R> {
        let result = self.workspace.mutate(f)?;
        self.after_registry_write();
        Ok(result)
    }

    pub(crate) fn mark_seen(self: &Arc<Self>, chat_id: &str) {
        let _ = self.registry_write(|doc| doc.set_chat_seen(chat_id, Utc::now()));
    }

    pub(crate) fn recompute_connectivity(self: &Arc<Self>) {
        let raw = match self.live() {
            None => RawConnectivity {
                path_offline: !self.network_online(),
                registry_connected: true,
                registry_retry_at_ms: None,
                last_failure: None,
                chat_rooms: Vec::new(),
            },
            Some(live) => {
                let posture = live.registry_posture();
                RawConnectivity {
                    path_offline: !self.network_online(),
                    registry_connected: posture.connected,
                    registry_retry_at_ms: posture.retry_at_ms,
                    last_failure: posture.last_failure,
                    chat_rooms: self
                        .cores()
                        .iter()
                        .filter_map(|core| {
                            let room = core.room()?;
                            Some((core.chat_id.clone(), room.connected(), room.retry_at_ms()))
                        })
                        .collect(),
                }
            }
        };
        let next = lock(&self.connectivity_tracker).compute(&raw, now_ms());
        let changed = {
            let mut current = write(&self.connectivity);
            if *current == next {
                false
            } else {
                *current = next.clone();
                true
            }
        };
        if changed {
            self.events.ordered(ClientEvent::ConnectivityChanged(next));
            for core in self.cores() {
                core.refresh();
            }
            if let Some(demo) = self.demo()
                && self.network_online()
            {
                demo.network_recovered();
            }
        }
    }

    pub(crate) fn connectivity(&self) -> Connectivity {
        read(&self.connectivity).clone()
    }

    pub(crate) fn chat_delivery_degraded(&self, chat_id: &str) -> bool {
        let connectivity = self.connectivity();
        if connectivity.state == ConnectivityState::Offline {
            return true;
        }
        if connectivity.degraded_chats.iter().any(|c| c == chat_id) {
            return true;
        }
        if !matches!(
            connectivity.state,
            ConnectivityState::Connected | ConnectivityState::Disabled
        ) {
            return true;
        }
        self.workspace
            .snapshot()
            .session(chat_id)
            .is_some_and(|row| !row.device_online)
    }

    pub(crate) fn room_state(&self, chat_id: &str) -> RoomState {
        let connectivity = self.connectivity();
        let degraded = connectivity.degraded_chats.iter().any(|c| c == chat_id);
        match self.session_core(chat_id).and_then(|core| core.room()) {
            Some(room) => RoomState {
                connected: room.connected(),
                retry_at_ms: room.retry_at_ms().or(connectivity.retry_at_ms),
                degraded,
            },
            None => RoomState {
                connected: connectivity.state != ConnectivityState::Offline,
                retry_at_ms: connectivity.retry_at_ms,
                degraded,
            },
        }
    }

    pub(crate) fn host_capabilities(
        &self,
        device_id: &str,
        harness: Option<&str>,
    ) -> HostCapabilities {
        let workspace = self.workspace.snapshot();
        let Some(device) = workspace.device(device_id) else {
            return HostCapabilities::default();
        };
        let has = |cap: &str| device.capabilities.iter().any(|c| c == cap);
        let info = harness.and_then(|harness| {
            lock(&self.harness_catalogs)
                .get(device_id)
                .and_then(|list| list.iter().find(|h| h.id == harness).cloned())
        });
        let mid_turn_steering = info.as_ref().and_then(HarnessInfo::mid_turn_steering);
        let supports_plan = info.as_ref().map(|info| info.supports_plan);
        let access_modes = info.and_then(|info| info.access_modes);
        HostCapabilities {
            message_queue: has(capability::MESSAGE_QUEUE_V1),
            queue_actions: has(capability::MESSAGE_QUEUE_ACTIONS_V1),
            queue_attachments: has(capability::MESSAGE_QUEUE_ATTACHMENTS_V1),
            clean_attachment_text: has(capability::MESSAGE_QUEUE_CLEAN_ATTACHMENT_TEXT_V1),
            queue_edit_lease: has(capability::MESSAGE_QUEUE_EDIT_LEASE_V1),
            queue_send_now: has(capability::MESSAGE_QUEUE_SEND_NOW_V1),
            queued_attachments: device
                .version
                .as_deref()
                .and_then(zeron_proto::version_triple)
                .is_some_and(|v| v >= QUEUED_ATTACHMENTS_MIN),
            mid_turn_steering,
            access_modes,
            supports_plan,
            provider_switch: has(capability::PROVIDER_SWITCH_V1),
            attachment_store: has(capability::ATTACHMENT_STORE_V1),
        }
    }

    pub(crate) fn stage_attachments(
        &self,
        chat_id: &str,
        device_id: &str,
        attachments: &[OutgoingAttachment],
        via_store: bool,
    ) -> Result<Vec<String>> {
        if let Some(too_big) = attachments
            .iter()
            .find(|a| a.data.len() > attachments::MAX_ATTACHMENT_BYTES)
        {
            return Err(ClientError::InvalidArgument(format!(
                "{} is larger than 24 MB",
                too_big.name
            )));
        }
        attachments
            .iter()
            .map(|attachment| {
                let upload_id = crate::new_id();
                let name = attachments::upload_file_name(&attachment.name);
                let reference = attachments::pending_ref(&upload_id, &name);
                if let Some(live) = self.live() {
                    let meta = crate::live::escort::StashMeta {
                        upload_id: upload_id.clone(),
                        chat_id: chat_id.to_owned(),
                        host_device_id: device_id.to_owned(),
                        name: name.clone(),
                        created_at_ms: now_ms(),
                        message_id: None,
                        via_store,
                    };
                    live.escorts
                        .stash(&meta, &attachment.data)
                        .map_err(|e| ClientError::Storage(e.to_string()))?;
                }
                self.attachment_cache
                    .put(device_id, &reference, Arc::new(attachment.data.clone()));
                Ok(reference)
            })
            .collect()
    }

    pub(crate) fn after_command(self: &Arc<Self>, core: &Arc<SessionCore>, has_attachments: bool) {
        match self.backend() {
            Backend::Demo(demo) => demo.on_command(&core.chat_id),
            Backend::Live(live) => {
                if has_attachments {
                    live.escorts.respawn_chat(self, &core.chat_id);
                }
                live.delivery_wake.notify_one();
            }
        }
    }

    pub(crate) async fn host_rpc(
        self: &Arc<Self>,
        device_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        match self.backend() {
            Backend::Demo(demo) => demo.host_rpc(device_id, method, params).await,
            Backend::Live(live) => live.relay.call(device_id, method, params).await,
        }
    }

    pub(crate) async fn host_first(
        self: &Arc<Self>,
        device_id: &str,
        method: &'static str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        match self.backend() {
            Backend::Demo(demo) => demo.host_rpc(device_id, method, params).await,
            Backend::Live(live) => live.relay.first(device_id, method, params).await,
        }
    }

    /// A host stream (terminal output, a subagent's transcript): the relay's
    /// subscription live, the demo host's channel offline.
    pub(crate) async fn host_subscribe(
        self: &Arc<Self>,
        device_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<crate::host_stream::HostStream> {
        match self.backend() {
            Backend::Demo(demo) => demo.host_subscribe(device_id, method, params).await,
            Backend::Live(live) => live
                .relay
                .subscribe(device_id, method, params)
                .await
                .map(crate::host_stream::HostStream::Live),
        }
    }

    pub(crate) fn kick_room(&self, chat_id: &str) {
        if let Some(room) = self.session_core(chat_id).and_then(|c| c.room()) {
            room.redial();
        }
        if let Some(live) = self.live() {
            live.kick();
        }
    }

    pub(crate) fn evict_sessions(&self) {
        let workspace = self.workspace.snapshot();
        let waits = |chat_id: &str| {
            workspace
                .session(chat_id)
                .is_some_and(|row| {
                    !row.archived && row.indicator == zeron_proto::ChatIndicator::AwaitingInput
                })
        };
        let mut sessions = lock(&self.sessions);
        let mut idle: Vec<(i64, String)> = sessions
            .values()
            .filter(|core| {
                !core.view_attached()
                    && !core.has_pending_sends()
                    && !core.snapshot().streaming
                    && core.composer().open_input.is_none()
                    && !waits(&core.chat_id)
            })
            .map(|core| (core.touched_ms(), core.chat_id.clone()))
            .collect();
        if idle.len() <= WARM_SESSION_CAP {
            return;
        }
        idle.sort();
        let excess = idle.len() - WARM_SESSION_CAP;
        let mut evicted = Vec::new();
        for (_, chat_id) in idle.into_iter().take(excess) {
            tracing::debug!(chat = %chat_id, "evicting warm session");
            evicted.extend(sessions.remove(&chat_id));
        }
        // Their last save happens as they go, and must not hold up the others.
        drop(sessions);
        drop(evicted);
    }

    fn tick(self: &Arc<Self>) {
        if let Some(live) = self.live() {
            if let Some(presence) = live.presence() {
                self.adopt_presence(live, presence);
            }
            let peers_known = self
                .workspace
                .snapshot()
                .devices
                .iter()
                .any(|d| d.is_execution_host);
            live.check_registry_liveness(peers_known);
        }
        self.recompute_connectivity();
        self.recompute_workspace();
        for core in self.cores() {
            if core.has_pending_sends() {
                core.refresh();
            }
            core.refresh_relay(self);
            if core.view_attached() {
                core.recompute_composer(self);
            }
        }
        self.follow_cloud_stages();
    }

    pub(crate) fn cloud_machine_updating(&self, device_id: &str) -> bool {
        lock(&self.cloud_stages).updating(device_id)
    }

    pub(crate) fn cloud_machine_slow(&self, device_id: &str) -> bool {
        lock(&self.cloud_stages).slow(device_id)
    }

    pub(crate) fn cloud_store_restored(&self, device_id: &str, now: i64) -> Option<i64> {
        lock(&self.cloud_stages).restored(device_id, now)
    }

    fn restored_dismissed_path(&self) -> std::path::PathBuf {
        self.config.data_dir.join("cloud-restored-dismissed.json")
    }

    fn load_restored_dismissed(&self) {
        let Ok(bytes) = std::fs::read(self.restored_dismissed_path()) else {
            return;
        };
        if let Ok(dismissed) = serde_json::from_slice(&bytes) {
            lock(&self.cloud_stages).load_dismissed(dismissed);
        }
    }

    pub(crate) fn dismiss_cloud_store_restored(&self, device_id: &str) {
        let Some(kept) = lock(&self.cloud_stages).dismiss_restored(device_id) else {
            return;
        };
        if let Ok(json) = serde_json::to_vec(&kept)
            && let Err(error) = std::fs::write(self.restored_dismissed_path(), json)
        {
            tracing::debug!(%error, "dismissed restore note not kept");
        }
        let workspace = self.workspace.snapshot();
        for core in self.cores() {
            if workspace
                .session(&core.chat_id)
                .is_some_and(|row| row.device_id == device_id)
            {
                core.schedule_refresh();
            }
        }
    }

    pub(crate) fn glance_cloud_sessions(self: &Arc<Self>) {
        if self.live().is_none() || !lock(&self.cloud_stages).wants_glance(crate::now_ms()) {
            return;
        }
        let client = Client {
            inner: self.clone(),
        };
        crate::runtime::shared().spawn(async move {
            let read = client.cloud_sessions().await;
            lock(&client.inner.cloud_stages).read_done(None);
            if let Err(err) = read {
                tracing::debug!(error = %err, "Cloud session list not read");
            }
        });
    }

    fn follow_cloud_stages(self: &Arc<Self>) {
        if self.live().is_none() {
            return;
        }
        let workspace = self.workspace.snapshot();
        let waits: Vec<crate::cloud_stage::MachineWait> = self
            .cores()
            .iter()
            .filter_map(|core| {
                let sent_at_ms = core.oldest_pending_send_ms()?;
                let row = workspace.session(&core.chat_id)?;
                zeron_proto::is_cloud_device(&row.device_id, "").then(|| {
                    crate::cloud_stage::MachineWait {
                        chat_id: core.chat_id.clone(),
                        device_id: row.device_id.clone(),
                        sent_at_ms,
                        booting: !workspace.device(&row.device_id).is_some_and(|d| d.online),
                    }
                })
            })
            .collect();
        drop(workspace);
        if !lock(&self.cloud_stages).wants_read(&waits, crate::now_ms()) {
            return;
        }
        let client = Client {
            inner: self.clone(),
        };
        crate::runtime::shared().spawn(async move {
            let read = client.cloud_sessions().await;
            lock(&client.inner.cloud_stages).read_done(None);
            if let Err(err) = read {
                tracing::debug!(error = %err, "Cloud session list not read");
            }
        });
    }

    pub(crate) fn note_cloud_sessions(&self, sessions: &zeron_proto::CloudSessions) {
        if !lock(&self.cloud_stages).record(Some(sessions)) {
            return;
        }
        let workspace = self.workspace.snapshot();
        for core in self.cores() {
            let on_cloud = workspace
                .session(&core.chat_id)
                .is_some_and(|row| zeron_proto::is_cloud_device(&row.device_id, ""));
            if on_cloud {
                core.schedule_refresh();
            }
        }
    }
}

#[derive(Clone)]
pub struct Client {
    pub(crate) inner: Arc<ClientInner>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("device_id", &self.inner.config.device_id)
            .field("demo", &self.inner.is_demo())
            .finish()
    }
}

impl Client {
    pub async fn voice_transport(
        &self,
        device_id: &str,
    ) -> Result<Arc<zeron_voice_session::RpcTransport>> {
        let live = self.inner.live().ok_or_else(|| {
            ClientError::Unsupported("remote voice requires a connected account".into())
        })?;
        live.relay.voice_transport(device_id).await
    }
    pub fn voice_cancellation(&self) -> CancellationToken {
        self.inner.cancel.child_token()
    }

    pub fn new(
        config: ClientConfig,
        credentials: Credentials,
        listener: Arc<dyn ClientListener>,
    ) -> Result<Self> {
        if config.device_id.trim().is_empty() {
            return Err(ClientError::InvalidArgument("device_id is required".into()));
        }
        let events = EventPump::new(listener);
        let tokens = TokenProvider::new(&credentials, config.edge_base(), events.clone());
        let (registry, store) = if credentials.is_demo() {
            let mut registry = RegistryDoc::new(config.device_id.clone());
            registry.set_local_only(true);
            (registry, None)
        } else {
            let (store, registry) = LiveBackend::open(&config.data_dir, &config.device_id)?;
            (registry, Some(store))
        };
        let inner = Arc::new(ClientInner {
            workspace: WorkspaceStore::new(registry),
            events: events.clone(),
            tokens,
            attachment_cache: AttachmentCache::new(ATTACHMENT_CACHE_BYTES, &config, &credentials),
            backend: OnceLock::new(),
            sessions: Mutex::new(HashMap::new()),
            loading: Mutex::new(HashSet::new()),
            load_ended: std::sync::Condvar::new(),
            cancel: CancellationToken::new(),
            connectivity_tracker: Mutex::new(ConnectivityTracker::default()),
            connectivity: RwLock::new(Connectivity {
                state: if credentials.is_demo() {
                    ConnectivityState::Connected
                } else {
                    ConnectivityState::Reconnecting
                },
                ..Default::default()
            }),
            path_online: AtomicBool::new(true),
            path_report: tokio::sync::watch::Sender::new(None),
            started_at: tokio::time::Instant::now(),
            foreground: AtomicBool::new(true),
            synced: AtomicBool::new(false),
            heard: AtomicBool::new(false),
            heard_rows: AtomicBool::new(false),
            harness_catalogs: Mutex::new(HashMap::new()),
            cloud_repos: Mutex::new(HashMap::new()),
            tree_stats: Mutex::new(HashMap::new()),
            cloud_stages: Mutex::new(Default::default()),
            remote_terminals: Default::default(),
            terminals_wake: Arc::new(tokio::sync::Notify::new()),
            backgrounded_at: Mutex::new(None),
            foregrounded_ms: AtomicI64::new(now_ms()),
            device_keys: Default::default(),
            today_asked: Default::default(),
            checkouts: Default::default(),
            credentials: credentials.clone(),
            config,
        });
        let backend = match &credentials {
            Credentials::Demo(options) => {
                let demo = DemoHost::new(&inner, options.clone());
                demo.seed(&inner)?;
                inner.synced.store(true, Ordering::Release);
                Backend::Demo(demo)
            }
            _ => Backend::Live(Box::new({
                crate::crash::install_panic_hook(&inner.config.data_dir, &inner.config.device_id);
                let initial_bearer = match &credentials {
                    Credentials::WorkOs { tokens, .. } => Some(tokens.access_token.clone()),
                    Credentials::Dev { user_id, org_id } => Some(if org_id.is_empty() {
                        user_id.clone()
                    } else {
                        format!("{user_id}@{org_id}")
                    }),
                    Credentials::Demo(_) => None,
                };
                crate::crash::maybe_spawn_startup_upload(
                    inner.config.data_dir.clone(),
                    inner.config.edge_base().to_owned(),
                    initial_bearer,
                );
                catalog::DiskCatalog::new(&inner.config.data_dir).warm_labels();
                inner.load_restored_dismissed();
                LiveBackend::new(
                    &inner,
                    store.ok_or_else(|| ClientError::Internal("docs store missing".into()))?,
                )
            })),
        };
        let _ = inner.backend.set(backend);
        events.start(inner.cancel.clone());
        inner.recompute_workspace();
        match inner.backend() {
            Backend::Demo(demo) => demo.start(&inner, inner.cancel.clone()),
            Backend::Live(live) => {
                live.start(&inner);
                inner.recompute_connectivity();
            }
        }
        if !inner.is_demo() {
            zeron_sync::wake::set_resting(false);
        }
        let ticker = Arc::downgrade(&inner);
        let cancel = inner.cancel.clone();
        crate::runtime::shared().spawn(async move {
            let mut interval = tokio::time::interval(TICK);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = interval.tick() => {}
                }
                let Some(inner) = ticker.upgrade() else {
                    return;
                };
                if inner.foreground.load(Ordering::Acquire) {
                    inner.tick();
                }
            }
        });
        Ok(Self { inner })
    }

    pub fn config(&self) -> &ClientConfig {
        &self.inner.config
    }

    pub fn is_demo(&self) -> bool {
        self.inner.is_demo()
    }

    pub fn device_id(&self) -> &str {
        &self.inner.config.device_id
    }

    pub fn user_id(&self) -> &str {
        self.inner.credentials.user_id()
    }

    pub fn org_id(&self) -> &str {
        self.inner.credentials.org_id()
    }

    pub fn shutdown(&self) {
        match self.inner.backend() {
            Backend::Demo(demo) => demo.stop(),
            Backend::Live(live) => {
                live.flush_registry(&self.inner);
                live.stop();
            }
        }
        self.inner.cancel.cancel();
        lock(&self.inner.sessions).clear();
        self.inner.attachment_cache.clear();
    }

    pub fn update_tokens(&self, tokens: AuthTokens) {
        self.inner.tokens.update_tokens(tokens);
    }

    pub fn workspace(&self) -> Arc<WorkspaceSnapshot> {
        self.inner.workspace.snapshot()
    }

    /// [`Self::workspace`] for an app that keeps a copy of it: what moved since the copy's `revision`.
    pub fn workspace_since(&self, revision: u64) -> WorkspaceChange {
        self.inner.workspace.since(revision)
    }

    /// The threads of a chat, as every app lists them.
    pub fn threads_of(&self, chat_id: &str) -> crate::ThreadList {
        self.inner.workspace.threads_of(chat_id)
    }

    pub fn connectivity(&self) -> Connectivity {
        self.inner.connectivity()
    }

    pub fn chat(&self, chat_id: &str) -> Option<zeron_proto::Chat> {
        self.inner.workspace.chat(chat_id)
    }

    pub fn limit_resume(&self, chat_id: &str) -> Option<zeron_proto::LimitResume> {
        self.inner.workspace.limit(chat_id)
    }

    pub async fn resolve_limit_offer(&self, chat_id: &str, choice: &str) -> Result<bool> {
        self.limit_rpc(
            chat_id,
            zeron_rpc::methods::RESOLVE_LIMIT_OFFER,
            serde_json::json!({ "chatId": chat_id, "choice": choice }),
        )
        .await
    }

    pub async fn set_limit_resume(&self, chat_id: &str, auto: bool) -> Result<bool> {
        self.limit_rpc(
            chat_id,
            zeron_rpc::methods::SET_LIMIT_RESUME,
            serde_json::json!({ "chatId": chat_id, "auto": auto }),
        )
        .await
    }

    pub async fn chat_usage(&self, chat_id: &str) -> Result<Option<(String, f32)>> {
        let chat = self
            .chat(chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let Some(harness) = chat.config.as_ref().map(|c| c.harness) else {
            return Ok(None);
        };
        let reply = self
            .inner
            .host_rpc(
                &chat.device_id,
                zeron_rpc::methods::LIST_AGENT_ACCOUNTS,
                serde_json::json!({ "forceUsage": false }),
            )
            .await?;
        let snapshot: zeron_proto::AgentAccountsSnapshot =
            serde_json::from_value(reply).map_err(|e| ClientError::HostError(e.to_string()))?;
        Ok(snapshot
            .busiest_window(harness)
            .map(|(label, fraction)| (label.to_owned(), fraction)))
    }

    pub async fn fetch_tool_blob(&self, blob_ref: &str) -> Result<String> {
        let chat_id = blob_ref.split_once('/').map_or(blob_ref, |(chat, _)| chat);
        let device = self.device_of_doc(chat_id)?;
        let reply = self
            .inner
            .host_rpc(
                &device,
                zeron_rpc::methods::FETCH_TOOL_BLOB,
                serde_json::json!({ "blobRef": blob_ref }),
            )
            .await?;
        Ok(reply["text"].as_str().unwrap_or_default().to_owned())
    }

    /// A finished tool call's whole result, kept by the chat's host alone.
    pub async fn read_tool_output(
        &self,
        doc_id: &str,
        tool_id: &str,
        execution_key: Option<&str>,
    ) -> Result<ToolOutput> {
        const CHUNKS: usize = 64;
        let device = self.device_of_doc(doc_id)?;
        let mut params = serde_json::json!({ "chatId": doc_id, "toolId": tool_id, "offset": 0u64 });
        if let Some(key) = execution_key {
            params["executionKey"] = key.into();
        }
        let mut text = String::new();
        let mut offset = 0;
        for _ in 0..CHUNKS {
            let reply = self
                .inner
                .host_rpc(
                    &device,
                    zeron_rpc::methods::READ_TOOL_OUTPUT,
                    params.clone(),
                )
                .await?;
            let chunk: zeron_proto::ToolOutputChunk =
                serde_json::from_value(reply).map_err(|e| ClientError::HostError(e.to_string()))?;
            text.push_str(&chunk.text);
            if chunk.done {
                return Ok(ToolOutput {
                    text,
                    trimmed: chunk.trimmed,
                    input: chunk.input,
                });
            }
            if chunk.next_offset <= offset {
                break;
            }
            offset = chunk.next_offset;
            params["offset"] = offset.into();
        }
        Err(ClientError::HostError(
            "tool output read made no progress".into(),
        ))
    }

    /// The name of the device a chat, or a subagent of it, runs on.
    pub fn host_name_of(&self, doc_id: &str) -> Option<String> {
        let device = self.device_of_doc(doc_id).ok()?;
        Some(self.workspace().device(&device)?.name.clone())
    }

    fn device_of_doc(&self, doc_id: &str) -> Result<String> {
        let chat_id = doc_id
            .split_once("--sub--")
            .map_or(doc_id, |(chat, _)| chat);
        self.chat(chat_id)
            .map(|c| c.device_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))
    }

    pub async fn chat_wallpaper(
        &self,
        device_id: &str,
        known_hash: Option<&str>,
    ) -> Result<(zeron_proto::chat_wallpaper::ChatWallpaper, Option<Vec<u8>>)> {
        use base64::Engine as _;
        use zeron_proto::chat_wallpaper::{ChatWallpaper, ChatWallpaperRequest};
        let mut request = ChatWallpaperRequest {
            offset: 0,
            hash: known_hash.map(str::to_owned),
        };
        let mut bytes = Vec::new();
        loop {
            let reply = self
                .inner
                .host_rpc(
                    device_id,
                    zeron_rpc::methods::GET_CHAT_WALLPAPER,
                    serde_json::to_value(&request)
                        .map_err(|e| ClientError::Internal(e.to_string()))?,
                )
                .await?;
            let wallpaper: ChatWallpaper =
                serde_json::from_value(reply).map_err(|e| ClientError::HostError(e.to_string()))?;
            let Some(image) = &wallpaper.image else {
                return Ok((wallpaper, None));
            };
            if request.offset == 0 && known_hash == Some(image.hash.as_str()) {
                return Ok((wallpaper, None));
            }
            bytes.extend(
                base64::engine::general_purpose::STANDARD
                    .decode(&image.data)
                    .map_err(|e| ClientError::HostError(e.to_string()))?,
            );
            if image.done {
                return Ok((wallpaper, Some(bytes)));
            }
            if image.next_offset <= request.offset {
                return Err(ClientError::HostError(
                    "wallpaper read made no progress".into(),
                ));
            }
            request = ChatWallpaperRequest {
                offset: image.next_offset,
                hash: Some(image.hash.clone()),
            };
        }
    }

    async fn limit_rpc(
        &self,
        chat_id: &str,
        method: &'static str,
        params: serde_json::Value,
    ) -> Result<bool> {
        let device = self
            .chat(chat_id)
            .map(|c| c.device_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let reply = self.inner.host_rpc(&device, method, params).await?;
        Ok(reply["changed"].as_bool().unwrap_or(false))
    }

    /// The chat's run configuration (harness/model/effort/options/sandbox).
    pub fn session_config(&self, chat_id: &str) -> Option<ChatConfig> {
        self.inner.workspace.chat(chat_id).and_then(|c| c.config)
    }

    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        self.workspace().search(query, limit)
    }

    pub fn task_detail(&self, task_id: &str) -> Option<TaskDetail> {
        let (state, _) = self.inner.workspace.state();
        crate::workspace::task_detail(&state, &self.workspace(), task_id)
    }

    pub fn task_trees(&self) -> zeron_doc::tree::IndexRows {
        let (state, _) = self.inner.workspace.state();
        crate::workspace::task_trees(&state, &self.workspace())
    }

    pub fn task_outline(&self, root_chat_id: &str) -> Vec<crate::workspace::OutlineRow> {
        let (state, _) = self.inner.workspace.state();
        let transcripts = self
            .inner
            .cores()
            .into_iter()
            .map(|core| (core.chat_id.clone(), core.snapshot().transcript_messages()))
            .collect();
        crate::workspace::task_outline(
            &state,
            &self.workspace(),
            &crate::lock(&self.inner.tree_stats),
            &transcripts,
            root_chat_id,
        )
    }

    pub fn watch_outline_docs(&self, root_chat_id: &str) -> Result<()> {
        let (state, _) = self.inner.workspace.state();
        let held: Vec<String> = lock(&self.inner.sessions).keys().cloned().collect();
        let docs =
            crate::workspace::task_outline_docs(&state, &self.workspace(), root_chat_id, &held);
        for doc in docs {
            self.open_session(&doc)?;
        }
        Ok(())
    }

    pub async fn refresh_outline_stats(&self, root_chat_id: &str) -> Result<bool> {
        let ids: Vec<String> = self
            .task_outline(root_chat_id)
            .into_iter()
            .filter_map(|row| row.node.chat_id)
            .collect();
        let (state, _) = self.inner.workspace.state();
        let Some(device_id) = state
            .chats
            .iter()
            .find(|chat| chat.id == root_chat_id)
            .map(|chat| chat.device_id.clone())
        else {
            return Ok(false);
        };
        let stats: HashMap<String, zeron_proto::SessionStats> = self
            .host_call(
                &device_id,
                zeron_rpc::methods::GET_SESSION_STATS,
                serde_json::json!({ "chatIds": ids }),
            )
            .await?;
        let mut cache = crate::lock(&self.inner.tree_stats);
        let changed = ids.iter().any(|id| cache.get(id) != stats.get(id));
        cache.extend(stats);
        Ok(changed)
    }

    fn task_host(&self, task_id: &str) -> Result<String> {
        let workspace = self.workspace();
        let page = &workspace.tasks;
        let row = [&page.needs_you, &page.working, &page.to_do, &page.done]
            .into_iter()
            .flatten()
            .find(|row| row.id == task_id)
            .ok_or_else(|| ClientError::NotFound(task_id.to_owned()))?;
        row.host
            .as_ref()
            .map(|host| host.device_id.clone())
            .or_else(|| {
                workspace
                    .devices
                    .iter()
                    .find(|d| d.is_execution_host && d.online && !d.is_self)
                    .map(|d| d.id.clone())
            })
            .ok_or_else(|| ClientError::HostUnavailable("no host is online".into()))
    }

    /// A Bot's files on `device_id`'s engine (`BotMemory`, `BotSchedule`): its answer.
    pub async fn bot_call(
        &self,
        device_id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let method = match method {
            "BotMemory" => zeron_rpc::methods::BOT_MEMORY,
            "BotSchedule" => zeron_rpc::methods::BOT_SCHEDULE,
            other => return Err(ClientError::NotFound(other.to_owned())),
        };
        self.inner.host_rpc(device_id, method, params).await
    }

    pub fn bots(&self) -> Vec<(zeron_proto::Bot, Vec<String>)> {
        self.inner.workspace.bots()
    }

    async fn mutate(&self, device_id: &str, params: serde_json::Value) -> Result<()> {
        self.inner
            .host_rpc(device_id, zeron_rpc::methods::MUTATE, params)
            .await
            .map(drop)
    }

    pub async fn set_task_completed(&self, task_id: &str, completed: bool) -> Result<()> {
        let host = self.task_host(task_id)?;
        let patch = zeron_proto::TaskPatch {
            completed: Some(completed),
            ..Default::default()
        };
        self.mutate(
            &host,
            serde_json::json!({ "op": "updateTask", "taskId": task_id, "patch": patch }),
        )
        .await
    }

    pub async fn delete_task(&self, task_id: &str) -> Result<()> {
        let host = self.task_host(task_id)?;
        self.mutate(
            &host,
            serde_json::json!({ "op": "deleteTask", "taskId": task_id }),
        )
        .await
    }

    pub async fn create_task(&self, device_id: &str, draft: TaskDraft) -> Result<String> {
        self.create_task_due(device_id, draft, None).await
    }

    /// The Today sheet's add-task row: due on today's work day, on the first
    /// online Mac.
    pub async fn add_today_task(&self, title: &str) -> Result<String> {
        let title = title.trim();
        if title.is_empty() {
            return Err(ClientError::InvalidArgument("empty task title".into()));
        }
        let devices = self.workspace().devices.clone();
        let host = devices
            .iter()
            .filter(|d| d.is_execution_host)
            .find(|d| d.online)
            .or_else(|| devices.iter().find(|d| d.is_execution_host))
            .ok_or_else(|| ClientError::HostUnavailable("no Mac to hold the task".into()))?;
        let due_on = zeron_proto::today::work_day(chrono::Local::now())
            .format("%Y-%m-%d")
            .to_string();
        let draft = TaskDraft {
            title: title.to_owned(),
            ..TaskDraft::default()
        };
        self.create_task_due(&host.id, draft, Some(due_on)).await
    }

    async fn create_task_due(
        &self,
        device_id: &str,
        draft: TaskDraft,
        due_on: Option<String>,
    ) -> Result<String> {
        let task_id = crate::new_id();
        let mut params = serde_json::json!({
            "op": "createTask",
            "taskId": task_id,
            "title": draft.title,
            "notes": draft.notes,
            "spaceId": draft.space_id,
            "dueOn": due_on,
        });
        if !draft.images.is_empty() {
            params["images"] = draft.images.into();
        }
        if !draft.context.is_empty() {
            params["context"] = draft.context.into();
        }
        self.mutate(device_id, params).await?;
        Ok(task_id)
    }

    pub async fn update_task(&self, task_id: &str, patch: zeron_proto::TaskPatch) -> Result<()> {
        let host = self.task_host(task_id)?;
        self.mutate(
            &host,
            serde_json::json!({ "op": "updateTask", "taskId": task_id, "patch": patch }),
        )
        .await
    }

    /// The engine creates the chat on whichever Mac receives the call.
    pub async fn start_task(
        &self,
        task_id: &str,
        device_id: &str,
        space_id: Option<Option<String>>,
        config: Option<ChatConfig>,
    ) -> Result<String> {
        let chat_id = crate::new_id();
        let mut params = serde_json::json!({
            "op": "startTask",
            "taskId": task_id,
            "chatId": chat_id,
            "config": config,
        });
        if let Some(space_id) = space_id {
            params["spaceId"] = space_id.into();
        }
        self.mutate(device_id, params).await?;
        Ok(chat_id)
    }

    pub async fn assign_task(&self, task_id: &str, chat_id: &str, send: bool) -> Result<()> {
        let host = self
            .inner
            .workspace
            .chat(chat_id)
            .map(|chat| chat.device_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        self.mutate(
            &host,
            serde_json::json!({
                "op": "assignTask",
                "taskId": task_id,
                "chatId": chat_id,
                "send": send,
            }),
        )
        .await
    }

    pub async fn refresh_today(&self) {
        self.ask_for_today(false).await;
    }

    /// The person asked for new figures: only an answer to a question sent after this will do.
    pub async fn refresh_today_now(&self) {
        self.ask_for_today(true).await;
    }

    async fn ask_for_today(&self, now: bool) {
        let since_ms = zeron_proto::today::work_day_start(chrono::Local::now()).timestamp_millis();
        let hosts: Vec<(String, bool)> = self
            .workspace()
            .devices
            .iter()
            .filter(|d| d.is_execution_host && d.online)
            .map(|d| {
                let prs = d
                    .capabilities
                    .iter()
                    .any(|c| c == zeron_proto::capabilities::PULL_REQUESTS_PAGE_V1);
                (d.id.clone(), prs)
            })
            .collect();
        let asks = hosts
            .iter()
            .map(|(device_id, prs)| self.ask_host_for_today(device_id, *prs, since_ms, now));
        let loaded = futures::future::join_all(asks).await;
        // A host that needed no asking has not failed.
        if loaded.iter().all(|loaded| *loaded == Some(false)) {
            self.inner.workspace.set_today_refresh(false);
            self.inner.recompute_workspace();
        }
    }

    /// Whether the host gave its share; `None` when that is there already.
    async fn ask_host_for_today(
        &self,
        device_id: &str,
        prs: bool,
        since_ms: i64,
        now: bool,
    ) -> Option<bool> {
        let came = now_ms();
        let turn = lock(&self.inner.today_asked)
            .entry(device_id.to_owned())
            .or_default()
            .turn
            .clone();
        // The list waits for a question that is out already. A person who pulls does not: it may never be answered.
        let _turn = match now {
            true => None,
            false => Some(turn.lock().await),
        };
        // A project that came or went is not in the pull requests shown.
        let same_projects = self.known_repositories(device_id).is_some();
        let (sent, prs) = {
            let mut hosts = lock(&self.inner.today_asked);
            let asked = hosts.entry(device_id.to_owned()).or_default();
            if asked.day_start != since_ms {
                (asked.day_start, asked.runs_of, asked.prs_of) = (since_ms, 0, 0);
            }
            let sent = now_ms();
            let known = fresh(asked.runs_of, sent - TODAY_FRESH_MS) || fresh(asked.sent, came - 1);
            if known && !now {
                return None;
            }
            asked.sent = sent;
            (
                sent,
                prs && (now || !same_projects || !fresh(asked.prs_of, sent - TODAY_PRS_FRESH_MS)),
            )
        };
        let request = zeron_proto::TodayRunsRequest {
            since_ms,
            chat_ids: None,
        };
        let (runs, accounts) = tokio::join!(
            self.inner.host_rpc(
                device_id,
                zeron_rpc::methods::GET_TODAY_RUNS,
                serde_json::to_value(request).unwrap_or_default(),
            ),
            self.inner.host_rpc(
                device_id,
                zeron_rpc::methods::LIST_AGENT_ACCOUNTS,
                serde_json::json!({}),
            ),
        );
        let silent = runs.is_err() && accounts.is_err();
        let runs = runs
            .ok()
            .and_then(|reply| serde_json::from_value(reply).ok());
        let accounts = accounts
            .ok()
            .and_then(|reply| serde_json::from_value(reply).ok());
        let loaded = runs.is_some();
        {
            let mut hosts = lock(&self.inner.today_asked);
            let asked = hosts.entry(device_id.to_owned()).or_default();
            // Overtaken by a later question's answer.
            if asked.day_start != since_ms || asked.runs_of >= sent {
                return None;
            }
            if loaded {
                asked.runs_of = sent;
                self.inner.workspace.set_today_refresh(true);
            }
            self.inner
                .workspace
                .put_today(device_id, runs, accounts, None);
        }
        if silent {
            return Some(false);
        }
        // The pull requests take seconds more.
        self.inner.recompute_workspace();
        if prs && let Some(prs) = self.attention_candidates(device_id, now).await {
            {
                let mut hosts = lock(&self.inner.today_asked);
                let asked = hosts.entry(device_id.to_owned()).or_default();
                if asked.prs_of >= sent {
                    return Some(loaded);
                }
                asked.prs_of = sent;
                self.inner
                    .workspace
                    .put_today(device_id, None, None, Some(prs));
            }
            self.inner.recompute_workspace();
        }
        Some(loaded)
    }

    // ── workspace writes ───────────────────────────────────────────────────

    /// Mint a chat row (born on chat2: `roomGen: 2`). The row is written
    /// before any session doc opens, so the host never reads it as legacy.
    pub fn create_session(&self, new: NewSession) -> Result<String> {
        let (state, _) = self.inner.workspace.state();
        let id = crate::new_id();
        let now = Utc::now();
        let (device_id, space_id, cwd) = match &new.target {
            SessionTarget::Project { space_id } => {
                let space = state
                    .spaces
                    .iter()
                    .find(|s| &s.id == space_id)
                    .ok_or_else(|| ClientError::NotFound(space_id.clone()))?;
                (
                    space.device_id.clone(),
                    Some(space.id.clone()),
                    new.cwd.clone().unwrap_or_else(|| space.path.clone()),
                )
            }
            SessionTarget::Projectless { device_id } => {
                let host = state
                    .devices
                    .iter()
                    .find(|d| &d.id == device_id)
                    .ok_or_else(|| ClientError::NotFound(device_id.clone()))?;
                if matches!(host.platform.as_str(), "ios" | "android" | "ipados") {
                    return Err(ClientError::InvalidArgument(
                        "that device can't host sessions".into(),
                    ));
                }
                let cwd = if host
                    .capabilities
                    .iter()
                    .any(|c| c == crate::rpc::capability::PROJECTLESS_SCRATCH_V1)
                {
                    zeron_proto::projectless::scratch_cwd(&id, now)
                } else {
                    "~".to_owned()
                };
                (device_id.clone(), None, cwd)
            }
        };
        let chat = Chat {
            title: new.title.filter(|t| !t.trim().is_empty()),
            cwd: Some(cwd),
            branch: new.branch,
            config: new.config,
            space_id,
            ..Chat::blank(id, device_id, now)
        };
        let id = chat.id.clone();
        self.inner.registry_write(|doc| doc.upsert_chat(&chat))?;
        Ok(id)
    }

    pub async fn fork_side_chat(&self, source_id: &str) -> Result<String> {
        let source = self
            .inner
            .workspace
            .chat(source_id)
            .ok_or_else(|| ClientError::NotFound(source_id.to_owned()))?;
        let chat_id = crate::new_id();
        let reply = self
            .inner
            .host_rpc(
                &source.device_id,
                zeron_rpc::methods::FORK_SIDE_CHAT,
                serde_json::json!({
                    "chatId": chat_id,
                    "sourceChatId": source.id,
                    "parentChatId": source.id,
                }),
            )
            .await?;
        match serde_json::from_value::<Chat>(reply) {
            Ok(chat) => {
                if self.inner.workspace.chat(&chat.id).is_none() {
                    self.inner.registry_write(|doc| doc.upsert_chat(&chat))?;
                } else {
                    self.inner.recompute_workspace();
                }
                Ok(chat.id)
            }
            Err(_) => Ok(chat_id),
        }
    }

    fn chat_write(
        &self,
        chat_id: &str,
        f: impl FnOnce(&mut RegistryDoc) -> std::result::Result<bool, zeron_doc::DocError>,
    ) -> Result<()> {
        if self.inner.registry_write(f)? {
            Ok(())
        } else {
            Err(ClientError::NotFound(chat_id.to_owned()))
        }
    }

    pub fn archive_session(&self, chat_id: &str) -> Result<()> {
        self.chat_write(chat_id, |doc| doc.set_chat_archived(chat_id, true))
    }

    pub fn unarchive_session(&self, chat_id: &str) -> Result<()> {
        self.inner
            .registry_write(|doc| doc.archive_chats(&[chat_id.to_owned()], &[], false))
    }

    /// What clearing the group `section_id` puts away, its main thread left standing.
    pub fn clear_group(&self, section_id: &str) -> clear_out::ClearOut {
        self.clearing(|chats, prefs| {
            clear_out::group(section_id, chats, &prefs.sections, &prefs.pinned_session_ids)
        })
    }

    /// What clearing `chat_ids` off the Settled shelf puts away.
    pub fn clear_settled(&self, chat_ids: &[String]) -> clear_out::Load {
        self.clearing(|chats, prefs| {
            clear_out::settled(chat_ids, chats, &prefs.sections, &prefs.pinned_session_ids)
        })
    }

    fn clearing<R>(
        &self,
        plan: impl FnOnce(&[clear_out::Standing], &zeron_proto::SidebarPreferences) -> R,
    ) -> R {
        let (state, prefs) = self.inner.workspace.state();
        let rows = self.workspace();
        let working = |id: &str| {
            rows.session(id).is_some_and(|row| {
                matches!(
                    row.indicator,
                    ChatIndicator::Working | ChatIndicator::AwaitingInput | ChatIndicator::Waiting
                )
            })
        };
        let chats: Vec<_> = state
            .chats
            .iter()
            .filter(|chat| !chat.archived && !chat.is_system())
            .map(|chat| clear_out::Standing::new(&chat.id, chat.relation(), working(&chat.id)))
            .collect();
        plan(&chats, &prefs.unwrap_or_default())
    }

    /// Puts a clearing away, or brings it back with its groups.
    pub fn archive_sessions(&self, load: &clear_out::Load, archived: bool) -> Result<()> {
        self.inner
            .registry_write(|doc| doc.archive_chats(&load.chat_ids, &load.section_ids, archived))
    }

    /// Settle / Unsettle, as the desktop's `setChatSettled`; holds until the chat's next message.
    pub fn set_session_settled(&self, chat_id: &str, settled: bool) -> Result<()> {
        let settle = SidebarSettle {
            settled,
            at: Utc::now(),
        };
        self.chat_write(chat_id, |doc| doc.set_chat_settle(chat_id, settle))
    }

    /// The front page's Organize and Sort choice (a local preference, as on the desktop).
    pub fn set_sidebar_view(&self, view: SidebarView) {
        self.inner.workspace.set_sidebar_view(view);
        self.inner.recompute_workspace();
    }

    /// Put a chat to sleep until `until_ms` (Unix ms; the Activity view's
    /// Asleep), or wake it now (`None`). Synced per field, on every device;
    /// the chat's host wakes it early the moment it asks for the person or
    /// fails.
    pub fn sleep_session(&self, chat_id: &str, until_ms: Option<i64>) -> Result<()> {
        let until = match until_ms {
            Some(at) => Some(
                Utc.timestamp_millis_opt(at)
                    .single()
                    .ok_or_else(|| ClientError::InvalidArgument("sleep: no such time".into()))?,
            ),
            None => None,
        };
        self.chat_write(chat_id, |doc| doc.set_chat_sleep(chat_id, until, Utc::now()))
    }

    pub async fn stop_waiting(&self, chat_id: &str) -> Result<bool> {
        let chat = self
            .inner
            .workspace
            .chat(chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let reply = self
            .inner
            .host_rpc(
                &chat.device_id,
                zeron_rpc::methods::STOP_WAITING,
                serde_json::json!({ "chatId": chat_id }),
            )
            .await?;
        Ok(reply["stopped"].as_bool().unwrap_or(false))
    }

    pub fn rename_session(&self, chat_id: &str, title: &str) -> Result<()> {
        self.chat_write(chat_id, |doc| doc.rename_chat(chat_id, title.trim()))
    }

    pub fn mark_seen(&self, chat_id: &str) {
        self.inner.mark_seen(chat_id);
    }

    pub fn set_session_config(&self, chat_id: &str, config: &ChatConfig) -> Result<()> {
        if let Some(chat) = self.inner.workspace.chat(chat_id)
            && chat
                .config
                .as_ref()
                .is_some_and(|current| current.harness != config.harness)
            && !self
                .inner
                .host_capabilities(&chat.device_id, None)
                .provider_switch
        {
            return Err(ClientError::Unsupported(
                "This chat's computer needs a newer Zeron to switch provider.".into(),
            ));
        }
        self.chat_write(chat_id, |doc| doc.set_chat_config(chat_id, config))
    }

    pub fn delete_session(&self, chat_id: &str) -> Result<()> {
        let on_cloud = self
            .inner
            .workspace
            .chat(chat_id)
            .is_some_and(|chat| zeron_proto::is_cloud_device(&chat.device_id, ""));
        let children: Vec<String> = if on_cloud {
            let (state, _) = self.inner.workspace.state();
            state
                .chats
                .iter()
                .filter(|chat| {
                    chat.is_child_of(chat_id) && zeron_proto::is_cloud_device(&chat.device_id, "")
                })
                .map(|chat| chat.id.clone())
                .collect()
        } else {
            Vec::new()
        };
        self.chat_write(chat_id, |doc| doc.delete_chat(chat_id))?;
        for child in &children {
            if let Err(err) = self.chat_write(child, |doc| doc.delete_chat(child)) {
                tracing::warn!(chat = %child, error = %err, "deleting a Cloud chat's child failed");
            }
            self.forget_local_session(child);
        }
        if on_cloud {
            self.delete_cloud_machines(std::iter::once(chat_id.to_owned()).chain(children).collect());
        }
        self.forget_local_session(chat_id);
        Ok(())
    }

    fn forget_local_session(&self, chat_id: &str) {
        let core = lock(&self.inner.sessions).remove(chat_id);
        if let Some(core) = &core {
            core.close_room();
        }
        drop(core);
        if let Some(live) = self.inner.live()
            && let Err(err) = live.store.delete_snapshot(chat_id)
        {
            tracing::debug!(error = %err, "local chat snapshot delete failed");
        }
    }

    pub async fn switch_session_ref(&self, chat_id: &str, reference: RepoRef) -> Result<()> {
        let chat = self
            .inner
            .workspace
            .chat(chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let cwd = chat
            .cwd
            .clone()
            .ok_or_else(|| ClientError::InvalidArgument("session has no working folder".into()))?;
        if let Some(worktree) = reference.worktree_path.clone() {
            if worktree != cwd {
                self.inner.registry_write(|doc| {
                    doc.set_chat_cwd(chat_id, &worktree)?;
                    doc.set_chat_branch(chat_id, &reference.name)
                })?;
            }
            return Ok(());
        }
        self.switch_ref(&chat.device_id, &cwd, &reference.name)
            .await?;
        self.inner
            .registry_write(|doc| doc.set_chat_branch(chat_id, &reference.name))?;
        Ok(())
    }

    fn pin_change(&self, change: SidebarPinChange) -> Result<()> {
        self.pin_changes(&[change])
    }

    fn pin_changes(&self, changes: &[SidebarPinChange]) -> Result<()> {
        if !self.workspace().pins_ready {
            return Err(ClientError::Unsupported("pins are not synced yet".into()));
        }
        self.inner.registry_write(|doc| {
            changes
                .iter()
                .try_for_each(|change| doc.change_sidebar_pin(change))
        })
    }

    pub fn pin_session(&self, chat_id: &str) -> Result<()> {
        let after = self
            .inner
            .workspace
            .state()
            .1
            .and_then(|p| p.pinned_session_ids.last().cloned())
            .filter(|last| last != chat_id);
        self.pin_change(SidebarPinChange::Pin {
            session_id: chat_id.to_owned(),
            after,
            before: None,
        })
    }

    pub fn pin_session_at(
        &self,
        chat_id: &str,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<()> {
        let pin = SidebarPinChange::Pin {
            session_id: chat_id.to_owned(),
            after,
            before,
        };
        let grouped = self
            .workspace()
            .session(chat_id)
            .is_some_and(|row| row.section_id.is_some());
        if !grouped {
            return self.pin_change(pin);
        }
        // A pin on a member pins its whole group, so one dropped among the pins leaves the group first.
        let leave = SidebarSectionChange::Assign {
            session_id: chat_id.to_owned(),
            section_id: None,
            after: None,
            before: None,
        };
        self.pin_changes(&[SidebarPinChange::Section { change: leave }, pin])
    }

    pub fn unpin_session(&self, chat_id: &str) -> Result<()> {
        self.pin_change(SidebarPinChange::Unpin {
            session_id: chat_id.to_owned(),
        })
    }

    pub fn move_pin(
        &self,
        chat_id: &str,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<()> {
        self.pin_change(SidebarPinChange::Move {
            session_id: chat_id.to_owned(),
            after,
            before,
        })
    }

    fn section_change(&self, change: SidebarSectionChange) -> Result<()> {
        self.pin_change(SidebarPinChange::Section { change })
    }

    pub fn create_section(&self, name: &str) -> Result<String> {
        let id = crate::new_id();
        self.section_change(SidebarSectionChange::Create {
            id: id.clone(),
            name: name.trim().to_owned(),
        })?;
        Ok(id)
    }

    pub fn rename_section(&self, section_id: &str, name: &str) -> Result<()> {
        self.section_change(SidebarSectionChange::Rename {
            id: section_id.to_owned(),
            name: name.trim().to_owned(),
        })
    }

    pub fn delete_section(&self, section_id: &str) -> Result<()> {
        self.section_change(SidebarSectionChange::Delete {
            id: section_id.to_owned(),
        })
    }

    /// Reorder a section between neighbours (either may be `None` at the ends).
    pub fn move_section(
        &self,
        section_id: &str,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<()> {
        self.section_change(SidebarSectionChange::Move {
            id: section_id.to_owned(),
            after,
            before,
        })
    }

    pub fn set_section_collapsed(&self, section_id: &str, collapsed: bool) -> Result<()> {
        self.section_change(SidebarSectionChange::Collapse {
            id: section_id.to_owned(),
            collapsed,
        })
    }

    pub fn assign_section(&self, chat_id: &str, section_id: Option<String>) -> Result<()> {
        self.place_session(chat_id, section_id, None, None)
    }

    pub fn place_session(
        &self,
        chat_id: &str,
        section_id: Option<String>,
        after: Option<String>,
        before: Option<String>,
    ) -> Result<()> {
        self.section_change(SidebarSectionChange::Assign {
            session_id: chat_id.to_owned(),
            section_id,
            after,
            before,
        })
    }

    pub async fn create_project(
        &self,
        device_id: &str,
        path: &str,
        git_detected: bool,
    ) -> Result<String> {
        let (state, _) = self.inner.workspace.state();
        if let Some(existing) = state
            .spaces
            .iter()
            .find(|s| s.device_id == device_id && s.path == path)
        {
            return Ok(existing.id.clone());
        }
        let space = zeron_proto::Space {
            id: crate::new_id(),
            device_id: device_id.to_owned(),
            path: path.to_owned(),
            name: None,
            git_detected,
            git_checked_at: None,
            checkout_id: None,
            repository_id: None,
            github_repo: None,
            icon: None,
            created_at: Utc::now(),
        };
        let id = space.id.clone();
        if let Some(live) = self.inner.live() {
            let asked = live
                .relay
                .call(
                    device_id,
                    zeron_rpc::methods::MUTATE,
                    serde_json::json!({
                        "op": "createSpace",
                        "spaceId": id,
                        "deviceId": device_id,
                        "path": path,
                        "gitDetected": git_detected,
                    }),
                )
                .await;
            match asked {
                Ok(_) => {
                    for _ in 0..50 {
                        if self
                            .inner
                            .workspace
                            .state()
                            .0
                            .spaces
                            .iter()
                            .any(|s| s.id == id)
                        {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    self.inner.recompute_workspace();
                    return Ok(id);
                }
                Err(err) => {
                    tracing::info!(error = %err, "createSpace via host failed; writing locally")
                }
            }
        }
        self.inner.registry_write(|doc| doc.upsert_space(&space))?;
        Ok(id)
    }

    pub fn rename_project(&self, space_id: &str, name: Option<&str>) -> Result<()> {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        if self
            .inner
            .registry_write(|doc| doc.rename_space(space_id, name))?
        {
            Ok(())
        } else {
            Err(ClientError::NotFound(space_id.to_owned()))
        }
    }

    pub fn delete_project(&self, space_id: &str) -> Result<()> {
        let mut cloud_chats = Vec::new();
        let deleted = self.inner.registry_write(|doc| {
            cloud_chats = doc
                .read_chats()?
                .into_iter()
                .filter(|chat| {
                    chat.space_id.as_deref() == Some(space_id)
                        && zeron_proto::is_cloud_device(&chat.device_id, "")
                })
                .map(|chat| chat.id)
                .collect();
            doc.delete_space(space_id)
        })?;
        self.delete_cloud_machines(cloud_chats);
        let mut sessions = lock(&self.inner.sessions);
        for chat_id in deleted.chat_ids {
            sessions.remove(&chat_id);
        }
        Ok(())
    }

    /// A chat the host just created reaches this device by registry sync;
    /// opening it before then finds nothing.
    pub(crate) async fn host_created_chat(&self, reply: serde_json::Value) -> Result<String> {
        let chat: Chat =
            serde_json::from_value(reply).map_err(|err| ClientError::HostError(err.to_string()))?;
        for _ in 0..100 {
            if self.inner.workspace.chat(&chat.id).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.inner.recompute_workspace();
        Ok(chat.id)
    }

    // ── sessions ───────────────────────────────────────────────────────────

    /// Open (or return the already-open) session. Instant: the local
    /// snapshot renders first; sync follows in the background.
    pub fn open_session(&self, chat_id: &str) -> Result<SessionHandle> {
        let mut loading = lock(&self.inner.loading);
        while loading.contains(chat_id) {
            loading = self
                .inner
                .load_ended
                .wait(loading)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if let Some(core) = self.inner.session_core(chat_id) {
            return Ok(SessionHandle { core });
        }
        loading.insert(chat_id.to_owned());
        drop(loading);
        let _load = Loading {
            client: &self.inner,
            chat_id,
        };
        self.load_session(chat_id)
    }

    fn load_session(&self, chat_id: &str) -> Result<SessionHandle> {
        if self.inner.workspace.chat(chat_id).is_none() {
            return Err(ClientError::NotFound(chat_id.to_owned()));
        }
        let mut journaled = 0;
        let (doc, cursor, hydrated) = match self.inner.backend() {
            Backend::Demo(demo) => (demo.session_doc(chat_id)?, 0, true),
            Backend::Live(live) => {
                let local = crate::live::room::load_local(&live.store, chat_id);
                journaled = local.journaled;
                (local.doc, local.cursor, local.had_content)
            }
        };
        let core = SessionCore::new(chat_id, &self.inner, doc, cursor);
        core.set_journaled(journaled);
        {
            let mut sessions = lock(&self.inner.sessions);
            if self.inner.cancel.is_cancelled() {
                return Err(ClientError::Closed);
            }
            // Deleted while it was read: whoever deleted it has looked in the map, or waits here to.
            if self.inner.workspace.chat(chat_id).is_none() {
                return Err(ClientError::NotFound(chat_id.to_owned()));
            }
            sessions.insert(chat_id.to_owned(), core.clone());
        }
        if hydrated {
            core.set_hydrated();
        }
        core.ensure_room(&self.inner);
        core.touch();
        core.refresh();
        let on_cloud = self
            .inner
            .workspace
            .snapshot()
            .session(chat_id)
            .is_some_and(|row| zeron_proto::is_cloud_device(&row.device_id, ""));
        if on_cloud {
            self.inner.glance_cloud_sessions();
        }
        if let Some(live) = self.inner.live()
            && core.send_state().is_some()
            && live
                .store
                .sync_job_version(chat_id, crate::live::delivery::JOB)
                .ok()
                == Some(None)
        {
            self.inner.nudge_host(chat_id);
        }
        if let Some(device_id) = self
            .inner
            .workspace
            .snapshot()
            .session(chat_id)
            .map(|row| row.device_id.clone())
            && !device_id.is_empty()
            && !lock(&self.inner.harness_catalogs).contains_key(&device_id)
        {
            let client = self.clone();
            crate::runtime::shared().spawn(async move {
                client.list_harnesses(&device_id).await;
            });
        }
        if let Some(demo) = self.inner.demo() {
            demo.session_opened(&core);
        }
        self.inner.evict_sessions();
        Ok(SessionHandle { core })
    }

    /// The session if it is loaded: `None` as well while another caller loads it.
    pub fn session(&self, chat_id: &str) -> Option<SessionHandle> {
        let loading = lock(&self.inner.loading);
        if loading.contains(chat_id) {
            return None;
        }
        self.inner
            .session_core(chat_id)
            .map(|core| SessionHandle { core })
    }

    pub fn close_session(&self, chat_id: &str) {
        if let Some(handle) = self.session(chat_id) {
            handle.set_view_attached(false);
        }
        self.inner.evict_sessions();
    }

    pub async fn list_harnesses(&self, device_id: &str) -> Vec<HarnessInfo> {
        if let Some(list) = catalog::harnesses_without_asking(device_id) {
            return list;
        }
        let list = match self.inner.backend() {
            Backend::Demo(demo) => {
                crate::providers::with_demo_toggles(true, demo.list_harnesses(device_id).await)
            }
            Backend::Live(live) => {
                let cache = catalog::DiskCatalog::new(&self.inner.config.data_dir);
                // What it could do last time holds until it answers: a host slow to answer isn't one that can't steer.
                if !lock(&self.inner.harness_catalogs).contains_key(device_id)
                    && let Some(list) = cache.harnesses(device_id)
                {
                    self.put_harnesses(device_id, list);
                }
                let reply = live
                    .relay
                    .call(
                        device_id,
                        zeron_rpc::methods::LIST_HARNESSES,
                        serde_json::json!({}),
                    )
                    .await
                    .and_then(|v| {
                        serde_json::from_value::<Vec<HarnessInfo>>(v)
                            .map_err(|e| ClientError::HostError(e.to_string()))
                    });
                match reply {
                    Ok(list) => {
                        let list: Vec<HarnessInfo> =
                            list.into_iter().filter(|h| h.id != "mock").collect();
                        cache.put_harnesses(device_id, &list);
                        list
                    }
                    Err(err) => {
                        tracing::debug!(device = %device_id, error = %err, "ListHarnesses failed; using cache");
                        // A made-up list is an answer for this caller alone: kept, the host would not be asked again.
                        return cache
                            .harnesses(device_id)
                            .unwrap_or_else(catalog::fallback_harnesses);
                    }
                }
            }
        };
        self.put_harnesses(device_id, list.clone());
        list
    }

    fn put_harnesses(&self, device_id: &str, list: Vec<HarnessInfo>) {
        lock(&self.inner.harness_catalogs).insert(device_id.to_owned(), list);
        self.inner.recompute_workspace();
        for core in self.inner.cores() {
            core.recompute_composer(&self.inner);
        }
    }

    pub async fn list_models(&self, device_id: &str, harness: &str) -> Vec<ModelInfo> {
        let provider = ModelProvider::agent(harness);
        match self.ask_models(device_id, &provider, false).await {
            Ok(list) if !list.is_empty() => return list,
            _ => {}
        }
        let known = self.known_models(device_id, harness);
        if known.is_empty() {
            return catalog::fallback_models(harness);
        }
        catalog::learn_labels(harness, &known);
        known
    }

    pub async fn register_push_target(
        &self,
        token: &str,
        environment: &str,
        prefs: PushPrefs,
    ) -> Result<()> {
        let Some(live) = self.inner.live() else {
            return Ok(());
        };
        let url = crate::live::urls::registry_push_target(
            &live.edge,
            self.inner.credentials.org_id(),
            &self.inner.config.device_id,
        );
        let token_value = self.inner.tokens.bearer().await?;
        let body = serde_json::json!({
            "token": token,
            "environment": environment,
            "prefs": { "done": prefs.done, "input": prefs.input, "failed": prefs.failed },
        });
        let response = crate::auth::http()
            .post(url)
            .bearer_auth(token_value)
            .json(&body)
            .send()
            .await
            .map_err(|e| ClientError::Network(e.to_string()))?;
        if !response.status().is_success() {
            return Err(ClientError::HostError(format!(
                "push registration http {}",
                response.status()
            )));
        }
        Ok(())
    }

    pub async fn unregister_push_target(&self) -> Result<()> {
        let Some(live) = self.inner.live() else {
            return Ok(());
        };
        let url = crate::live::urls::registry_push_target(
            &live.edge,
            self.inner.credentials.org_id(),
            &self.inner.config.device_id,
        );
        let token_value = self.inner.tokens.bearer().await?;
        let response = crate::auth::http()
            .delete(url)
            .bearer_auth(token_value)
            .send()
            .await
            .map_err(|e| ClientError::Network(e.to_string()))?;
        if !response.status().is_success() {
            return Err(ClientError::HostError(format!(
                "push removal http {}",
                response.status()
            )));
        }
        Ok(())
    }

    pub async fn list_refs(&self, device_id: &str, repo_path: &str) -> Result<Vec<RepoRef>> {
        match self.inner.backend() {
            Backend::Demo(demo) => demo.list_refs(repo_path).await,
            Backend::Live(live) => {
                let value = live
                    .relay
                    .call(
                        device_id,
                        zeron_rpc::methods::LIST_REFS,
                        serde_json::json!({ "repoPath": repo_path }),
                    )
                    .await?;
                serde_json::from_value(value).map_err(|e| ClientError::HostError(e.to_string()))
            }
        }
    }

    pub async fn search_files(
        &self,
        device_id: &str,
        chat_id: Option<String>,
        space_id: Option<String>,
        query: &str,
    ) -> Result<Vec<zeron_proto::FileSearchMatch>> {
        match self.inner.backend() {
            Backend::Demo(_) => {
                let terms = crate::search::terms(query);
                Ok(crate::demo::files::PROJECT
                    .iter()
                    .filter(|p| crate::search::all_in(p, &terms))
                    .map(|p| zeron_proto::FileSearchMatch {
                        path: (*p).to_owned(),
                        is_dir: false,
                    })
                    .collect())
            }
            Backend::Live(live) => {
                let value = live
                    .relay
                    .call(
                        device_id,
                        zeron_rpc::methods::SEARCH_FILES,
                        serde_json::json!({ "query": query, "chatId": chat_id, "spaceId": space_id }),
                    )
                    .await?;
                serde_json::from_value(value).map_err(|e| ClientError::HostError(e.to_string()))
            }
        }
    }

    pub async fn list_folders(
        &self,
        device_id: &str,
        path: Option<String>,
    ) -> Result<FolderListing> {
        match self.inner.backend() {
            Backend::Demo(demo) => demo.list_folders(device_id, path).await,
            Backend::Live(live) => {
                let params = match path.filter(|p| !p.is_empty()) {
                    Some(path) => serde_json::json!({ "path": path }),
                    None => serde_json::json!({}),
                };
                let value = live
                    .relay
                    .call(device_id, zeron_rpc::methods::LIST_FOLDERS, params)
                    .await?;
                serde_json::from_value(value).map_err(|e| ClientError::HostError(e.to_string()))
            }
        }
    }

    pub async fn switch_ref(&self, device_id: &str, repo_path: &str, ref_name: &str) -> Result<()> {
        match self.inner.backend() {
            Backend::Demo(demo) => demo.switch_ref(repo_path, ref_name).await,
            Backend::Live(live) => live
                .relay
                .call(
                    device_id,
                    zeron_rpc::methods::SWITCH_REF,
                    serde_json::json!({ "repoPath": repo_path, "refName": ref_name }),
                )
                .await
                .map(|_| ()),
        }
    }

    pub async fn create_worktree(
        &self,
        device_id: &str,
        space_id: &str,
        repo_path: &str,
        branch: &str,
    ) -> Result<String> {
        match self.inner.backend() {
            Backend::Demo(demo) => demo.create_worktree(repo_path, branch).await,
            Backend::Live(live) => {
                let mut params = serde_json::json!({ "repoPath": repo_path, "branch": branch });
                if !space_id.is_empty() {
                    params["spaceId"] = serde_json::Value::String(space_id.to_owned());
                }
                let value = live
                    .relay
                    .call(device_id, zeron_rpc::methods::CREATE_WORKTREE, params)
                    .await?;
                value
                    .get("path")
                    .and_then(|p| p.as_str())
                    .map(str::to_owned)
                    .ok_or_else(|| ClientError::HostError("CreateWorktree returned no path".into()))
            }
        }
    }

    pub async fn upload_attachment(
        &self,
        device_id: &str,
        name: &str,
        data: Vec<u8>,
        progress: Option<ProgressFn>,
    ) -> Result<String> {
        if data.len() > attachments::MAX_ATTACHMENT_BYTES {
            return Err(ClientError::InvalidArgument(format!(
                "{name} is larger than 24 MB"
            )));
        }
        match self.inner.backend() {
            Backend::Demo(demo) => {
                demo.upload(&self.inner, device_id, name, data, progress)
                    .await
            }
            Backend::Live(live) => {
                let upload_id = crate::new_id();
                let file_name = attachments::upload_file_name(name);
                let path = live
                    .relay
                    .upload(
                        device_id,
                        &upload_id,
                        &file_name,
                        &data,
                        &Default::default(),
                        None,
                        progress,
                    )
                    .await?;
                self.inner
                    .attachment_cache
                    .put(device_id, &path, Arc::new(data));
                Ok(path)
            }
        }
    }

    pub async fn read_attachment(&self, device_id: &str, path: &str) -> Result<Arc<Vec<u8>>> {
        // One this phone sent may still be here, and its host may not have it.
        if let Some((upload_id, _)) = attachments::parse_pending_ref(path)
            && let Some((_, bytes)) = self.inner.live().and_then(|live| live.escorts.load(upload_id))
        {
            return Ok(Arc::new(bytes));
        }
        let place = Place::Whole(path.to_owned());
        let device = device_id.to_owned();
        let fit = None;
        let file = attachments::read(self, &Remote { device, place, fit }).await?;
        Ok(file.bytes)
    }

    pub fn set_network_online(&self, online: bool) {
        let was = self.inner.path_online.swap(online, Ordering::AcqRel);
        self.inner.path_report.send_if_modified(|path| {
            let changed = *path != Some(online);
            *path = Some(online);
            changed
        });
        if !self.inner.is_demo() {
            zeron_sync::wake::set_path_online(online);
        }
        if was != online {
            self.inner.recompute_connectivity();
            if online && let Some(live) = self.inner.live() {
                live.kick();
                self.kick_rooms();
            }
            if online {
                self.network_path_changed();
            }
        }
    }

    pub fn network_path_changed(&self) {
        if let Some(live) = self.inner.live() {
            if let Some(direct) = live.direct() {
                direct.network_changed();
            }
            live.relay.path_changed();
            live.kick();
            self.kick_rooms();
        }
        self.inner.terminals_wake.notify_waiters();
    }

    pub fn warm_direct(&self, chat_id: &str) {
        if let (Some(direct), Ok(device)) = (
            self.inner.live().and_then(|live| live.direct()),
            self.chat_host(chat_id),
        ) {
            direct.warm(&device);
        }
    }

    pub fn on_foreground(&self) {
        self.inner.foreground.store(true, Ordering::Release);
        self.inner.foregrounded_ms.store(now_ms(), Ordering::Relaxed);
        if !self.inner.is_demo() {
            zeron_sync::wake::set_resting(false);
        }
        if let Some(direct) = self.inner.live().and_then(|live| live.direct()) {
            direct.rest(false);
        }
        let away = lock(&self.inner.backgrounded_at)
            .take()
            .map(|at| at.age())
            .unwrap_or_default();
        if let Some(direct) = self.inner.live().and_then(|live| live.direct()) {
            direct.foreground(away);
        }
        self.inner.terminals_wake.notify_waiters();
        if let Some(live) = self.inner.live() {
            let sockets_cut = away >= SUSPENSION_CUTS_SOCKETS;
            if sockets_cut {
                live.redial_registry();
            } else {
                live.kick();
            }
            live.probe_health();
            self.kick_rooms();
            if sockets_cut {
                for core in self.inner.cores() {
                    if core.view_attached()
                        && let Some(room) = core.room()
                    {
                        room.redial();
                        core.doubt_the_text();
                    }
                }
                live.relay.redial();
            }
            live.relay.clear_unsupported();
            self.inner.reconcile_watches();
        }
        self.inner.tick();
    }

    pub fn on_background(&self) {
        self.inner.foreground.store(false, Ordering::Release);
        *lock(&self.inner.backgrounded_at) = Some(zeron_sync::wake::Moment::now());
        if let Some(live) = self.inner.live() {
            live.relay.stop_watches();
            live.flush_registry(&self.inner);
            for core in self.inner.cores() {
                core.flush();
                core.refresh_relay(&self.inner);
            }
        }
    }

    pub fn on_background_idle(&self) {
        if self.inner.is_demo() || self.inner.foreground.load(Ordering::Acquire) {
            return;
        }
        zeron_sync::wake::set_resting(true);
        if let Some(live) = self.inner.live() {
            live.relay.release();
            if let Some(direct) = live.direct() {
                direct.rest(true);
            }
        }
    }

    fn kick_rooms(&self) {
        for core in self.inner.cores() {
            if let Some(room) = core.room() {
                room.kick();
            }
        }
    }

    pub fn preload_sessions(&self) {
        let workspace = self.workspace();
        let front = &workspace.front;
        let candidates = front
            .pinned
            .iter()
            .chain(front.sections.iter().flat_map(|s| s.sessions.iter()))
            .chain(front.recent.iter())
            .filter(|row| row.room_gen >= 2);
        for row in candidates.take(PRELOAD_CAP) {
            if self.inner.session_core(&row.id).is_none() {
                let _ = self.open_session(&row.id);
            }
        }
    }

    pub fn open_session_ids(&self) -> Vec<String> {
        let mut cores = self.inner.cores();
        cores.sort_by_key(|c| std::cmp::Reverse(c.touched_ms()));
        cores.iter().map(|c| c.chat_id.clone()).collect()
    }
}

pub(crate) fn ms(at: i64) -> chrono::DateTime<Utc> {
    Utc.timestamp_millis_opt(at)
        .single()
        .unwrap_or_else(Utc::now)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushPrefs {
    pub done: bool,
    pub input: bool,
    pub failed: bool,
}

fn newly_fresh(before: &HashMap<String, i64>, after: &HashMap<String, i64>, now: i64) -> Vec<String> {
    let fresh = |at: i64| now - at < crate::connectivity::PRESENCE_FRESH_MS;
    after
        .iter()
        .filter(|(device, at)| fresh(**at) && !before.get(*device).is_some_and(|b| fresh(*b)))
        .map(|(device, _)| device.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_counts_as_back_only_when_it_turns_fresh() {
        let fresh = crate::connectivity::PRESENCE_FRESH_MS;
        let now = 10 * fresh;
        let before = HashMap::from([("stale".to_string(), now - 2 * fresh), ("up".to_string(), now - 1)]);
        let after = HashMap::from([
            ("stale".to_string(), now),
            ("up".to_string(), now),
            ("new".to_string(), now),
            ("old".to_string(), now - 2 * fresh),
        ]);
        let mut back = newly_fresh(&before, &after, now);
        back.sort();
        assert_eq!(back, vec!["new".to_string(), "stale".to_string()]);
    }

    #[test]
    fn demo_replica_is_local_only_and_never_queues() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = ClientConfig::new("https://edge.invalid", dir.path());
        config.device_id = "ios-test".into();
        let client = Client::new(
            config,
            Credentials::Demo(Default::default()),
            Arc::new(crate::events::NullListener),
        )
        .unwrap();
        let chat_id = client
            .inner
            .workspace
            .mutate(|doc| doc.read_chats())
            .unwrap()
            .into_iter()
            .find(|c| c.is_top_level())
            .expect("seeded chat")
            .id;
        for i in 0..20 {
            client
                .rename_session(&chat_id, &format!("title {i}"))
                .unwrap();
        }
        let (pending, title) = client.inner.workspace.mutate(|doc| {
            (
                doc.pending_len(),
                doc.chat(&chat_id).unwrap().unwrap().title,
            )
        });
        assert_eq!(pending, 0);
        assert_eq!(title.as_deref(), Some("title 19"));
    }
}
