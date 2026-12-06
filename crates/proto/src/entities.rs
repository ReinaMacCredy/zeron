//! Synced entity rows (workspace doc) and local projections.
//!
//! In zeron these were synced Postgres rows; in zeron they live in the per-org
//! workspace Loro doc (see ARCHITECTURE.md §2.2) with the same field surface.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{AccessMode, HarnessId, ReasoningLevel, SandboxLevel};

/// Admission limit for new pins. Concurrent offline additions may exceed it;
/// existing pins remain visible, reorderable and removable without truncation.
pub const MAX_SIDEBAR_PINS: usize = 200;

/// Validate an optimistic projection without truncating concurrent overflow.
pub fn validate_sidebar_pin_update(
    current: &[String],
    next: &[String],
) -> Result<(), &'static str> {
    let mut seen = std::collections::HashSet::new();
    if next.iter().any(|id| id.is_empty() || !seen.insert(id)) {
        return Err("Sidebar pins must be non-empty and unique");
    }
    if next.len() > MAX_SIDEBAR_PINS && next.iter().any(|id| !current.contains(id)) {
        return Err("You can pin up to 200 sessions");
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarPreferences {
    #[serde(default)]
    pub pinned_session_ids: Vec<String>,
    #[serde(default)]
    pub sections: Vec<SidebarSection>,
}

/// A user-named sidebar section. Archived sessions retain membership so restoring
/// them restores their section; deleting the section never deletes sessions.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SidebarSection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub collapsed: bool,
}

/// Watch payload for pins. `initialized` records known cached state, including
/// an empty list; `synced` records receipt of an authoritative registry state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarPreferencesState {
    /// Monotonic within one engine attachment, not a cross-device order key.
    /// Lets clients reject older watch frames after a mutation response.
    #[serde(default)]
    pub revision: u64,
    pub synced: bool,
    pub initialized: bool,
    #[serde(default)]
    pub pinned_session_ids: Vec<String>,
    #[serde(default)]
    pub sections: Vec<SidebarSection>,
}

impl SidebarPreferencesState {
    /// A cached initialized row remains editable offline. An unknown list does not.
    pub fn can_edit(&self) -> bool {
        self.synced || self.initialized
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// First registration time (zeron devices.created_at — the Devices page
    /// "Added …" fragment). Optional so pre-existing docs stay readable.
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    /// App version the device's engine last booted with — fleet staleness at a
    /// glance (Devices page). Optional so pre-existing docs stay readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Cursor SDK selected by the owning engine; absent on older engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_sdk_version: Option<String>,
    /// Protocol/document features supported by the engine currently owning
    /// this device row. Missing on older builds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<String>,
}

impl Device {
    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|value| value == capability)
    }
}

/// A synced (device, folder) pair — the unit of organization in the sidebar.
/// Sessions belong to exactly one space; the space fixes their host device and
/// base cwd. Folders need not be git repos: `git_detected` is stamped by the
/// owning device (SpacesSync) and gates branch pickers / the diff sidebar on
/// every device without an RPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    /// Owning device — fixed at create, immutable.
    pub device_id: String,
    /// Absolute folder path on the owning device.
    pub path: String,
    /// User rename; absent ⇒ display = basename(path). As read from the
    /// registry, its repository's: the same on every copy with a shared
    /// `repository_id` (any but `local:`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Owner-stamped: is `path` inside a git work tree?
    #[serde(default)]
    pub git_detected: bool,
    /// Owner-stamped freshness timestamp of the last git check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_checked_at: Option<DateTime<Utc>>,
    /// Owner-stamped when git: canonical checkout identity of the space root
    /// (sha256(deviceId ‖ NUL ‖ git_dir)) — diff grouping key for root sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_id: Option<String>,
    /// Owner-stamped when git: identity shared by every clone and worktree of
    /// one repository — its trunk's root commit (`commit:<sha>`, which
    /// survives renames, transfers and remote spellings), else for a shallow
    /// or empty history the normalized origin remote (`host/owner/repo`),
    /// else `local:` + a device-scoped hash of the common git dir. Opaque to
    /// readers: projects with equal ids group together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    /// Owner-stamped when git: the GitHub repository (`owner/name`) of the
    /// folder's `origin` remote. When Cloud reaches it, a session in this
    /// project can run on its own Cloud machine (the checkout picker's Cloud).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    /// The picture its people chose for it (LWW, from any device); absent ⇒
    /// its default tile (its repository's artwork, else its initial). Shared
    /// by a repository's copies like `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<SpaceIcon>,
    pub created_at: DateTime<Utc>,
}

/// A project's own picture: an emoji, or an image its people uploaded (an
/// https URL), on an optional palette hue. Written whole, as one field, so a
/// switch from one kind to another never mixes them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceIcon {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// A palette hue's name (`violet`, `amber`…) for the tile behind it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<String>,
}

impl SpaceIcon {
    /// The longest emoji kept (a ZWJ family with skin tones is ~35 bytes).
    pub const MAX_EMOJI_BYTES: usize = 64;
    pub const MAX_IMAGE_URL_BYTES: usize = 1024;
    pub const MAX_HUE_BYTES: usize = 24;

    /// Trimmed, each part checked: an emoji short and without control
    /// characters, an image an https URL, a hue a lowercase word. `None`
    /// when nothing is left (the default tile); `Err` names the bad part.
    pub fn normalized(self) -> Result<Option<SpaceIcon>, &'static str> {
        let trim = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let (emoji, image, hue) = (trim(self.emoji), trim(self.image), trim(self.hue));
        if let Some(e) = &emoji
            && (e.len() > Self::MAX_EMOJI_BYTES || e.chars().any(char::is_control))
        {
            return Err("emoji");
        }
        if let Some(i) = &image
            && (i.len() > Self::MAX_IMAGE_URL_BYTES
                || !i.starts_with("https://")
                || i.chars().any(|c| c.is_control() || c.is_whitespace()))
        {
            return Err("image");
        }
        if let Some(h) = &hue
            && (h.len() > Self::MAX_HUE_BYTES || !h.chars().all(|c| c.is_ascii_lowercase()))
        {
            return Err("hue");
        }
        if emoji.is_some() && image.is_some() {
            return Err("both");
        }
        if emoji.is_none() && image.is_none() && hue.is_none() {
            return Ok(None);
        }
        Ok(Some(SpaceIcon { emoji, image, hue }))
    }
}

impl Space {
    /// Name override, else basename(path), else the path itself.
    /// Lives here (proto) so UI and engine agree on the derivation.
    pub fn display_name(&self) -> &str {
        if let Some(name) = self.name.as_deref()
            && !name.trim().is_empty()
        {
            return name;
        }
        let trimmed = self.path.trim_end_matches(['/', '\\']);
        trimmed
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", remote = "Self")]
pub struct ChatConfig {
    pub harness: HarnessId,
    pub model: Option<String>,
    pub reasoning: Option<ReasoningLevel>,
    #[serde(default)]
    pub model_options: serde_json::Map<String, serde_json::Value>,
    pub sandbox: SandboxLevel,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    /// None runs the harness's default instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Tools this chat runs without, in Claude's spelling (see
    /// [`crate::tools::ZERON_TOOL_PREFIX`]).
    #[serde(
        default,
        deserialize_with = "crate::tools::current_names",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub disabled_tools: Vec<String>,
    /// The chat's access mode; absent on chats created before modes, which
    /// ran with full access.
    #[serde(default, skip_serializing_if = "AccessMode::is_full_access")]
    pub access: AccessMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<ChatMission>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMission {
    #[serde(default)]
    pub same_agents: bool,
    #[serde(default = "approve_by_default")]
    pub approve: bool,
    #[serde(default)]
    pub size: PlanSize,
}

fn approve_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanSize {
    Small,
    #[default]
    Medium,
    Large,
    Unlimited,
}

impl PlanSize {
    pub fn cap(self) -> Option<usize> {
        match self {
            PlanSize::Small => Some(5),
            PlanSize::Medium => Some(10),
            PlanSize::Large => Some(50),
            PlanSize::Unlimited => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlanSize::Small => "Small",
            PlanSize::Medium => "Medium",
            PlanSize::Large => "Large",
            PlanSize::Unlimited => "Unlimited",
        }
    }
}

impl Serialize for ChatConfig {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ChatConfig::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ChatConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut value = serde_json::Value::deserialize(deserializer)?;
        crate::agent::legacy_access(&mut value);
        let mut config = ChatConfig::deserialize(value).map_err(serde::de::Error::custom)?;
        if config.mission.is_some() {
            config.plan = false;
        }
        Ok(config)
    }
}

/// Immutable-at-run-start repository context owned by one conversation.
///
/// This is deliberately separate from the live checkout snapshot: another
/// chat may change the branch at the same checkout without changing which
/// branch this conversation belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSourceContext {
    pub checkout_id: String,
    pub repo_root: String,
    pub cwd: String,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    pub observed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chat {
    pub id: String,
    /// Owning (host) device.
    pub device_id: String,
    pub title: Option<String>,
    pub archived: bool,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// Canonical id of the repo checkout/worktree this chat operates in.
    pub checkout_id: Option<String>,
    /// Repository identity captured for this conversation immediately before
    /// its harness run. Unlike `branch`, this is never inferred from another
    /// chat sharing the same checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_context: Option<ConversationSourceContext>,
    pub config: Option<ChatConfig>,
    pub last_message_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reply_preview: Option<String>,
    pub last_message_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// Harness-native session id of the chat's latest run — engine-owned resume
    /// continuity across engine restarts (zeron's `chats.harness_session_id`).
    /// Empty string = explicit
    /// "do not resume" tombstone after a rejected resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_session_id: Option<String>,
    /// Cwd the harness session was created under. Harness session stores are
    /// cwd-scoped (claude keys conversations by project directory), so resume
    /// is only injected when the next run launches from the same cwd.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_session_cwd: Option<String>,
    /// Slug of the harness (`HarnessId::as_str`) that owns
    /// `harness_session_id`. A resume id only means something to the harness
    /// that minted it, so a chat switched to another provider must not hand
    /// it over. `None` on rows written before the tag existed: those are
    /// taken to belong to the chat's configured harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_session_harness: Option<String>,
    /// The space this chat belongs to. Invariant: `Some` for every UI-created
    /// chat; rows with a missing/dangling space id are not rendered (the host
    /// device's repair sweep deletes its own danglers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    /// Synced LWW seen marker — compared against `last_message_at` to derive
    /// the "completed (finished but unseen)" indicator. Reading a chat on any
    /// device clears the badge everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<DateTime<Utc>>,
    /// Which sync room generation serves this chat (docs/chat2-sync.md M2):
    /// `None`/1 = legacy s2 loro room, 2 = chat2 dumb relay. The HOST flips
    /// this in the same breath as seeding the chat2 checkpoint; every device
    /// dials the room the registry names. Per-chat and instantly revertible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room_gen: Option<u32>,
    /// The chat this one is a guarded side conversation of. Set once at
    /// creation; `None` for an ordinary chat. Nesting is refused, so this
    /// chat's own id never appears here on a third chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechat_source_chat_id: Option<String>,
    /// The chat whose agent opened this one through the thread tools. Sidebar
    /// grouping only: the creator holds no authority over this chat, and the
    /// link never expires. `None` for a chat a person opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by_chat_id: Option<String>,
    /// Set, `created_by_chat_id` is this chat's parent and goes with it; unset, a thread that stays.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_child_kind"
    )]
    pub child_kind: Option<ChildKind>,
    /// A label like `created_by_chat_id`: the source holds no authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from_chat_id: Option<String>,
    /// Every harness this chat ran on before the current one, oldest first,
    /// each once (a provider switch appends the harness it left). The sidebar
    /// row and tab stack their marks ahead of the current one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_harnesses: Vec<HarnessId>,
    /// Unlike `created_by_chat_id`, the delegating chat owns this one (d67).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation: Option<Delegation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle: Option<SidebarSettle>,
    /// When the chat last left Settled; anchors it in the Inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsettled_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_tree: Option<ChatWorkTree>,
    /// Put to sleep by the person until a time (the Activity sidebar's
    /// Asleep): synced, so every device shows it asleep, and the engine that
    /// hosts the chat wakes it early the moment it starts asking for the
    /// person or fails (an ask already open when it was put to sleep is no
    /// such moment). Read it through [`Chat::sleep_state`]. Missing on older
    /// peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sleep: Option<ChatSleep>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub plan: Option<ChatPlan>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_pending: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub moved: Option<ChatMove>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMove {
    pub state: ChatMoveState,
    pub device_id: String,
    pub device: String,
    pub chat_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatMoveState {
    Pending,
    Moving,
    Moved,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatPlan {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub overview: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_doc: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub same_agents: bool,
    /// Absent on plans written before sizes: those keep only the 50-step ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<PlanSize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<ClosedPlan>,
}

impl ChatPlan {
    pub fn number(&self) -> u32 {
        self.closed
            .iter()
            .map(|plan| plan.number)
            .max()
            .map_or(1, |n| n + 1)
    }

    pub fn is_closed(&self, number: u32) -> bool {
        self.closed.iter().any(|plan| plan.number == number)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedPlan {
    pub number: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub overview: String,
    pub written_at: DateTime<Utc>,
    pub closed_at: DateTime<Utc>,
    /// The person's message the next plan answered: this plan's writes come before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChildKind {
    Side,
    Subagent,
}

impl ChildKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChildKind::Side => "side",
            ChildKind::Subagent => "subagent",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "side" => Some(ChildKind::Side),
            "subagent" => Some(ChildKind::Subagent),
            _ => None,
        }
    }
}

pub fn lenient_child_kind<'de, D>(deserializer: D) -> Result<Option<ChildKind>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(ChildKind::parse))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatWorkTree {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub state: WorkTreeState,
    #[serde(default)]
    pub dirty_files: u32,
    #[serde(default)]
    pub removed: bool,
}

impl ChatWorkTree {
    pub fn folder_name(&self) -> &str {
        std::path::Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkTreeState {
    Detached,
    Fresh,
    Ahead { commits: u32 },
    Merged,
}

pub const SETTLE_AFTER_DAYS_DEFAULT: u32 = 3;

/// Per-device; edited by hand in `harness-prefs.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SidebarSettings {
    pub settle_after_days: u32,
}

impl Default for SidebarSettings {
    fn default() -> Self {
        Self {
            settle_after_days: SETTLE_AFTER_DAYS_DEFAULT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteTarget {
    pub harness: HarnessId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningLevel>,
}

/// `source` stays a plain string so a device that does not know a newer value still reads the row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildRoute {
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub table: Option<RouteTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_until: Option<i64>,
}

/// A chat put to sleep ([`Chat::sleep`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSleep {
    /// When it wakes on its own.
    pub until: DateTime<Utc>,
    /// When it was put to sleep.
    pub at: DateTime<Utc>,
    /// Woken early (it asked for the person, or failed): when. Its time
    /// passing needs no write; [`Chat::sleep_state`] reads that from `until`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub woke_at: Option<DateTime<Utc>>,
}

/// Where a chat stands with its sleep at a moment ([`Chat::sleep_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepState {
    /// Never put to sleep, or woken and seen since.
    Awake,
    /// Asleep until then.
    Asleep { until: DateTime<Utc> },
    /// Woke then (its time came, or it asked for the person), and nobody
    /// has looked at it since.
    Woke { at: DateTime<Utc> },
}

fn lenient_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl ChildRoute {
    pub const ROUTED: &str = "routed";
    pub const CHOSEN_BY_AGENT: &str = "chosen_by_agent";
    pub const FELL_BACK: &str = "fell_back";
}

/// Holds until the chat's next message after `at`, as T3's `settledOverride` resets on activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarSettle {
    pub settled: bool,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delegation {
    pub delegated_by_chat_id: String,
    /// 1 for a child of a person-opened chat, 2 for a grandchild.
    pub depth: u32,
    /// The task message's id in this chat; the result is what the agent
    /// wrote after it.
    pub anchor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_request_id: Option<String>,
    /// The owner's turn start when it delegated; an owner Stop disposes the
    /// wakes of exactly that turn's children.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_turn_started_at: Option<DateTime<Utc>>,
    pub wake: DelegationWake,
    pub status: DelegationStatus,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel_requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<DelegationDelivery>,
    /// The result, clipped for rows; `task_status` reads the full text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub started_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub finding_outcomes: BTreeMap<String, FindingOutcome>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub findings_handed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub findings_announced: BTreeSet<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub route: Option<ChildRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<DelegationProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_facts: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationProgress {
    pub note: String,
    pub at: DateTime<Utc>,
    #[serde(default)]
    pub wakes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub woke_at: Option<DateTime<Utc>>,
}

impl Delegation {
    pub fn is_running(&self) -> bool {
        self.status == DelegationStatus::Running
    }

    pub fn finding_handed(&self, id: &str) -> bool {
        self.wake == DelegationWake::Always || self.findings_handed.contains(id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingOutcome {
    pub outcome: FindingOutcomeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingOutcomeKind {
    Fixed,
    Skipped,
    NoChange,
}

/// When a finished child wakes its owner. `SettledOnly` is a `mode: wait`
/// call: its blocking return carries the result while the owner's turn is
/// live, so only an owner that already settled is woken. `Never` is a child
/// the user started from the UI (a review), whose result the UI reads itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelegationWake {
    Always,
    SettledOnly,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelegationStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

/// Where the owner's wake for a finished child stands. `Claimed` = named by
/// a wake message not yet handed to the owner's agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelegationDelivery {
    Claimed,
    Delivered,
    Acknowledged,
    Disposed,
}

impl DelegationDelivery {
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Claimed)
    }
}

pub const SUPERVISOR_CHAT_PREFIX: &str = "supervisor-";

pub fn is_supervisor_chat(chat_id: &str) -> bool {
    chat_id.starts_with(SUPERVISOR_CHAT_PREFIX)
}

impl Chat {
    pub fn live_work_tree(&self) -> Option<&ChatWorkTree> {
        self.work_tree
            .as_ref()
            .filter(|work_tree| !work_tree.removed)
    }

    pub fn work_path(&self) -> Option<&str> {
        self.live_work_tree()
            .map(|work_tree| work_tree.path.as_str())
            .or(self.cwd.as_deref())
    }

    pub fn sidechat_expired(&self, now: DateTime<Utc>) -> bool {
        self.sidechat_source_chat_id.is_some()
            && now.signed_duration_since(self.created_at)
                >= chrono::Duration::hours(crate::sidechat::SIDECHAT_LIFETIME_HOURS)
    }

    pub fn live_sidechat_source(&self, now: DateTime<Utc>) -> Option<&str> {
        self.sidechat_source_chat_id
            .as_deref()
            .filter(|_| !self.archived && !self.sidechat_expired(now))
    }

    /// A session the user sees in chat lists: neither a delegated child nor a
    /// hidden system chat.
    pub fn is_top_level(&self) -> bool {
        self.delegated_by().is_none() && !self.is_system()
    }

    pub fn is_system(&self) -> bool {
        crate::voice::is_orchestrator_chat(&self.id) || is_supervisor_chat(&self.id)
    }

    pub fn has_plan(&self) -> bool {
        self.plan.is_some()
    }

    pub fn plan_number(&self) -> u32 {
        self.plan.as_ref().map_or(1, ChatPlan::number)
    }

    pub fn in_current_plan(&self, step: &TaskStep) -> bool {
        !self.plan.as_ref().is_some_and(|plan| plan.is_closed(step.plan))
    }

    pub fn mission(&self) -> Option<ChatMission> {
        self.config
            .as_ref()
            .and_then(|config| config.mission)
            .filter(|_| self.sidechat_source_chat_id.is_none())
    }

    /// True when this chat syncs over the chat2 dumb relay.
    pub fn on_chat2(&self) -> bool {
        self.room_gen.unwrap_or(1) >= 2
    }

    pub fn delegated_by(&self) -> Option<&str> {
        self.delegation
            .as_ref()
            .map(|d| d.delegated_by_chat_id.as_str())
    }

    pub fn opened_from(&self) -> Option<&str> {
        self.sidechat_source_chat_id
            .as_deref()
            .or(self.forked_from_chat_id.as_deref())
            .or(self.created_by_chat_id.as_deref())
    }

    pub fn is_person_opened(&self) -> bool {
        self.created_by_chat_id.is_none() && self.delegation.is_none() && !self.is_system()
    }

    /// Whether `chat_id` opened, delegated, or is the side-chat source of this chat.
    pub fn is_child_of(&self, chat_id: &str) -> bool {
        [
            self.created_by_chat_id.as_deref(),
            self.sidechat_source_chat_id.as_deref(),
            self.delegated_by(),
        ]
        .contains(&Some(chat_id))
    }
}

impl Chat {
    pub fn display_title(&self) -> String {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or("New session")
            .to_owned()
    }

    /// Every harness the chat has run on, oldest first, the current one last:
    /// the marks a session row or tab stacks. Empty before it has a config.
    pub fn harness_marks(&self) -> Vec<HarnessId> {
        let mut marks = self.previous_harnesses.clone();
        if let Some(current) = self.config.as_ref().map(|c| c.harness) {
            marks.retain(|h| *h != current);
            marks.push(current);
        }
        marks
    }
}

impl Chat {
    /// Ignores the live status; Working and AwaitingInput chats never settle.
    /// A chat with no messages never settles on its own, as in T3.
    pub fn settled_at(&self, after_days: u32, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self.live_settle() {
            Some(settle) => settle.settled.then_some(settle.at),
            None => self
                .last_message_at
                .filter(|at| *at < now - chrono::Duration::days(i64::from(after_days))),
        }
    }

    pub fn live_settle(&self) -> Option<SidebarSettle> {
        let activity = self.last_message_at;
        self.settle
            .filter(|settle| activity.is_none_or(|at| at <= settle.at))
    }

    /// [`Chat::settled_at`] for a row showing `status`: a live turn keeps it in the Inbox.
    pub fn inbox_settled_at(
        &self,
        status: ChatIndicator,
        after_days: u32,
        now: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        if matches!(
            status,
            ChatIndicator::Working | ChatIndicator::AwaitingInput | ChatIndicator::Waiting
        ) {
            return None;
        }
        self.settled_at(after_days, now)
    }

    /// True when the chat has activity the user hasn't seen on any device.
    pub fn unseen(&self) -> bool {
        self.seen_marks().unseen()
    }

    /// What its display status reads from the chat itself.
    pub fn seen_marks(&self) -> SeenMarks {
        SeenMarks {
            last_message_at: self.last_message_at,
            last_seen_at: self.last_seen_at,
        }
    }

    /// Its sleep at `now` ([`ChatSleep::state`]). Pure.
    pub fn sleep_state(&self, now: DateTime<Utc>) -> SleepState {
        self.sleep
            .as_ref()
            .map_or(SleepState::Awake, |sleep| sleep.state(self.last_seen_at, now))
    }
}

/// What a chat's display status reads from the chat itself: when it last
/// said something, and when it was last seen. A viewport that holds chats
/// as raw rows reads these two and derives the status as every other does
/// ([`crate::view::display_status_from`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeenMarks {
    pub last_message_at: Option<DateTime<Utc>>,
    pub last_seen_at: Option<DateTime<Utc>>,
}

impl SeenMarks {
    /// It said something since it was last seen.
    pub fn unseen(&self) -> bool {
        match (self.last_message_at, self.last_seen_at) {
            (Some(msg), Some(seen)) => msg > seen,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }
}

impl ChatSleep {
    /// Where its chat stands at `now`, last seen at `last_seen_at`: asleep
    /// until its time unless woken early; once woken, "woke" until the chat
    /// is seen after it woke. Pure.
    pub fn state(&self, last_seen_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> SleepState {
        let woke = match self.woke_at {
            Some(at) => at,
            None if self.until > now => return SleepState::Asleep { until: self.until },
            None => self.until,
        };
        if last_seen_at.is_some_and(|seen| seen >= woke) {
            SleepState::Awake
        } else {
            SleepState::Woke { at: woke }
        }
    }
}

/// Display status for a chat row/tab: the four user-facing states plus a
/// distinct Errored. Derived — never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatIndicator {
    Working,
    AwaitingInput,
    /// It waits on work it started: after its turn ended, on what will wake it
    /// (a background agent, a command it said it waits on, a child chat it
    /// delegated to), or mid-turn with nothing else running but a tool call
    /// blocked on another chat. Not finished, not working, nothing for the
    /// person yet.
    Waiting,
    Errored,
    /// Finished running (or errored out) but not seen yet on any device.
    Completed,
    Idle,
}

/// Derive display status from fresh evidence. Use `view::display_status` at
/// presentation boundaries; it handles stale activity without inventing success.
pub fn chat_indicator(chat: &Chat, live: Option<&Session>) -> ChatIndicator {
    indicator_from(chat.seen_marks(), live, true)
}

pub(crate) fn indicator_from(
    chat: SeenMarks,
    live: Option<&Session>,
    terminal_activity: bool,
) -> ChatIndicator {
    let terminal = live
        .filter(|_| terminal_activity)
        .and_then(|s| s.terminal_activity.as_ref());
    let terminal_unseen = terminal.is_some_and(|activity| {
        chat.last_seen_at
            .is_none_or(|seen| activity.updated_at > seen)
    });
    match live.map(|s| {
        if terminal_activity {
            s.activity_status()
        } else {
            s.status
        }
    }) {
        // All its turn does is wait for another chat.
        Some(SessionStatus::Working)
            if live.is_some_and(|s| s.status == SessionStatus::Working && s.blocked_on_wait) =>
        {
            ChatIndicator::Waiting
        }
        Some(SessionStatus::Working) => ChatIndicator::Working,
        Some(SessionStatus::AwaitingInput) => ChatIndicator::AwaitingInput,
        Some(SessionStatus::Idle) if live.is_some_and(|s| s.waiting.is_some()) => {
            ChatIndicator::Waiting
        }
        _ if live.is_some_and(|s| s.status == SessionStatus::Errored) && chat.unseen()
            || terminal_unseen
                && terminal.is_some_and(|a| a.report.state == crate::ProgramState::Error) =>
        {
            ChatIndicator::Errored
        }
        _ if terminal_unseen
            && terminal.is_some_and(|a| a.report.state == crate::ProgramState::Done) =>
        {
            ChatIndicator::Completed
        }
        _ if chat.unseen()
            && !live.is_some_and(|s| {
                s.last_turn_outcome
                    .is_some_and(|o| o.status == crate::DoneStatus::Interrupted)
            }) =>
        {
            ChatIndicator::Completed
        }
        _ => ChatIndicator::Idle,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub order_key: String,
    #[serde(default)]
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    Delegated,
    OpenedFrom,
    ForkedFrom,
    SidechatOf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadLink {
    pub parent: String,
    pub kind: LinkKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
}

/// Only `Delegated` is step-like; the other kinds are labels.
pub fn thread_link(chat: &Chat, steps: &[TaskStep]) -> Option<ThreadLink> {
    if chat.is_system() {
        return None;
    }
    let link = |parent: &str, kind, step_id| {
        Some(ThreadLink {
            parent: parent.to_string(),
            kind,
            step_id,
        })
    };
    let step_under = |parent: &str| {
        steps
            .iter()
            .filter(|step| !step.deleted && step.chat_id.as_deref() == Some(chat.id.as_str()))
            .filter(|step| step.owner_chat_id == parent)
            .max_by_key(|step| step.outcome.is_none())
            .or_else(|| {
                steps
                    .iter()
                    .filter(|step| !step.deleted && step.owner_chat_id == parent)
                    .find(|step| step.earlier.contains(&chat.id))
            })
            .map(|step| step.id.clone())
    };
    if let Some(source) = &chat.forked_from_chat_id {
        return link(source, LinkKind::ForkedFrom, None);
    }
    if let Some(owner) = chat.delegated_by() {
        return link(owner, LinkKind::Delegated, step_under(owner));
    }
    if let Some(creator) = &chat.created_by_chat_id {
        return match step_under(creator) {
            Some(step) => link(creator, LinkKind::Delegated, Some(step)),
            None => link(creator, LinkKind::OpenedFrom, None),
        };
    }
    if let Some(source) = &chat.sidechat_source_chat_id {
        return link(source, LinkKind::SidechatOf, None);
    }
    None
}

/// A sidechat or a fork roots its own tree: neither link makes it a child.
pub fn tree_path<'a>(chat: &'a Chat, chats: &'a [Chat], steps: &[TaskStep]) -> Vec<&'a Chat> {
    let mut path = vec![chat];
    while let Some(parent) = path
        .last()
        .and_then(|node| thread_link(node, steps))
        .filter(|link| matches!(link.kind, LinkKind::Delegated | LinkKind::OpenedFrom))
        .and_then(|link| chats.iter().find(|chat| chat.id == link.parent))
    {
        if path.iter().any(|node| node.id == parent.id) {
            break;
        }
        path.push(parent);
    }
    path
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStep {
    pub id: String,
    #[serde(default)]
    pub owner_chat_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub order_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<StepOutcome>,
    #[serde(default)]
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<StepTurn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub route: Option<ChildRoute>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub target: Option<RouteTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<String>,
    #[serde(default = "first_plan", skip_serializing_if = "is_first_plan")]
    pub plan: u32,
}

pub fn first_plan() -> u32 {
    1
}

fn is_first_plan(plan: &u32) -> bool {
    *plan == 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepOutcome {
    Done,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepTurn {
    pub ended: StepTurnEnd,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<TurnFacts>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnFacts {
    pub ms: u64,
    pub tools: u32,
    pub failed: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_text: bool,
}

impl TurnFacts {
    /// Shell writes leave no file count to trust, so none is claimed.
    pub fn line(&self) -> String {
        let calls = if self.tools == 1 { "call" } else { "calls" };
        let mut line = format!(
            "Turn: {}, {} tool {calls}, {} failed",
            crate::background::elapsed_label((self.ms / 1000) as i64),
            self.tools,
            self.failed
        );
        if self.no_text {
            line.push_str(", and its last message had no text");
        }
        line.push('.');
        line
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepTurnEnd {
    Completed,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStepPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub outcome: Option<Option<StepOutcome>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_key: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub chat_id: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub turn: Option<Option<StepTurn>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub role: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub route: Option<Option<ChildRoute>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub target: Option<Option<RouteTarget>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadState {
    Planned,
    Working,
    WaitingOnYou,
    ReadyForReview,
    Done,
    Skipped,
    Failed,
    Cancelled,
}

pub fn thread_state(
    mark: Option<StepOutcome>,
    delegation: Option<&Delegation>,
    indicator: Option<ChatIndicator>,
) -> ThreadState {
    match mark {
        Some(StepOutcome::Done) => return ThreadState::Done,
        Some(StepOutcome::Skipped) => return ThreadState::Skipped,
        None => {}
    }
    let Some(indicator) = indicator else {
        return ThreadState::Planned;
    };
    match indicator {
        ChatIndicator::Working => return ThreadState::Working,
        ChatIndicator::AwaitingInput => return ThreadState::WaitingOnYou,
        _ => {}
    }
    match delegation.map(|delegation| delegation.status) {
        Some(DelegationStatus::Running) => ThreadState::Working,
        Some(DelegationStatus::Completed) => ThreadState::ReadyForReview,
        Some(DelegationStatus::Failed) => ThreadState::Failed,
        Some(DelegationStatus::Cancelled) => ThreadState::Cancelled,
        Some(DelegationStatus::Interrupted) => ThreadState::WaitingOnYou,
        None => match indicator {
            ChatIndicator::Waiting => ThreadState::Working,
            ChatIndicator::Errored => ThreadState::Failed,
            _ => ThreadState::ReadyForReview,
        },
    }
}

pub fn step_state(
    step: &TaskStep,
    thread: Option<&Chat>,
    indicator: Option<ChatIndicator>,
) -> ThreadState {
    let thread = thread.filter(|_| step.chat_id.is_some());
    thread_state(
        step.outcome,
        thread.and_then(|thread| thread.delegation.as_ref()),
        thread.map(|_| indicator.unwrap_or(ChatIndicator::Idle)),
    )
}

pub fn chat_state(chat: &Chat, indicator: ChatIndicator) -> ThreadState {
    let mark = chat
        .live_settle()
        .filter(|settle| settle.settled)
        .map(|_| StepOutcome::Done);
    thread_state(mark, chat.delegation.as_ref(), Some(indicator))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanProgress {
    pub done: usize,
    pub total: usize,
}

pub fn plan_progress(steps: &[ThreadState]) -> PlanProgress {
    PlanProgress {
        done: steps.iter().filter(|s| **s == ThreadState::Done).count(),
        total: steps.iter().filter(|s| **s != ThreadState::Skipped).count(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub due_on: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub space_id: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub chat_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_key: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub send_error: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<Vec<String>>,
}

pub fn present_nullable<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    ToDo,
    Working,
    NeedsYou,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedsYou {
    NotSent,
    LeadAsks,
    LeadErrored,
    StepAsks(usize),
    StepFailed(usize),
    PlanReady,
    Review,
}

impl NeedsYou {
    pub fn label(self) -> String {
        match self {
            Self::NotSent => "Not sent".into(),
            Self::LeadAsks => "Lead asks you".into(),
            Self::LeadErrored => "Lead stopped on an error".into(),
            Self::StepAsks(step) => format!("Step {step} asks you"),
            Self::StepFailed(step) => format!("Step {step} failed"),
            Self::PlanReady => "Plan ready".into(),
            Self::Review => "Ready to review".into(),
        }
    }
}

/// A stopped linked thread waits on the person until they tick the task.
pub fn needs_you(
    task: &Task,
    lead: Option<&Chat>,
    linked: Option<ChatIndicator>,
    steps: &[ThreadState],
) -> Option<NeedsYou> {
    if task.completed_at.is_some() {
        return None;
    }
    let lead_working = linked == Some(ChatIndicator::Working);
    let step = |status: ThreadState| steps.iter().position(|s| *s == status).map(|ix| ix + 1);
    if task.send_error.is_some() {
        return Some(NeedsYou::NotSent);
    }
    match linked {
        Some(ChatIndicator::AwaitingInput) => return Some(NeedsYou::LeadAsks),
        Some(ChatIndicator::Errored) => return Some(NeedsYou::LeadErrored),
        _ => {}
    }
    if let Some(step) = step(ThreadState::WaitingOnYou) {
        return Some(NeedsYou::StepAsks(step));
    }
    if !lead_working {
        if let Some(step) = step(ThreadState::Failed) {
            return Some(NeedsYou::StepFailed(step));
        }
        if lead.is_some_and(|lead| lead.plan_pending) && !steps.is_empty() {
            return Some(NeedsYou::PlanReady);
        }
    }
    let planning = lead.is_some_and(Chat::has_plan) && steps.is_empty() && linked.is_some();
    if lead_working || planning || steps.contains(&ThreadState::Working) {
        return None;
    }
    linked.map(|_| NeedsYou::Review)
}

pub fn task_status(
    task: &Task,
    lead: Option<&Chat>,
    linked: Option<ChatIndicator>,
    steps: &[ThreadState],
) -> TaskStatus {
    if task.completed_at.is_some() {
        TaskStatus::Done
    } else if needs_you(task, lead, linked, steps).is_some() {
        TaskStatus::NeedsYou
    } else if linked.is_some() || steps.contains(&ThreadState::Working) {
        TaskStatus::Working
    } else {
        TaskStatus::ToDo
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus {
    Idle,
    Working,
    AwaitingInput,
    Errored,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackgroundTaskKind {
    #[default]
    Shell,
    Agent,
    #[serde(other)]
    Other,
}

/// Native outcome evidence survives coalesced watches, including consecutive
/// turns with the same outcome. Terminal leases never rewrite `finished_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeTurnOutcome {
    pub status: crate::DoneStatus,
    pub finished_at: DateTime<Utc>,
    /// Interrupted by its engine's own stop, which its next start picks back
    /// up: the turn isn't over, whoever waits for it. Missing on older peers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumes: bool,
}

/// Live run status for a chat — drives the Working indicator and sidebar status dots.
/// Staleness-checked client-side against `updated_at` so a crashed backend never shows
/// an eternal "Working".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    /// Latest native turn outcome, independently of process lifetime and
    /// unread activity. Missing on older peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_turn_outcome: Option<NativeTurnOutcome>,
    /// OSC 7501 activity is additive; it never changes native `status` or
    /// `last_completed_turn` (which command execution and waits rely on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_activity: Option<crate::TerminalActivity>,
    /// Last successfully completed assistant turn. Retained while the next turn
    /// runs so coalesced status watches do not lose normal queue completions.
    /// Interrupts, failures and liveness expiry never advance this marker.
    #[serde(default)]
    pub last_completed_turn: Option<String>,
    pub chat_id: String,
    pub device_id: String,
    pub status: SessionStatus,
    /// `Working` held only by background subagents: the turn itself has
    /// parked, and the next prompt goes straight through (a send, not a
    /// queue). The dot still reads Working.
    #[serde(default)]
    pub held_by_subagents: bool,
    #[serde(default)]
    pub compacting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_hold: Option<CompactHold>,
    pub started_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    /// Subagents of this chat streaming right now. Rides the session row (and
    /// its staleness window) so every device's sidebar can badge a chat it
    /// has not opened; read it through `view::running_subagents`.
    #[serde(default)]
    pub running_subagents: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_subagent_models: Vec<String>,
    /// Processes the chat's agent started in the background that still run
    /// (Claude's `run_in_background` shells, Codex commands that outlived
    /// their turn). The runtime's own authoritative set, oldest first; read it
    /// through `view::background_tasks`. Missing on older peers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub background_tasks: Vec<BackgroundTask>,
    /// Host-local, never mirrored into the workspace doc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_plan: Option<CompactPlan>,
    /// Set while the turn has ended and the agent waits on background work
    /// that wakes it when it ends (`status` stays `Idle`; the completion it
    /// would mark is held back until the wait is over). Only the hosting
    /// engine writes it, heartbeating the row while it holds; read it
    /// through `view::waiting`, which drops a stale one. Missing on older
    /// peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<SessionWaiting>,
    /// The turn runs, and all it does is block on another chat (Zeron's
    /// `wait_for_turn`, or a create or send asked to wait): it reads as
    /// Waiting, while `status` stays `Working`. Missing on older peers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blocked_on_wait: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<SessionGoal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionGoal {
    pub condition: String,
    #[serde(default)]
    pub turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<GoalPause>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GoalPause {
    Stopped,
    Cap,
}

/// What a chat's agent waits on after its turn ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaiting {
    /// When the turn ended into the wait.
    pub since: DateTime<Utc>,
    /// The work it waits on, oldest first (empty for a moment after the
    /// last of it ended, while the wake turn starts).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<WaitingOn>,
}

/// One piece of work a waiting agent will be woken by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingOn {
    /// The runtime's id for it (a background process's `BackgroundTask::id`).
    pub id: String,
    pub kind: WaitingKind,
    /// What it is, as the person would read it: a command, or an agent's task.
    pub label: String,
    /// The child chat doing it ([`WaitingKind::SubagentChat`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_chat_id: Option<String>,
    /// The device that child runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// The agent it runs on, so a device that hasn't the child's row yet can
    /// still name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<crate::HarnessId>,
    /// When it was handed over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
}

impl WaitingOn {
    /// Work of the chat's own runtime.
    pub fn runtime(id: impl Into<String>, kind: WaitingKind, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            label: label.into(),
            child_chat_id: None,
            device_id: None,
            harness: None,
            started_at: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitingKind {
    /// A background agent: it always reports back.
    Agent,
    /// A background process the agent said it waits on.
    Process,
    /// A child chat it delegated to, on any device and provider.
    SubagentChat,
    /// A kind from a newer peer.
    #[serde(other)]
    Other,
}

/// One background process of a chat's agent, as its runtime reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTask {
    /// The runtime's id for it: what `StopBackgroundTask` and
    /// `ReadBackgroundTaskOutput` address.
    pub id: String,
    /// The command line, or the agent's description of it when the runtime
    /// never said what it runs.
    #[serde(alias = "label", default)]
    pub command: String,
    /// The agent's one-line description, when it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// When the host first saw it running.
    #[serde(default = "Utc::now")]
    pub started_at: DateTime<Utc>,
    #[serde(default)]
    pub kind: BackgroundTaskKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
}

/// The tail of a background process's output (`ReadBackgroundTaskOutput`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundTaskOutput {
    /// Plain text (terminal escapes stripped), ending with the latest line.
    pub text: String,
    /// Earlier output was cut off.
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CompactPlan {
    Idle { at: i64 },
    Agent,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CompactHold {
    Off,
    Mission,
    NoCache,
    ShortCache,
    Small { min: u64 },
    Ran,
    Expired,
    Busy,
    Archived,
    Settled,
    NoTab,
    #[serde(other)]
    Other,
}

impl CompactHold {
    pub fn detail(self) -> Option<String> {
        Some(match self {
            Self::Off => "Idle compaction is off in Settings".into(),
            Self::Mission => "Mission threads are excluded in Settings".into(),
            Self::NoCache => "This agent reports no prompt cache".into(),
            Self::ShortCache => "The prompt cache is the 5-minute tier".into(),
            Self::Small { min } => format!(
                "Context is under {}",
                crate::model_options::compact_tokens(min)
            ),
            Self::Ran => "Already compacted since your last message".into(),
            Self::Expired => "The prompt cache already expired".into(),
            Self::Busy => "Background work is running, and compacting would restart it".into(),
            Self::Archived => "The chat is archived".into(),
            Self::Settled => "The chat is settled".into(),
            Self::NoTab => "The chat has no tab open".into(),
            Self::Other => return None,
        })
    }
}

/// Bytes of a command's whole output its host serves (`ReadToolOutput`): the
/// END of it, redacted. A run journal holds at most
/// [`crate::COMMAND_OUTPUT_CAP`] per command today; this bounds a journal
/// that holds more (an older build's, a harness without the cap).
pub const TOOL_OUTPUT_MAX_BYTES: usize = 1024 * 1024;
/// Bytes of text one `ReadToolOutput` reply carries (an attachment chunk's
/// size, so a relayed reply stays as small as theirs).
pub const TOOL_OUTPUT_CHUNK_BYTES: usize = 48 * 1024;

/// One chunk of a command's whole output, read from its host's run journal
/// (`ReadToolOutput {chatId, toolId, offset}`), redacted as the chat's tail
/// is. Ask again from `next_offset` until `done`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutputChunk {
    /// The text from the asked-for byte offset, ending on a character.
    pub text: String,
    pub next_offset: u64,
    pub done: bool,
    /// Bytes in the whole (redacted, trimmed) text served.
    pub bytes: u64,
    /// Lines in it.
    pub lines: u64,
    /// Earlier output was trimmed to [`TOOL_OUTPUT_MAX_BYTES`].
    #[serde(default)]
    pub trimmed: bool,
    /// The command's exit status, as its harness reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
}

impl Session {
    /// Attention across native and terminal work. Native execution control must
    /// keep using `status`: a terminal report cannot complete/steer a native run.
    pub fn activity_status(&self) -> SessionStatus {
        let terminal = self.terminal_activity.as_ref().map(|a| a.report.state);
        if self.status == SessionStatus::AwaitingInput
            || terminal == Some(crate::ProgramState::Blocked)
        {
            SessionStatus::AwaitingInput
        } else if self.status == SessionStatus::Working
            || terminal == Some(crate::ProgramState::Working)
        {
            SessionStatus::Working
        } else if self.status == SessionStatus::Errored
            || terminal == Some(crate::ProgramState::Error)
        {
            SessionStatus::Errored
        } else {
            SessionStatus::Idle
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub path: String,
    pub name: String,
    pub default_branch: Option<String>,
}

/// One row of `ListRefs`: a branch plus its checkout state — whether it is
/// the repo's current (main-checkout) branch and whether it is materialized
/// as a linked worktree. Drives the composer's ref picker (`current` /
/// `worktree` tags) and the checkout-kind selector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoRef {
    pub name: String,
    /// Checked out in the repo's MAIN folder right now.
    #[serde(default)]
    pub current: bool,
    /// Path of the linked worktree this branch is checked out in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_tree_state: Option<WorkTreeState>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dirty_files: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Public Git reference attached to a commit in the history graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GitHistoryRefKind {
    Branch,
    Remote,
    Tag,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistoryRef {
    pub kind: GitHistoryRefKind,
    pub label: String,
}

/// One topologically ordered row in the repository history graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistoryCommit {
    pub sha: String,
    pub parent_shas: Vec<String>,
    pub subject: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_at: String,
    #[serde(default)]
    pub refs: Vec<GitHistoryRef>,
}

/// Divergence between the checked-out branch and the repository's integration
/// branch. Counts are computed only from locally available refs; callers must
/// fetch explicitly when they want newer remote state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistoryComparison {
    /// The local remote-tracking ref used as the comparison base, e.g.
    /// `upstream/main`.
    pub base: String,
    /// Commits reachable from HEAD but not from [`Self::base`].
    pub ahead: usize,
    /// Commits reachable from [`Self::base`] but not from HEAD.
    pub behind: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHistoryPage {
    pub commits: Vec<GitHistoryCommit>,
    /// Deduplicated tips of every public local/remote branch. Populated with
    /// the first page so clients can switch to the compact overview without
    /// another round trip or loading the complete history.
    #[serde(default)]
    pub branch_tips: Vec<GitHistoryCommit>,
    pub head_sha: Option<String>,
    pub next_cursor: Option<usize>,
    pub total_count: Option<usize>,
    /// Number of commits reachable from the active checkout's HEAD.
    #[serde(default)]
    pub head_commit_count: Option<usize>,
    /// Current branch divergence from the preferred integration branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<GitHistoryComparison>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub repo_path: String,
    pub path: String,
    pub branch: String,
    /// Generated worktree folder name (`zeron/<name>` is its branch).
    #[serde(default)]
    pub name: String,
    /// Canonical checkout identity (device-scoped hash of the git dir).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_repo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderListing {
    pub path: String,
    pub entries: Vec<FolderEntry>,
    /// True when the listing hit the entry cap.
    #[serde(default)]
    pub truncated: bool,
}

/// Device-local preferences, used only when creating a new worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WorktreeSettings {
    pub use_custom_directory: bool,
    /// Remembered even while the custom location is disabled.
    pub custom_directory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeSettingsStatus {
    pub settings: WorktreeSettings,
    pub default_directory: String,
    pub effective_directory: String,
    /// An explicit host environment override takes precedence over preferences.
    pub environment_override: Option<String>,
}

/// `SearchHomeFolders`: folders anywhere under the host's home whose names
/// match `query`, for the new-project picker. An empty query only starts the
/// host's home search index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHomeFoldersRequest {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeFolderMatch {
    /// Absolute path on the host.
    pub path: String,
    /// Home-relative, `/`-separated (what the picker shows).
    pub relative: String,
    pub is_repo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeFolderSearchResult {
    pub matches: Vec<HomeFolderMatch>,
    /// The host's home index was still scanning; results may be incomplete.
    pub indexing: bool,
}

/// A browse root beyond home: a mounted drive/volume (or the system root).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveEntry {
    /// Display name (volume label / mount folder name; "System" for `/`).
    pub name: String,
    /// Absolute mount point.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveListing {
    pub drives: Vec<DriveEntry>,
}

/// A workspace-relative file or directory returned by `SearchFiles`.
/// Contents deliberately never cross this boundary: mentioning a path leaves
/// the harness to read it through its normal workspace tools when needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSearchMatch {
    pub path: String,
    pub is_dir: bool,
}

/// Identifies the local checkout used by workspace file operations.
/// Exactly one of `chat_id` and `space_id` must be present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInstructionsRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub file: String,
    pub draft_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelInstructionsDraftRequest {
    pub draft_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftedInstruction {
    pub text: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftedInstructions {
    pub lines: Vec<DraftedInstruction>,
    pub harness: HarnessId,
    pub model: String,
    pub model_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeMemoryAction {
    Count,
    List,
    Read,
    Write,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeMemoryRequest {
    pub chat_id: String,
    pub action: ClaudeMemoryAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeMemoryNote {
    pub name: String,
    pub title: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeMemoryListing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default)]
    pub own: bool,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub notes: Vec<ClaudeMemoryNote>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeMemoryStatus {
    Read,
    Written,
    Deleted,
    Changed,
    Missing,
    Kept,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeMemoryOutcome {
    pub status: ClaudeMemoryStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<ClaudeMemoryNote>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeSettingsAction {
    Read,
    Write,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeSettingsRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    pub action: ClaudeSettingsAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_hash: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeSettingsStatus {
    Read,
    Missing,
    Unreadable,
    Written,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeSettingsFile {
    pub status: ClaudeSettingsStatus,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListWorkspaceDirectoryRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    #[serde(default)]
    pub directory: String,
    #[serde(default)]
    pub include_ignored: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDirectoryPage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_capabilities: Option<WorkspaceMutationCapabilities>,
    pub directory: String,
    pub entries: Vec<WorkspaceEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_revision: Option<String>,
    pub path: String,
    pub name: String,
    pub kind: WorkspaceEntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<DateTime<Utc>>,
    pub ignored: bool,
    pub read_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceEntryKind {
    File,
    Directory,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchWorkspaceFilesRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub query: String,
    #[serde(default)]
    pub include_ignored: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileSearchMatch {
    pub path: String,
    pub name: String,
    pub kind: WorkspaceEntryKind,
    pub score: i64,
}

/// Plain-text search over a workspace's file contents (smart case). Binary
/// and oversized files are skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchWorkspaceContentRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_file_limit: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceContentMatch {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    /// 1-based.
    pub line: u64,
    /// 0-based byte column of the first match in the original line.
    pub column: u64,
    /// The matched line, leading whitespace trimmed, at most 512 bytes.
    pub preview: String,
    /// `[start, end)` byte ranges of the matches within `preview`.
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceContentSearchResult {
    pub matches: Vec<WorkspaceContentMatch>,
    /// More matches exist, or the host's time budget ran out.
    pub truncated: bool,
    /// The host's index was still scanning; results may be incomplete.
    pub indexing: bool,
}

/// Start (or keep alive) the host's search index for a workspace, so the
/// chat's first search finds it built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarmWorkspaceSearchRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceSearchIndexState {
    /// The initial scan is still running; searches may be incomplete.
    Building,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarmWorkspaceSearchResult {
    pub state: WorkspaceSearchIndexState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadWorkspaceFileRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub path: String,
}

/// Workspace images travel in bounded relay frames, independently of text reads.
pub const MAX_WORKSPACE_IMAGE_BYTES: usize = 8 * 1024 * 1024;
pub const WORKSPACE_IMAGE_CHUNK_BYTES: usize = 384 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadWorkspaceImageRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub path: String,
    pub expected_checkout_id: String,
    pub offset: usize,
    pub expected_content_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceImageChunk {
    pub checkout_id: String,
    pub content_hash: String,
    pub mime_type: String,
    pub data: String,
    pub next_offset: usize,
    pub size: usize,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileText {
    /// Identity of the checkout this snapshot was read from.
    pub checkout_id: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_hash: Option<String>,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<DateTime<Utc>>,
    pub encoding: WorkspaceTextEncoding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_ending: Option<WorkspaceLineEnding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<WorkspaceReadOnlyReason>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceTextEncoding {
    Utf8,
    Utf8Bom,
    Binary,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceLineEnding {
    Lf,
    Crlf,
    Mixed,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceReadOnlyReason {
    Binary,
    UnsupportedEncoding,
    MixedLineEndings,
    Symlink,
    TooLarge,
    PermissionDenied,
    NotRegularFile,
    /// A file read by absolute path beyond the chat's workspace root: reads
    /// are allowed, writes never are. Older peers never see this variant —
    /// only a new UI asks for an absolute path — so the wire stays additive.
    OutsideWorkspace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteWorkspaceFileRequest {
    /// Must match the read snapshot, even if the chat has since changed cwd.
    pub expected_checkout_id: String,
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub path: String,
    pub text: String,
    pub expected_content_hash: String,
    pub encoding: WorkspaceWritableEncoding,
    pub line_ending: WorkspaceWritableLineEnding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceWritableEncoding {
    Utf8,
    Utf8Bom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceWritableLineEnding {
    Lf,
    Crlf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum WriteWorkspaceFileOutcome {
    #[serde(rename_all = "camelCase")]
    Written { file: WorkspaceFileWriteResult },
    #[serde(rename_all = "camelCase")]
    Conflict {
        reason: WorkspaceFileConflictReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_content_hash: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_modified_at: Option<DateTime<Utc>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileWriteResult {
    pub path: String,
    pub content_hash: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceFileConflictReason {
    Changed,
    Deleted,
    Replaced,
    NotRegularFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchWorkspaceFilesRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChanges {
    pub sequence: u64,
    pub resync_required: bool,
    pub changes: Vec<WorkspaceFileChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    pub kind: WorkspaceFileChangeKind,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceFileChangeKind {
    Created,
    Modified,
    Removed,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileSummary {
    pub path: String,
    /// Previous path for renames/copies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    #[serde(default)]
    pub binary: bool,
}

/// Git porcelain states, independent of patch size and line counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GitFileState {
    Unchanged,
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    Unmerged,
    Untracked,
    TypeChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileStatus {
    pub path: String,
    pub old_path: Option<String>,
    pub index: GitFileState,
    pub worktree: GitFileState,
}

/// Latest status only: never contains file content or a patch. `complete = false`
/// means unavailable/partial, not clean. Revision covers only these statuses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutGitStatus {
    pub checkout_id: String,
    pub device_id: String,
    pub revision: String,
    pub complete: bool,
    pub files: Vec<GitFileStatus>,
}

/// Keep unavailable updates inside an object: the RPC envelope uses JSON null
/// for a missing item, so a bare optional snapshot cannot signal invalidation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceGitStatusFrame {
    pub status: Option<CheckoutGitStatus>,
}

/// Working-tree diff for a checkout — latest-only sidecar, 3MiB patch cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutDiff {
    pub checkout_id: String,
    pub device_id: String,
    pub cwd: String,
    pub patch: String,
    pub files: Vec<DiffFileSummary>,
    pub additions: u32,
    pub deletions: u32,
    /// True when the patch was truncated at the byte cap ("Partial snapshot").
    pub truncated: bool,
    pub checksum: String,
    pub updated_at: DateTime<Utc>,
}

/// Provider-neutral lifecycle state for a code change request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestState {
    Open,
    Closed,
    Merged,
}

/// Whether a change request can be merged without resolving conflicts first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestMergeability {
    Mergeable,
    Conflicting,
    Unknown,
}

/// Aggregate review decision reported for a change request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    #[default]
    Unknown,
}

/// Compact provider-neutral change request metadata for checkout surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestSummary {
    pub provider: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: ChangeRequestState,
    pub base_ref: String,
    pub head_ref: String,
    /// Where an open request's review and checks stand, when the provider
    /// told it. Absent from older engines and closed requests; clients that
    /// don't read it are unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signals: Option<ChangeRequestSignals>,
}

/// Where an open change request's review and checks stand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestSignals {
    pub review_decision: ChangeRequestReviewDecision,
    /// Whether a review is requested of the signed-in account; `None` when
    /// the account can't be told.
    pub review_requested_of_viewer: Option<bool>,
    /// The checks' rollup.
    pub ci: crate::change_request_assessment::CiState,
}

/// Relationship filter for one repository; never widens repository scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestFilter {
    #[default]
    Authored,
    All,
    Reviewing,
}

/// Provider-neutral change request metadata for global listing surfaces.
///
/// Unlike [`ChangeRequestSummary`], this contract is not tied to a checkout
/// and therefore identifies the repository instead of requiring branch refs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestListItem {
    pub provider: String,
    #[serde(default)]
    pub author: ChangeRequestActor,
    pub repository: String,
    /// Current source commit, captured with the CI rollup in one provider request.
    #[serde(default)]
    pub head_ref_oid: String,
    #[serde(default)]
    pub ci: crate::change_request_assessment::ChangeRequestCi,
    /// None means an older host or unavailable viewer relationship metadata.
    #[serde(default)]
    pub viewer_did_author: Option<bool>,
    #[serde(default)]
    pub viewer_review_requested: Option<bool>,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: ChangeRequestState,
    pub is_draft: bool,
    /// `Unknown` when the provider reports no decision.
    #[serde(default)]
    pub review_decision: ChangeRequestReviewDecision,
    pub additions: u64,
    pub deletions: u64,
    pub mergeability: ChangeRequestMergeability,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One page of a repository-scoped listing, newest updates first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestPage {
    pub items: Vec<ChangeRequestListItem>,
    /// Opaque provider cursor for the following page; `None` on the last one.
    pub next_cursor: Option<String>,
    /// Every match for the query, when the provider reports it.
    pub total_count: Option<u64>,
    /// When the engine fetched this page from the provider. A page served
    /// from the engine's on-disk copy carries its original time, so clients
    /// can show it at once and refresh it when it has aged. Absent from
    /// engines that predate the copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<DateTime<Utc>>,
}

/// Read-only GitHub detail response. Optional collections tolerate absent provider data.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestDetail {
    pub title: String,
    pub body: String,
    pub url: String,
    pub number: u64,
    pub author: ChangeRequestActor,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub ci: crate::change_request_assessment::ChangeRequestCi,
    pub viewer_did_author: Option<bool>,
    pub viewer_review_requested: Option<bool>,
    pub state: String,
    pub is_draft: bool,
    pub review_decision: String,
    pub mergeable: String,
    pub additions: u64,
    pub deletions: u64,
    pub comments: Vec<ChangeRequestComment>,
    pub reviews: Vec<ChangeRequestComment>,
    /// None means unavailable (including an older engine), not no feedback.
    pub review_threads: Option<Vec<ChangeRequestReviewThread>>,
    pub files: Vec<ChangeRequestFile>,
    pub status_check_rollup: Vec<ChangeRequestCheck>,
    /// The signed-in GitHub account, so clients can tell which comments and
    /// reviews are the viewer's. Absent from older engines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewer_login: Option<String>,
}

impl ChangeRequestDetail {
    pub fn activity_comments(&self) -> impl Iterator<Item = &ChangeRequestComment> {
        self.comments.iter().chain(&self.reviews).chain(
            self.review_threads
                .iter()
                .flatten()
                .flat_map(|thread| &thread.comments),
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestReviewThread {
    pub id: String,
    pub is_resolved: bool,
    pub is_outdated: bool,
    pub path: String,
    pub line: Option<u64>,
    pub start_line: Option<u64>,
    pub original_line: Option<u64>,
    pub original_start_line: Option<u64>,
    pub diff_side: String,
    pub start_diff_side: Option<String>,
    pub comments: Vec<ChangeRequestComment>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestActor {
    pub login: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestComment {
    pub id: String,
    pub url: String,
    pub reply_to: Option<ChangeRequestCommentReference>,
    /// Provided by GitHub for the authenticated viewer, independent of PR authorship.
    pub viewer_did_author: bool,
    pub author: ChangeRequestActor,
    pub body: String,
    pub state: String,
    pub created_at: String,
    pub submitted_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestCommentReference {
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestCheck {
    pub name: String,
    pub context: String,
    pub status: String,
    pub conclusion: String,
    pub state: String,
    pub details_url: String,
    pub target_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestMergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeRequestReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestControls {
    pub merge_methods: Vec<ChangeRequestMergeMethod>,
    pub can_write: bool,
    pub can_triage: bool,
    pub did_author: bool,
    pub labels: Vec<ChangeRequestLabelCandidate>,
    pub reviewers: Vec<ChangeRequestReviewerCandidate>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestLabelCandidate {
    pub name: String,
    pub color: Option<String>,
    pub description: Option<String>,
    pub applied: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestLabelCandidates {
    pub labels: Vec<ChangeRequestLabelCandidate>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestReviewerCandidate {
    pub login: String,
    pub name: Option<String>,
    pub team: bool,
    pub requested: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeRequestReviewerCandidates {
    pub reviewers: Vec<ChangeRequestReviewerCandidate>,
    pub truncated: bool,
}

/// Latest successful change request resolution for one checkout and branch.
///
/// `change_request: None` is an authoritative successful lookup with no match;
/// resolution failures must retain the previous successful snapshot instead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutChangeRequestStatus {
    pub checkout_id: String,
    pub device_id: String,
    pub cwd: String,
    pub branch: String,
    pub change_request: Option<ChangeRequestSummary>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCheckoutFileDiffTextRequest {
    pub checkout_id: String,
    pub cwd: String,
    pub path: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    /// Pinned commit for History's per-commit diff scope. When present, the
    /// source pair is read from the commit parent and this commit, never from
    /// the live working tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub diff_checksum: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckoutFileDiffText {
    pub diff_checksum: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_content_hash: Option<String>,
    pub binary: bool,
    pub truncated: bool,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AuthState {
    SignedOut,
    NeedsOrganization {
        user: UserProfile,
    },
    #[serde(rename_all = "camelCase")]
    SignedIn {
        user: UserProfile,
        org_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAccount {
    pub id: String,
    pub harness: HarnessId,
    pub email: Option<String>,
    pub plan_label: Option<String>,
    pub active: bool,
    #[serde(default)]
    pub usage_windows: Vec<AgentUsageWindow>,
    /// Epoch millis the `usage_windows` were fetched. The engine serves the
    /// last good probe (persisted across restarts) while a refresh runs, so
    /// windows may be minutes old; `None` = never fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_fetched_at: Option<i64>,
    /// Why the last usage probe failed ("Rate limited — retrying in 2m",
    /// "Sign in again", …), shown instead of a bare "Usage unavailable" — or
    /// beside stale windows. `None` when the last probe succeeded or none ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_reset_credits: Option<CodexResetCredits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    /// How the CLI is signed in (`oauth` account vs raw `api-key`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_kind: Option<AgentAuthKind>,
    /// False for a live login whose credentials we could not read (e.g. macOS
    /// Keychain denied) or whose account couldn't be identified — shown, but
    /// not re-activatable. Always false for Hermes: Hermes owns its
    /// credential pool (it picks and rotates entries itself), so zeron lists
    /// it read-only — no switch, no remove; accounts are added through
    /// `hermes auth add`.
    #[serde(default)]
    pub switchable: bool,
    /// Epoch millis of the slot's last snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<i64>,
    /// The upstream login this row belongs to inside an agent that keeps one
    /// login PER model provider (OpenCode's `openai`, Pi's `anthropic`,
    /// Hermes' `nous`). Rows sharing it form one single-choice group — at
    /// most one of them is in use. `None` for single-login agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Kept apart from `usage_windows` so it never becomes the binding limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_usage: Option<AgentExtraUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexResetCredits {
    pub available_count: u64,
    pub credits: Vec<CodexResetCredit>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexResetCredit {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexResetOutcome {
    pub outcome: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentAuthKind {
    Oauth,
    ApiKey,
}

/// Everything the Accounts settings page renders, rebuilt after every mutation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAccountsSnapshot {
    pub accounts: Vec<AgentAccount>,
    pub warnings: Vec<AgentAccountWarning>,
}

/// A per-harness detection warning (e.g. Keychain denied reading the live login).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAccountWarning {
    pub harness: HarnessId,
    pub message: String,
}

/// `StartAgentLogin` reply: open `url`, then either paste the code back
/// (`CompleteAgentLogin`) or poll until the browser flow lands (`PollAgentLogin`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoginStart {
    pub login_id: String,
    /// Empty when the sign-in page is only known later (a poll carries it).
    pub url: String,
    pub mode: AgentLoginMode,
    /// The loopback port the login's OAuth redirect lands on, on the device
    /// running the login. A requester on ANOTHER device forwards that same
    /// port on its own loopback to it, so its browser finishes the redirect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_port: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentLoginMode {
    /// Claude's fallback when no loopback port could be bound: the user
    /// pastes the OAuth code back into the app.
    PasteCode,
    /// A loopback callback completes the sign-in in the browser (every
    /// provider's default); poll until done.
    Browser,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLoginPoll {
    pub status: AgentLoginStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// a sign-in page that only became known after the start reply (the
    /// agent had to install first); the app opens it once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// [`AgentLoginStart::callback_port`] for a page that arrived with this
    /// poll.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub callback_port: Option<u16>,
    /// A device code the sign-in showed, to check against the page it
    /// opened (said as it is, apart from `message`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentLoginStatus {
    Pending,
    Done,
    Error,
}

/// Labels of Cursor's usage windows. The composer's plan ring picks between
/// them by the selected model, so the engine (which writes them) and the UI
/// (which reads them) share these.
pub const CURSOR_USAGE_CURSOR: &str = "Cursor";
pub const CURSOR_USAGE_GROK: &str = "Grok";
pub const CURSOR_USAGE_OTHER: &str = "Other";

/// The groups Antigravity's usage windows are labelled by ("Gemini Session",
/// "Claude & GPT Week"): Google limits each group of models on its own, and
/// the composer shows the group of the selected model.
pub const ANTIGRAVITY_USAGE_GEMINI: &str = "Gemini";
pub const ANTIGRAVITY_USAGE_OTHER: &str = "Claude & GPT";

/// CLI plan rate-limit window (accounts settings meters) — NOT app token accounting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUsageWindow {
    pub label: String,
    /// 0.0..=1.0
    pub used_fraction: f32,
    pub resets_at: Option<DateTime<Utc>>,
}

impl AgentAccountsSnapshot {
    pub fn busiest_window(&self, harness: HarnessId) -> Option<(&str, f32)> {
        self.accounts
            .iter()
            .find(|account| account.harness == harness && account.active)?
            .usage_windows
            .iter()
            .max_by(|a, b| a.used_fraction.total_cmp(&b.used_fraction))
            .map(|window| (window.label.as_str(), window.used_fraction.clamp(0.0, 1.0)))
    }
}

/// Claude's usage credits, spent past the plan limits; amounts in `currency` units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentExtraUsage {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectActionIcon {
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAction {
    pub id: String,
    pub name: String,
    pub command: String,
    pub icon: ProjectActionIcon,
    pub run_on_worktree_create: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectActionDraft {
    pub name: String,
    pub command: String,
    pub icon: ProjectActionIcon,
    #[serde(default)]
    pub run_on_worktree_create: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub harness: HarnessId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningLevel>,
    #[serde(
        default,
        alias = "permissionMode",
        skip_serializing_if = "Option::is_none"
    )]
    pub access: Option<AccessMode>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub model_options: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(
        default,
        deserialize_with = "crate::tools::current_names",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub disabled_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_agent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileDraft {
    pub name: String,
    pub harness: HarnessId,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<ReasoningLevel>,
    #[serde(default, alias = "permissionMode")]
    pub access: Option<AccessMode>,
    #[serde(default)]
    pub model_options: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub instructions: String,
    #[serde(default, deserialize_with = "crate::tools::current_names")]
    pub disabled_tools: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfilesSnapshot {
    pub profiles: Vec<AgentProfile>,
}

/// Written whole, as one field, so a switch between a glyph and an image never mixes them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotAvatar {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub glyph: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub frame: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl BotAvatar {
    pub const MAX_PART_BYTES: usize = 32;
    /// A registry op holds 16 KB; the image's row keeps under it with its clocks.
    pub const MAX_IMAGE_BYTES: usize = 14 * 1024;

    pub fn normalized(self) -> Result<BotAvatar, &'static str> {
        let name = |v: String, part: &'static str| {
            let v = v.trim().to_owned();
            let ok = v.len() <= Self::MAX_PART_BYTES
                && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            ok.then_some(v).ok_or(part)
        };
        let image = self.image.map(|i| i.trim().to_owned()).filter(|i| !i.is_empty());
        if let Some(i) = &image {
            let typed = ["png", "jpeg", "webp", "gif"]
                .iter()
                .any(|t| i.strip_prefix("data:image/").and_then(|r| r.strip_prefix(t)).is_some_and(|r| r.starts_with(";base64,")));
            if !typed || i.len() > Self::MAX_IMAGE_BYTES || i.chars().any(|c| c.is_control() || c.is_whitespace()) {
                return Err("image");
            }
        }
        Ok(BotAvatar {
            glyph: name(self.glyph, "glyph")?,
            frame: name(self.frame, "frame")?,
            color: name(self.color, "color")?,
            image,
        })
    }

    pub const SHAPES: [&'static str; 8] =
        ["round", "flower", "star", "cloud", "heart", "shield", "hexagon", "sun"];
    pub const COLORS: [(&'static str, &'static str); 6] = [
        ("violet", "#a78bfa"),
        ("blue", "#60a5fa"),
        ("red", "#fb927c"),
        ("green", "#4ade80"),
        ("yellow", "#fbbf24"),
        ("pink", "#f472b6"),
    ];

    pub fn blob(&self, bot_id: &str) -> (&'static str, &'static str, &'static str) {
        let hash = bot_id
            .bytes()
            .fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        let shape = Self::SHAPES
            .into_iter()
            .find(|s| *s == self.frame)
            .unwrap_or(Self::SHAPES[hash as usize % Self::SHAPES.len()]);
        let name = match self.color.as_str() {
            "forest" => "green",
            "cyan" => "blue",
            "plum" => "pink",
            "rust" => "red",
            other => other,
        };
        let (color, hex) = Self::COLORS
            .into_iter()
            .find(|(n, _)| *n == name)
            .unwrap_or(Self::COLORS[(hash / 8) as usize % Self::COLORS.len()]);
        (shape, color, hex)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    #[serde(flatten)]
    pub profile: AgentProfile,
    #[serde(default)]
    pub avatar: BotAvatar,
    /// The lead chat of a Bot made before a Bot's chats were ordinary chats; empty on the rest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat_id: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub order_key: String,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default)]
    pub schedules: bool,
    #[serde(default)]
    pub memory: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Bot {
    pub fn files_key(&self) -> &str {
        if self.chat_id.is_empty() {
            &self.profile.id
        } else {
            &self.chat_id
        }
    }

    pub fn owns(&self, chat: &Chat) -> bool {
        chat.id == self.chat_id
            || chat
                .config
                .as_ref()
                .is_some_and(|config| config.profile_id.as_deref() == Some(&self.profile.id))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<AgentProfileDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<BotAvatar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    /// Empty clears the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedules: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<bool>,
}

/// "Claude Code · Opus 5.5 · Auto-accept edits · High · 2 tools off" under a profile's name.
pub fn profile_line(
    harness_name: &str,
    model: Option<&str>,
    mode: Option<AccessMode>,
    reasoning: Option<ReasoningLevel>,
    tools_off: usize,
) -> String {
    let mut parts = vec![harness_name.to_string()];
    if let Some(model) = model {
        parts.push(model.to_string());
    }
    if let Some(mode) = mode {
        parts.push(mode.label().to_string());
    }
    if let Some(level) = reasoning {
        parts.push(level.label().to_string());
    }
    if tools_off > 0 {
        parts.push(format!("{tools_off} tools off"));
    }
    parts.join(" · ")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectActionsSnapshot {
    pub space_id: String,
    pub actions: Vec<ProjectAction>,
    pub importable_actions: Vec<ProjectActionDraft>,
    pub project_file_issue: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectActionRun {
    pub action_id: String,
    pub action_name: String,
    pub terminal: TerminalSession,
}

/// Result of creating a worktree. The worktree remains flattened so this is
/// wire-compatible with both legacy callers and legacy engine replies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeOutcome {
    #[serde(flatten)]
    pub worktree: Worktree,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_action: Option<ProjectActionRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_error: Option<String>,
}

/// An open PTY session on the owning device (`OpenTerminal` reply).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalSession {
    pub id: String,
    pub cwd: String,
    /// Shell basename (`zsh`, `bash`, …) for the tab label.
    pub shell: String,
    /// The host answers the terminal's queries itself (device attributes,
    /// cursor position, …), so a viewer must not answer them too. Absent
    /// from hosts that predate it, whose viewers answer as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub host_replies: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalInfo {
    pub id: String,
    pub cwd: String,
    pub shell: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalScreen {
    pub terminal: TerminalInfo,
    pub cols: u16,
    pub rows: u16,
    pub alt_screen: bool,
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub lines: Vec<String>,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styled_lines: Vec<Vec<TerminalRun>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalColor {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalRun {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<TerminalColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<TerminalColor>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dim: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inverse: bool,
}

impl TerminalRun {
    pub fn same_style(&self, other: &Self) -> bool {
        (
            self.fg,
            self.bg,
            self.bold,
            self.italic,
            self.underline,
            self.dim,
            self.inverse,
        ) == (
            other.fg,
            other.bg,
            other.bold,
            other.italic,
            other.underline,
            other.dim,
            other.inverse,
        )
    }
}

const TERMINAL_CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// 16-231 is the xterm cube, left alone in both appearances; 232-255 is the
/// grey ramp tools use for de-emphasis, so light mode mirrors it.
pub fn terminal_extended_rgb(dark: bool, index: u8) -> Option<(u8, u8, u8)> {
    match index {
        0..=15 => None,
        16..=231 => {
            let n = index as usize - 16;
            Some((
                TERMINAL_CUBE_LEVELS[n / 36],
                TERMINAL_CUBE_LEVELS[(n / 6) % 6],
                TERMINAL_CUBE_LEVELS[n % 6],
            ))
        }
        232..=255 => {
            let step = index - 232;
            let v = 8 + 10 * if dark { step } else { 23 - step };
            Some((v, v, v))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTerminalOpened {
    pub chat_id: String,
    pub terminal: TerminalSession,
}

/// `ESC ] 7502 ; <status> BEL`: a project action's command ended while its shell stays open.
pub const COMMAND_EXIT_OSC: &str = "7502";

/// `TerminalStatus`: whether closing the terminal would end a program
/// running in it (something other than its shell in the foreground), and
/// whether its shell has exited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalStatus {
    pub busy: bool,
    pub exited: bool,
}

/// One `SubscribeTerminal` stream item. `seq` is a per-terminal monotonic counter
/// used for replay resumption (`afterSeq`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TerminalEvent {
    /// Output chunk; `data` is base64 (PTY output is raw bytes, not valid UTF-8).
    Data { seq: u64, data: String },
    #[serde(rename_all = "camelCase")]
    Exit {
        seq: u64,
        exit_code: i32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signal: Option<String>,
    },
}

/// One in-flight queued-attachment transfer (the `WatchTransfers` stream):
/// raw-byte progress of the engine-side relay leg pushing staged bytes to a
/// remote host. An entry appears when a file's chunks start moving, updates
/// per landed chunk, and disappears when the host commits it (or the attempt
/// fails — the retry re-adds it). Keyed by the send-minted uploadId, so the
/// sender's thumbnails can resolve their `pending://{uploadId}/…` refs to a
/// real percent instead of an indeterminate spinner.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    pub upload_id: String,
    pub file_name: String,
    /// Raw bytes the host has acknowledged so far.
    pub done: u64,
    /// Total raw bytes of the staged file.
    pub total: u64,
}

/// A send waiting for its attachment bytes to reach the edge's store before it
/// enters the chat (`WatchHeldSends`). It survives restarts, so a restarted
/// interface can still show the message and what it's waiting on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldSendStatus {
    pub id: String,
    pub chat_id: String,
    /// The transcript message it becomes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// As the transcript would show it, attachment trailer included.
    pub prompt: String,
    /// It becomes a queue row, not a message going out now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queue_row: bool,
    /// Epoch millis.
    pub created_at: i64,
    /// Why it stopped trying; it waits for the user's retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// A message on its way to a chat's agent and not yet taken (`WatchWaitingMessages`):
/// in the chat's doc for its host to run, or held here while its files upload. A
/// composer can say how old one is before it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingMessage {
    /// The command's id, or the outbox row's.
    pub id: String,
    pub chat_id: String,
    /// The transcript message it becomes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// As the transcript would show it, attachment trailer included.
    pub prompt: String,
    /// The device that sent it.
    pub issued_by: String,
    /// Epoch millis: when it went out to the chat (held: when it was sent).
    pub sent_at: i64,
    /// Epoch millis past which it won't run. Held sends have none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Still in this device's outbox, its files uploading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Why a held send stopped trying.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// Live edge-connectivity posture (the `WatchConnectivity` stream): the truth
/// the connection pill, composer honesty, and queued-send badges render.
/// Derived engine-side from the registry room's reconnect state, the OS
/// network-path monitor, and each open chat room's stats.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connectivity {
    pub state: ConnectivityState,
    /// Epoch ms of the next scheduled registry dial while reconnecting
    /// (0 = none pending / dialing right now). The countdown renders
    /// client-side from this.
    #[serde(default)]
    pub retry_at_ms: i64,
    /// The failure that started the current outage — sticky through the next
    /// attempt (no flicker back to a bare "connecting…"), cleared on rejoin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure: Option<String>,
    /// Per-OPEN-chat room state; a chat absent here is unknown (consumers
    /// fall back to the global state).
    #[serde(default)]
    pub chats: Vec<ChatConnectivity>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectivityState {
    /// No edge transports on this profile (local scope) — hide the pill.
    #[default]
    Disabled,
    /// The OS reports no network path.
    Offline,
    /// Edge expected but the registry room is down (dialing/backing off).
    Reconnecting,
    Connected,
}

/// Additive per-chat admission status; legacy peers omit it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChatSyncState {
    Local,
    Waiting,
    Connecting,
    Synced,
    Offline,
    StorageError,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatConnectivity {
    pub chat_id: String,
    #[serde(default)]
    pub sync_state: ChatSyncState,
    /// Grace-filtered per-chat health; true does not prove live delivery.
    pub connected: bool,
    /// This chat can currently deliver over its room or HTTP fallback.
    /// Older engines omit it, so consumers conservatively assume false.
    #[serde(default)]
    pub delivery_live: bool,
    /// Local update batches not yet acked by the chat's edge room.
    #[serde(default)]
    pub pending_pushes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_session_row_from_the_classifier_era_still_reads() {
        let row: Session = serde_json::from_value(serde_json::json!({
            "chatId": "c",
            "deviceId": "d",
            "status": "idle",
            "startedAt": null,
            "updatedAt": "2026-01-01T00:00:00Z",
            "classifying": { "harness": "claude-code", "model": "claude-sonnet-5-5" },
            "compactPlan": { "kind": "copy", "since": 1, "ready": true },
            "compactHold": { "kind": "someday" },
        }))
        .unwrap();
        assert_eq!(row.compact_plan, Some(CompactPlan::Other));
        assert_eq!(row.compact_hold, Some(CompactHold::Other));
        let hold = serde_json::to_value(CompactHold::Small { min: 100_000 }).unwrap();
        assert_eq!(hold, serde_json::json!({ "kind": "small", "min": 100_000 }));
        assert_eq!(
            serde_json::from_value::<CompactHold>(hold).unwrap(),
            CompactHold::Small { min: 100_000 }
        );
    }

    #[test]
    fn chat_configs_and_profiles_read_the_old_permission_mode_as_access() {
        let config = |extra: &str| {
            serde_json::from_str::<ChatConfig>(&format!(
                r#"{{"harness":"codex","model":null,"reasoning":null,"sandbox":"workspace-write"{extra}}}"#
            ))
            .unwrap()
            .access
        };
        assert_eq!(config(""), AccessMode::FullAccess);
        assert_eq!(config(r#","permissionMode":"ask""#), AccessMode::Supervised);
        assert_eq!(
            config(r#","permissionMode":"auto","access":"auto-accept-edits""#),
            AccessMode::AutoAcceptEdits
        );
        assert_eq!(config(r#","access":"supervised""#), AccessMode::Supervised);
        assert_eq!(config(r#","access":"auto-review""#), AccessMode::AutoReview);
        assert_eq!(
            config(r#","access":"ask-the-moon""#),
            AccessMode::Supervised
        );
        assert_eq!(
            config(r#","access":"ask-the-moon","permissionMode":"full""#),
            AccessMode::Supervised
        );
        let written = serde_json::to_value(ChatConfig {
            access: AccessMode::Supervised,
            ..serde_json::from_str(r#"{"harness":"codex","model":null,"reasoning":null,"sandbox":"workspace-write","permissionMode":"full"}"#).unwrap()
        })
        .unwrap();
        assert_eq!(written["access"], "supervised");
        assert!(written.get("permissionMode").is_none());

        let profile = |extra: &str| {
            serde_json::from_str::<AgentProfile>(&format!(
                r#"{{"id":"p","name":"P","harness":"claude-code"{extra}}}"#
            ))
            .unwrap()
            .access
        };
        assert_eq!(profile(""), None);
        assert_eq!(
            profile(r#","permissionMode":"auto""#),
            Some(AccessMode::AutoAcceptEdits)
        );
        assert_eq!(
            profile(r#","access":"full-access""#),
            Some(AccessMode::FullAccess)
        );
        let draft: AgentProfileDraft =
            serde_json::from_str(r#"{"name":"P","harness":"codex","permissionMode":"ask"}"#)
                .unwrap();
        assert_eq!(draft.access, Some(AccessMode::Supervised));
    }

    #[test]
    fn a_mission_defaults_to_approval_by_role_and_turns_the_plan_mode_off() {
        let config = |extra: &str| {
            serde_json::from_str::<ChatConfig>(&format!(
                r#"{{"harness":"codex","model":null,"reasoning":null,"sandbox":"workspace-write"{extra}}}"#
            ))
            .unwrap()
        };
        assert_eq!(config(r#","plan":true"#).mission, None);
        assert!(config(r#","plan":true"#).plan);
        let on = config(r#","plan":true,"mission":{}"#);
        assert_eq!(
            on.mission,
            Some(ChatMission {
                same_agents: false,
                approve: true,
                size: PlanSize::Medium
            })
        );
        assert!(!on.plan);
        let written = serde_json::to_value(&on).unwrap();
        assert_eq!(
            written["mission"],
            serde_json::json!({ "sameAgents": false, "approve": true, "size": "medium" })
        );
        assert!(written.get("plan").is_none());
        let sized = config(r#","mission":{"size":"unlimited"}"#);
        assert_eq!(sized.mission.unwrap().size, PlanSize::Unlimited);
        assert_eq!(PlanSize::Small.cap(), Some(5));
        assert_eq!(PlanSize::Unlimited.cap(), None);
    }

    #[test]
    fn the_terminal_cube_is_appearance_independent_and_the_grey_ramp_mirrors() {
        for dark in [true, false] {
            assert_eq!(terminal_extended_rgb(dark, 7), None);
            assert_eq!(terminal_extended_rgb(dark, 16), Some((0, 0, 0)));
            assert_eq!(terminal_extended_rgb(dark, 231), Some((255, 255, 255)));
            assert_eq!(terminal_extended_rgb(dark, 196), Some((255, 0, 0)));
            assert_eq!(terminal_extended_rgb(dark, 21), Some((0, 0, 255)));
        }
        assert_eq!(terminal_extended_rgb(true, 232), Some((8, 8, 8)));
        assert_eq!(terminal_extended_rgb(true, 255), Some((238, 238, 238)));
        assert_eq!(terminal_extended_rgb(false, 232), Some((238, 238, 238)));
        assert_eq!(terminal_extended_rgb(false, 255), Some((8, 8, 8)));
    }

    #[test]
    fn a_plain_screen_reply_omits_styled_lines_both_ways() {
        let screen: TerminalScreen = serde_json::from_value(serde_json::json!({
            "terminal": { "id": "t", "cwd": "/", "shell": "zsh" },
            "cols": 80, "rows": 24, "altScreen": false, "cursorRow": 0, "cursorCol": 0,
            "lines": ["$ ls"], "truncated": false,
        }))
        .unwrap();
        assert!(screen.styled_lines.is_empty());
        assert!(
            serde_json::to_value(&screen)
                .unwrap()
                .get("styledLines")
                .is_none()
        );
    }

    #[test]
    fn task_status_derives_from_completion_then_the_linked_thread() {
        let mut task: Task = serde_json::from_value(serde_json::json!({ "id": "t" })).unwrap();
        assert_eq!(task_status(&task, None, None, &[]), TaskStatus::ToDo);
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Working), &[]),
            TaskStatus::Working
        );
        for stopped in [
            ChatIndicator::AwaitingInput,
            ChatIndicator::Errored,
            ChatIndicator::Completed,
            ChatIndicator::Idle,
        ] {
            assert_eq!(
                task_status(&task, None, Some(stopped), &[]),
                TaskStatus::NeedsYou
            );
        }
        task.send_error = Some("offline".into());
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Working), &[]),
            TaskStatus::NeedsYou,
            "a failed send waits on the person even while the thread runs"
        );
        task.send_error = None;
        task.completed_at = Some(Utc::now());
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Working), &[]),
            TaskStatus::Done
        );
    }

    #[test]
    fn an_orchestrated_task_rolls_its_steps_up_under_the_lead() {
        use ThreadState::*;
        let task: Task = serde_json::from_value(serde_json::json!({ "id": "t" })).unwrap();
        let lead = Some(ChatIndicator::Idle);
        assert_eq!(
            task_status(&task, None, lead, &[Done, Working]),
            TaskStatus::Working
        );
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Working), &[Planned]),
            TaskStatus::Working
        );
        assert_eq!(
            task_status(
                &task,
                None,
                Some(ChatIndicator::Working),
                &[Working, WaitingOnYou]
            ),
            TaskStatus::NeedsYou,
            "a step that needs the person outranks a working lead"
        );
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Errored), &[Working]),
            TaskStatus::NeedsYou
        );
        assert_eq!(
            task_status(&task, None, lead, &[Done, Skipped]),
            TaskStatus::NeedsYou
        );
        assert_eq!(
            task_status(&task, None, None, &[Working]),
            TaskStatus::Working
        );
        assert_eq!(
            task_status(&task, None, lead, &[Failed, Working]),
            TaskStatus::NeedsYou,
            "a failed step waits on the person while the lead is idle"
        );
        assert_eq!(
            task_status(&task, None, None, &[Done, Failed]),
            TaskStatus::NeedsYou
        );
        assert_eq!(
            task_status(&task, None, Some(ChatIndicator::Working), &[Failed]),
            TaskStatus::Working,
            "the lead is handling the failed step"
        );
        assert_eq!(
            needs_you(&task, None, lead, &[Done, Skipped]),
            Some(super::NeedsYou::Review),
            "a finished plan under an idle lead waits for review"
        );
        assert_eq!(
            needs_you(&task, None, lead, &[Done, Failed]),
            Some(super::NeedsYou::StepFailed(2))
        );
        assert_eq!(
            needs_you(
                &task,
                None,
                Some(ChatIndicator::Working),
                &[Working, WaitingOnYou]
            ),
            Some(super::NeedsYou::StepAsks(2))
        );
        assert_eq!(needs_you(&task, None, lead, &[Done, Working]), None);
        let mut planner = child(None);
        planner.plan = Some(ChatPlan::default());
        planner.plan_pending = true;
        let planner = Some(&planner);
        assert_eq!(
            task_status(&task, planner, Some(ChatIndicator::Working), &[Planned]),
            TaskStatus::Working,
            "the lead is still writing the plan"
        );
        assert_eq!(
            task_status(&task, planner, lead, &[Planned]),
            TaskStatus::NeedsYou
        );
        assert_eq!(
            task_status(&task, planner, Some(ChatIndicator::Working), &[]),
            TaskStatus::Working
        );
        assert_eq!(
            task_status(&task, planner, None, &[]),
            TaskStatus::ToDo,
            "no plan yet means nothing to approve"
        );
        assert_eq!(
            task_status(&task, planner, lead, &[]),
            TaskStatus::Working,
            "a mission without steps is planning even between the lead's turns"
        );
        assert_eq!(
            task_status(&task, planner, Some(ChatIndicator::AwaitingInput), &[]),
            TaskStatus::NeedsYou
        );
    }

    fn step(chat_id: Option<&str>, outcome: Option<StepOutcome>) -> TaskStep {
        let mut step: TaskStep =
            serde_json::from_value(serde_json::json!({ "id": "s", "ownerChatId": "lead" }))
                .unwrap();
        step.chat_id = chat_id.map(str::to_string);
        step.outcome = outcome;
        step
    }

    fn child(status: Option<DelegationStatus>) -> Chat {
        let mut chat: Chat = serde_json::from_value(serde_json::json!({
            "id": "c", "deviceId": "dev", "archived": false, "createdAt": "2026-10-18T00:00:00Z"
        }))
        .unwrap();
        chat.delegation = status.map(|status| Delegation {
            delegated_by_chat_id: "lead".into(),
            depth: 1,
            anchor: "a".into(),
            client_request_id: None,
            owner_turn_started_at: None,
            wake: DelegationWake::Always,
            status,
            cancel_requested: false,
            delivery: None,
            summary: None,
            started_at: chat.created_at,
            completed_at: None,
            finding_outcomes: Default::default(),
            findings_handed: Default::default(),
            findings_announced: Default::default(),
            progress: None,
            pane_facts: None,
            route: None,
        });
        chat
    }

    #[test]
    fn a_live_turn_keeps_its_chat_out_of_settled() {
        let mut chat = child(None);
        chat.last_message_at = Some(chat.created_at);
        let now = chat.created_at + chrono::Duration::days(30);
        assert!(chat.inbox_settled_at(ChatIndicator::Idle, 7, now).is_some());
        for live in [
            ChatIndicator::Working,
            ChatIndicator::AwaitingInput,
            ChatIndicator::Waiting,
        ] {
            assert_eq!(chat.inbox_settled_at(live, 7, now), None, "{live:?}");
        }
    }

    #[test]
    fn one_state_per_row_from_the_mark_the_block_and_the_session() {
        use ChatIndicator::{AwaitingInput, Completed, Errored, Idle, Waiting, Working};
        use DelegationStatus as D;
        use ThreadState as S;
        let done = Some(StepOutcome::Done);
        let skipped = Some(StepOutcome::Skipped);
        let step_thread = [
            (done, Some(D::Running), Some(Working), S::Done),
            (skipped, Some(D::Running), Some(Working), S::Skipped),
            (None, None, None, S::Planned),
            (None, Some(D::Running), Some(Idle), S::Working),
            (None, Some(D::Completed), Some(Working), S::Working),
            (None, Some(D::Running), Some(AwaitingInput), S::WaitingOnYou),
            (None, Some(D::Interrupted), Some(Idle), S::WaitingOnYou),
            (None, Some(D::Completed), Some(Idle), S::ReadyForReview),
            (None, Some(D::Completed), Some(Completed), S::ReadyForReview),
            (None, Some(D::Failed), Some(Idle), S::Failed),
            (None, Some(D::Cancelled), Some(Idle), S::Cancelled),
        ];
        for (mark, block, indicator, want) in step_thread {
            let bound = step(indicator.map(|_| "c"), mark);
            let thread = indicator.map(|_| child(block));
            assert_eq!(
                step_state(&bound, thread.as_ref(), indicator),
                want,
                "step thread: {mark:?} {block:?} {indicator:?}"
            );
        }
        let gone = step(Some("c"), None);
        assert_eq!(
            step_state(&gone, None, None),
            S::Planned,
            "a deleted thread reads unstarted"
        );
        let old_step_thread = [
            (done, Some(Errored), S::Done),
            (skipped, Some(Working), S::Skipped),
            (None, None, S::Planned),
            (None, Some(Working), S::Working),
            (None, Some(Waiting), S::Working),
            (None, Some(AwaitingInput), S::WaitingOnYou),
            (None, Some(Idle), S::ReadyForReview),
            (None, Some(Completed), S::ReadyForReview),
            (None, Some(Errored), S::Failed),
        ];
        for (mark, indicator, want) in old_step_thread {
            let mut bound = step(indicator.map(|_| "c"), mark);
            bound.turn = Some(StepTurn {
                ended: StepTurnEnd::Failed,
                turn: Some("turn-1".into()),
                facts: None,
            });
            assert_eq!(
                step_state(&bound, indicator.map(|_| child(None)).as_ref(), indicator),
                want,
                "a step thread with no block reads its session, never its recorded turn: {mark:?} {indicator:?}"
            );
        }
        let at = |minutes: i64| child(None).created_at + chrono::Duration::minutes(minutes);
        let owned = |block: D, settled: Option<bool>, said_after: bool| {
            let mut chat = child(Some(block));
            chat.last_message_at = Some(at(if said_after { 20 } else { 5 }));
            chat.settle = settled.map(|settled| SidebarSettle {
                settled,
                at: at(10),
            });
            chat
        };
        let plain_thread = [
            (owned(D::Completed, Some(true), false), Idle, S::Done),
            (
                owned(D::Completed, Some(true), true),
                Idle,
                S::ReadyForReview,
            ),
            (
                owned(D::Completed, Some(false), false),
                Idle,
                S::ReadyForReview,
            ),
            (owned(D::Completed, None, false), Idle, S::ReadyForReview),
            (owned(D::Running, None, false), Idle, S::Working),
            (owned(D::Completed, None, true), Working, S::Working),
            (
                owned(D::Running, None, false),
                AwaitingInput,
                S::WaitingOnYou,
            ),
            (owned(D::Interrupted, None, false), Idle, S::WaitingOnYou),
            (owned(D::Failed, None, false), Idle, S::Failed),
            (owned(D::Cancelled, None, false), Idle, S::Cancelled),
        ];
        for (chat, indicator, want) in plain_thread {
            assert_eq!(
                chat_state(&chat, indicator),
                want,
                "plain owned thread: {:?} {:?} {indicator:?}",
                chat.delegation.as_ref().map(|d| d.status),
                chat.settle,
            );
        }
    }

    #[test]
    fn thread_link_owns_only_delegated_and_step_bound_children() {
        let mut bound = step(Some("c"), None);
        bound.id = "s1".into();
        let mut foreign = step(Some("c"), None);
        foreign.owner_chat_id = "elsewhere".into();
        let link = |chat: &Chat, steps: &[TaskStep]| thread_link(chat, steps);
        let delegated = child(Some(DelegationStatus::Running));
        assert_eq!(
            link(&delegated, &[]),
            Some(ThreadLink {
                parent: "lead".into(),
                kind: LinkKind::Delegated,
                step_id: None
            })
        );
        let mut opened = child(None);
        opened.created_by_chat_id = Some("lead".into());
        assert_eq!(
            link(&opened, &[foreign.clone()]).map(|l| (l.parent, l.kind)),
            Some(("lead".into(), LinkKind::OpenedFrom)),
            "a step of a plan another chat leads does not make the creator own it"
        );
        assert_eq!(
            link(&opened, std::slice::from_ref(&bound)),
            Some(ThreadLink {
                parent: "lead".into(),
                kind: LinkKind::Delegated,
                step_id: Some("s1".into())
            }),
            "a step thread is owned through its step"
        );
        let mut done = bound.clone();
        done.id = "s0".into();
        done.outcome = Some(StepOutcome::Done);
        assert_eq!(
            link(&opened, &[done, bound.clone()]).and_then(|l| l.step_id),
            Some("s1".into()),
            "a thread bound again after a done step fills the open one"
        );
        let mut gone = bound.clone();
        gone.deleted = true;
        assert_eq!(
            link(&opened, &[gone]).map(|l| l.kind),
            Some(LinkKind::OpenedFrom)
        );
        let mut rerun = bound.clone();
        rerun.chat_id = Some("c2".into());
        rerun.earlier = vec!["c".into()];
        assert_eq!(
            link(&delegated, std::slice::from_ref(&rerun)).and_then(|l| l.step_id),
            Some("s1".into()),
            "an earlier attempt stays linked to the step it ran"
        );
        let mut fork = opened.clone();
        fork.forked_from_chat_id = Some("source".into());
        assert_eq!(
            link(&fork, std::slice::from_ref(&bound)),
            Some(ThreadLink {
                parent: "source".into(),
                kind: LinkKind::ForkedFrom,
                step_id: None
            }),
            "a fork is a label even where its row says created_by"
        );
        let mut side = child(None);
        side.sidechat_source_chat_id = Some("lead".into());
        assert_eq!(link(&side, &[]).map(|l| l.kind), Some(LinkKind::SidechatOf));
        assert_eq!(link(&child(None), &[]), None);
        let mut supervisor = opened.clone();
        supervisor.id = format!("{SUPERVISOR_CHAT_PREFIX}dev");
        assert_eq!(link(&supervisor, &[]), None);
    }

    #[test]
    fn plan_progress_leaves_skipped_steps_out_of_the_total() {
        use ThreadState::*;
        assert_eq!(
            plan_progress(&[
                Done,
                Skipped,
                Working,
                Planned,
                WaitingOnYou,
                Done,
                Failed,
                ReadyForReview,
                Cancelled
            ]),
            PlanProgress { done: 2, total: 8 }
        );
        assert_eq!(plan_progress(&[]), PlanProgress::default());
    }

    #[test]
    fn task_patch_tells_a_cleared_field_from_an_absent_one() {
        let patch: TaskPatch =
            serde_json::from_value(serde_json::json!({ "dueOn": null, "chatId": "c" })).unwrap();
        assert_eq!(patch.due_on, Some(None));
        assert_eq!(patch.chat_id, Some(Some("c".into())));
        assert_eq!(patch.space_id, None);
        assert_eq!(
            serde_json::to_value(&patch).unwrap(),
            serde_json::json!({ "dueOn": null, "chatId": "c" })
        );
        let patch: TaskPatch =
            serde_json::from_value(serde_json::json!({ "sendError": null })).unwrap();
        assert_eq!(patch.send_error, Some(None));
        let patch: TaskStepPatch =
            serde_json::from_value(serde_json::json!({ "outcome": null, "chatId": "c" })).unwrap();
        assert_eq!(patch.outcome, Some(None));
        assert_eq!(patch.chat_id, Some(Some("c".into())));
        assert_eq!(patch.title, None);
        assert_eq!(patch.turn, None);
        let patch: TaskStepPatch = serde_json::from_value(
            serde_json::json!({ "turn": { "ended": "completed", "turn": "m1" } }),
        )
        .unwrap();
        assert_eq!(
            patch.turn,
            Some(Some(StepTurn {
                ended: StepTurnEnd::Completed,
                turn: Some("m1".into()),
                facts: None,
            }))
        );
        let patch: TaskStepPatch =
            serde_json::from_value(serde_json::json!({ "turn": null })).unwrap();
        assert_eq!(patch.turn, Some(None));
        assert_eq!(
            serde_json::to_value(&patch).unwrap(),
            serde_json::json!({ "turn": null })
        );
    }

    #[test]
    fn sidechat_expires_at_24_hours_from_creation_not_last_activity() {
        let mut chat: Chat = serde_json::from_value(serde_json::json!({
            "id": "side", "deviceId": "dev", "archived": false,
            "createdAt": "2026-09-18T00:00:00Z", "sidechatSourceChatId": "parent"
        }))
        .unwrap();
        let deadline = chat.created_at + chrono::Duration::hours(24);
        assert!(!chat.sidechat_expired(chat.created_at - chrono::Duration::seconds(1)));
        assert!(!chat.sidechat_expired(deadline - chrono::Duration::milliseconds(1)));
        assert!(chat.sidechat_expired(deadline));
        chat.last_message_at = Some(deadline + chrono::Duration::minutes(1));
        assert!(chat.sidechat_expired(deadline + chrono::Duration::minutes(1)));
        chat.sidechat_source_chat_id = None;
        assert!(!chat.sidechat_expired(deadline + chrono::Duration::days(100)));
    }

    #[test]
    fn a_child_kind_round_trips_and_an_unknown_one_costs_only_itself() {
        let row = |extra: serde_json::Value| {
            let mut row = serde_json::json!({
                "id": "c", "deviceId": "d", "archived": false,
                "createdAt": "2026-11-13T10:00:00Z", "createdByChatId": "p"
            });
            for (k, v) in extra.as_object().unwrap() {
                row[k] = v.clone();
            }
            row
        };
        let chat: Chat =
            serde_json::from_value(row(serde_json::json!({ "childKind": "subagent" }))).unwrap();
        assert_eq!(chat.child_kind, Some(ChildKind::Subagent));
        assert_eq!(
            serde_json::to_value(&chat).unwrap()["childKind"],
            "subagent"
        );
        let side: Chat =
            serde_json::from_value(row(serde_json::json!({ "childKind": "side" }))).unwrap();
        assert_eq!(side.child_kind, Some(ChildKind::Side));
        for extra in [
            serde_json::json!({ "childKind": "orbit" }),
            serde_json::json!({ "childKind": 3 }),
            serde_json::json!({}),
        ] {
            let chat: Chat = serde_json::from_value(row(extra)).unwrap();
            assert_eq!(chat.child_kind, None);
            assert!(
                serde_json::to_value(&chat)
                    .unwrap()
                    .get("childKind")
                    .is_none()
            );
        }
    }

    #[test]
    fn outside_workspace_reads_round_trip_without_breaking_older_reasons() {
        let reason = WorkspaceReadOnlyReason::OutsideWorkspace;
        assert_eq!(serde_json::to_value(reason).unwrap(), "outsideWorkspace");
        assert_eq!(
            serde_json::from_value::<WorkspaceReadOnlyReason>(serde_json::json!("symlink"))
                .unwrap(),
            WorkspaceReadOnlyReason::Symlink,
            "older peers keep parsing every reason they knew"
        );
    }

    #[test]
    fn sessions_from_an_engine_that_predates_the_command_field_still_parse() {
        let sessions: Vec<Session> = serde_json::from_value(serde_json::json!([{
            "chatId": "c", "deviceId": "dev", "status": "idle",
            "heldBySubagents": false, "compacting": false,
            "updatedAt": "2026-11-01T13:39:40Z",
            "backgroundTasks": [
                {"id": "b1", "kind": "shell", "label": "Build Dev 71",
                 "startedAt": "2026-11-01T13:37:41Z"},
                {"id": "b2", "kind": "shell", "label": "Wait for the tests"}
            ]
        }]))
        .unwrap();
        let tasks = &sessions[0].background_tasks;
        assert_eq!(tasks[0].command, "Build Dev 71");
        assert_eq!(tasks[0].kind, BackgroundTaskKind::Shell);
        assert_eq!(tasks[1].command, "Wait for the tests");
    }

    #[test]
    fn legacy_chat_connectivity_has_no_live_delivery_proof() {
        let chat: ChatConnectivity = serde_json::from_value(serde_json::json!({
            "chatId": "remote",
            "connected": true,
            "syncState": "synced"
        }))
        .unwrap();
        assert!(!chat.delivery_live);
        let mut live = chat;
        live.delivery_live = true;
        assert_eq!(serde_json::to_value(live).unwrap()["deliveryLive"], true);
    }

    #[test]
    fn checkout_change_request_status_round_trips_all_states_as_camel_case() {
        for (state, encoded_state) in [
            (ChangeRequestState::Open, "open"),
            (ChangeRequestState::Closed, "closed"),
            (ChangeRequestState::Merged, "merged"),
        ] {
            let status = CheckoutChangeRequestStatus {
                checkout_id: "checkout-1".into(),
                device_id: "device-1".into(),
                cwd: "/repo".into(),
                branch: "feature/change".into(),
                change_request: Some(ChangeRequestSummary {
                    provider: "github".into(),
                    number: 90,
                    title: "Model checkout change request status".into(),
                    url: "https://github.com/acme/zeron/pull/90".into(),
                    state,
                    base_ref: "main".into(),
                    head_ref: "feature/change".into(),
                    signals: None,
                }),
                updated_at: Utc.with_ymd_and_hms(2026, 8, 15, 12, 30, 0).unwrap(),
            };

            let value = serde_json::to_value(&status).unwrap();
            assert_eq!(value["checkoutId"], "checkout-1");
            assert_eq!(value["deviceId"], "device-1");
            assert_eq!(value["changeRequest"]["state"], encoded_state);
            assert_eq!(value["changeRequest"]["baseRef"], "main");
            assert_eq!(value["changeRequest"]["headRef"], "feature/change");
            assert_eq!(
                serde_json::from_value::<CheckoutChangeRequestStatus>(value).unwrap(),
                status
            );
        }
    }

    #[test]
    fn change_request_list_item_round_trips_all_states_as_camel_case() {
        for (state, encoded_state) in [
            (ChangeRequestState::Open, "open"),
            (ChangeRequestState::Closed, "closed"),
            (ChangeRequestState::Merged, "merged"),
        ] {
            let item = ChangeRequestListItem {
                provider: "github".into(),
                author: Default::default(),
                head_ref_oid: String::new(),
                ci: Default::default(),
                viewer_did_author: None,
                viewer_review_requested: None,
                repository: "private-owner/private-repo".into(),
                number: 123,
                title: "Add pull request dashboard".into(),
                url: "https://github.com/private-owner/private-repo/pull/123".into(),
                state,
                is_draft: true,
                review_decision: ChangeRequestReviewDecision::ChangesRequested,
                additions: 42,
                deletions: 7,
                mergeability: ChangeRequestMergeability::Conflicting,
                created_at: Utc.with_ymd_and_hms(2026, 8, 10, 9, 30, 0).unwrap(),
                updated_at: Utc.with_ymd_and_hms(2026, 8, 19, 12, 0, 0).unwrap(),
            };

            let value = serde_json::to_value(&item).unwrap();
            assert_eq!(value["repository"], "private-owner/private-repo");
            assert_eq!(value["state"], encoded_state);
            assert_eq!(value["isDraft"], true);
            assert_eq!(value["reviewDecision"], "changesRequested");
            assert_eq!(value["additions"], 42);
            assert_eq!(value["deletions"], 7);
            assert_eq!(value["mergeability"], "conflicting");
            assert_eq!(value["createdAt"], "2026-08-10T09:30:00Z");
            assert_eq!(value["updatedAt"], "2026-08-19T12:00:00Z");
            assert!(value.get("baseRef").is_none());
            assert!(value.get("headRef").is_none());
            assert_eq!(
                serde_json::from_value::<ChangeRequestListItem>(value).unwrap(),
                item
            );
        }
    }

    #[test]
    fn change_request_mergeability_round_trips_all_states() {
        for (state, encoded) in [
            (ChangeRequestMergeability::Mergeable, "mergeable"),
            (ChangeRequestMergeability::Conflicting, "conflicting"),
            (ChangeRequestMergeability::Unknown, "unknown"),
        ] {
            let value = serde_json::to_value(state).unwrap();
            assert_eq!(value, encoded);
            assert_eq!(
                serde_json::from_value::<ChangeRequestMergeability>(value).unwrap(),
                state
            );
        }
    }

    #[test]
    fn change_request_review_decision_round_trips_and_defaults_when_absent() {
        for (decision, encoded) in [
            (ChangeRequestReviewDecision::Approved, "approved"),
            (
                ChangeRequestReviewDecision::ChangesRequested,
                "changesRequested",
            ),
            (
                ChangeRequestReviewDecision::ReviewRequired,
                "reviewRequired",
            ),
            (ChangeRequestReviewDecision::Unknown, "unknown"),
        ] {
            let value = serde_json::to_value(decision).unwrap();
            assert_eq!(value, encoded);
            assert_eq!(
                serde_json::from_value::<ChangeRequestReviewDecision>(value).unwrap(),
                decision
            );
        }

        let mut value = serde_json::to_value(ChangeRequestListItem {
            provider: "github".into(),
            author: Default::default(),
            head_ref_oid: String::new(),
            ci: Default::default(),
            viewer_did_author: None,
            viewer_review_requested: None,
            repository: "acme/zeron".into(),
            number: 1,
            title: "No decision".into(),
            url: "https://github.com/acme/zeron/pull/1".into(),
            state: ChangeRequestState::Open,
            is_draft: false,
            review_decision: ChangeRequestReviewDecision::Approved,
            additions: 1,
            deletions: 0,
            mergeability: ChangeRequestMergeability::Mergeable,
            created_at: Utc.with_ymd_and_hms(2026, 8, 10, 9, 30, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2026, 8, 19, 12, 0, 0).unwrap(),
        })
        .unwrap();
        value.as_object_mut().unwrap().remove("reviewDecision");
        assert_eq!(
            serde_json::from_value::<ChangeRequestListItem>(value)
                .unwrap()
                .review_decision,
            ChangeRequestReviewDecision::Unknown
        );
    }

    #[test]
    fn checkout_file_diff_text_contract_is_camel_case() {
        let request = GetCheckoutFileDiffTextRequest {
            checkout_id: "checkout".into(),
            cwd: "/repo".into(),
            path: "src/lib.rs".into(),
            mode: "branch".into(),
            base_ref: Some("main".into()),
            chat_id: None,
            commit_sha: Some("deadbeef".into()),
            diff_checksum: "abc".into(),
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(value["checkoutId"], "checkout");
        assert_eq!(value["diffChecksum"], "abc");
        assert_eq!(value["commitSha"], "deadbeef");
        assert_eq!(
            serde_json::from_value::<GetCheckoutFileDiffTextRequest>(value).unwrap(),
            request
        );
    }

    #[test]
    fn create_worktree_outcome_accepts_legacy_reply_and_stays_flattened() {
        let legacy = serde_json::json!({
            "repoPath": "/repo",
            "path": "/worktree",
            "branch": "zeron/branch",
            "name": "branch",
            "checkoutId": "checkout",
        });
        let outcome: CreateWorktreeOutcome = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(outcome.worktree.path, "/worktree");
        assert!(outcome.setup_action.is_none());
        assert!(outcome.setup_error.is_none());

        let encoded = serde_json::to_value(outcome).unwrap();
        assert_eq!(encoded["path"], legacy["path"]);
        assert!(encoded.get("worktree").is_none());
        assert!(encoded.get("setupAction").is_none());
        assert!(encoded.get("setupError").is_none());
        assert!(serde_json::from_value::<Worktree>(encoded).is_ok());
    }

    #[test]
    fn workspace_file_requests_flatten_target_and_omit_options() {
        let request = ListWorkspaceDirectoryRequest {
            target: WorkspaceTarget {
                chat_id: Some("chat-1".into()),
                space_id: None,
                checkout_path: None,
            },
            directory: "src/日本語".into(),
            include_ignored: false,
            cursor: None,
        };
        let value = serde_json::to_value(&request).unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "chatId": "chat-1",
                "directory": "src/日本語",
                "includeIgnored": false,
            })
        );
        assert_eq!(
            serde_json::from_value::<ListWorkspaceDirectoryRequest>(value).unwrap(),
            request
        );

        let requests = [
            serde_json::to_value(SearchWorkspaceFilesRequest {
                target: request.target.clone(),
                query: "main".into(),
                include_ignored: false,
                limit: None,
            })
            .unwrap(),
            serde_json::to_value(ReadWorkspaceFileRequest {
                target: request.target.clone(),
                path: "src/main.rs".into(),
            })
            .unwrap(),
            serde_json::to_value(WatchWorkspaceFilesRequest {
                target: request.target,
            })
            .unwrap(),
        ];
        assert!(requests.iter().all(|value| value["chatId"] == "chat-1"));
    }

    #[test]
    fn warm_workspace_search_flattens_its_target() {
        // Early clients also sent a `pin` flag; it is ignored now.
        let request: WarmWorkspaceSearchRequest =
            serde_json::from_value(serde_json::json!({ "chatId": "chat-1", "pin": true })).unwrap();
        assert_eq!(request.target.chat_id.as_deref(), Some("chat-1"));
        assert_eq!(
            serde_json::to_value(WarmWorkspaceSearchResult {
                state: WorkspaceSearchIndexState::Building,
            })
            .unwrap(),
            serde_json::json!({ "state": "building" })
        );
    }

    #[test]
    fn workspace_write_outcomes_have_stable_tags() {
        let written = WriteWorkspaceFileOutcome::Written {
            file: WorkspaceFileWriteResult {
                path: "src/emoji-🛰️.rs".into(),
                content_hash: "hash-2".into(),
                size: 12,
                modified_at: None,
            },
        };
        assert_eq!(
            serde_json::to_value(&written).unwrap(),
            serde_json::json!({
                "status": "written",
                "file": {
                    "path": "src/emoji-🛰️.rs",
                    "contentHash": "hash-2",
                    "size": 12,
                }
            })
        );
        assert_eq!(
            serde_json::from_value::<WriteWorkspaceFileOutcome>(
                serde_json::to_value(&written).unwrap()
            )
            .unwrap(),
            written
        );

        let conflict = WriteWorkspaceFileOutcome::Conflict {
            reason: WorkspaceFileConflictReason::Changed,
            current_content_hash: Some("hash-3".into()),
            current_modified_at: None,
        };
        assert_eq!(
            serde_json::to_value(&conflict).unwrap(),
            serde_json::json!({
                "status": "conflict",
                "reason": "changed",
                "currentContentHash": "hash-3",
            })
        );
    }

    #[test]
    fn workspace_file_change_contract_is_camel_case() {
        let changes = WorkspaceFileChanges {
            sequence: 4,
            resync_required: false,
            changes: vec![WorkspaceFileChange {
                operation_id: None,
                kind: WorkspaceFileChangeKind::Renamed,
                path: "src/new.rs".into(),
                old_path: Some("src/old.rs".into()),
            }],
        };
        let value = serde_json::to_value(&changes).unwrap();
        assert_eq!(value["resyncRequired"], false);
        assert_eq!(value["changes"][0]["kind"], "renamed");
        assert_eq!(value["changes"][0]["oldPath"], "src/old.rs");
        assert_eq!(
            serde_json::from_value::<WorkspaceFileChanges>(value).unwrap(),
            changes
        );
    }
}

/// Host capabilities; absent fields keep older peers read-only for mutations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceMutationCapabilities {
    #[serde(default)]
    pub move_entry: bool,
    #[serde(default)]
    pub delete_entry: bool,
    /// `CreateWorkspaceEntry`: an empty file or folder made at a new path.
    #[serde(default)]
    pub create_entry: bool,
}

/// An empty file or folder at a path where nothing is, never replacing
/// anything (an entry already there is `DestinationExists`). Its parent
/// folder must already be there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorkspaceEntryRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub operation_id: String,
    pub expected_checkout_id: String,
    pub path: String,
    /// `File` or `Directory`; links are never made.
    pub kind: WorkspaceEntryKind,
}

/// Rename and move share the same no-replacement operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveWorkspaceEntryRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub operation_id: String,
    pub expected_checkout_id: String,
    pub source_path: String,
    pub destination_path: String,
    pub expected_source_revision: String,
    pub expected_kind: WorkspaceEntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteWorkspaceEntryRequest {
    #[serde(flatten)]
    pub target: WorkspaceTarget,
    pub operation_id: String,
    pub expected_checkout_id: String,
    pub path: String,
    pub expected_source_revision: String,
    pub expected_kind: WorkspaceEntryKind,
    /// Explicit consent to delete the directory's current contents.
    pub recursive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum WorkspaceMutationOutcome {
    #[serde(rename_all = "camelCase")]
    Applied {
        operation_id: String,
        checkout_id: String,
        change: WorkspaceFileChange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<WorkspaceEntry>,
    },
    #[serde(rename_all = "camelCase")]
    Rejected {
        operation_id: String,
        reason: WorkspaceMutationRejection,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceMutationRejection {
    InvalidPath,
    WorkspaceChanged,
    SourceMissing,
    SourceChanged,
    DestinationExists,
    InvalidDestination,
    PermissionDenied,
    Unsupported,
    Busy,
    PartialFailure,
}

#[cfg(test)]
mod mutation_contract_tests {
    use super::*;
    #[test]
    fn old_peers_remain_readable_without_mutation_support() {
        let page: WorkspaceDirectoryPage = serde_json::from_value(serde_json::json!({
            "directory":"", "entries":[{"path":"a", "name":"a", "kind":"file", "ignored":false, "readOnly":false}],
            "truncated":false
        })).unwrap();
        assert_eq!(page.checkout_id, None);
        assert_eq!(page.mutation_capabilities, None);
        assert_eq!(page.entries[0].mutation_revision, None);
        let change: WorkspaceFileChange =
            serde_json::from_value(serde_json::json!({"kind":"removed", "path":"a"})).unwrap();
        assert_eq!(change.operation_id, None);
    }
    #[test]
    fn mutation_requests_and_outcomes_round_trip() {
        let request = serde_json::json!({"chatId":"chat", "operationId":"op", "expectedCheckoutId":"checkout", "sourcePath":"a", "destinationPath":"b", "expectedSourceRevision":"rev", "expectedKind":"file"});
        let decoded: MoveWorkspaceEntryRequest = serde_json::from_value(request.clone()).unwrap();
        let encoded = serde_json::to_value(decoded).unwrap();
        for (key, value) in request.as_object().unwrap() {
            assert_eq!(&encoded[key], value);
        }
        let delete: DeleteWorkspaceEntryRequest = serde_json::from_value(serde_json::json!({"chatId":"chat", "operationId":"op", "expectedCheckoutId":"checkout", "path":"a", "expectedSourceRevision":"rev", "expectedKind":"directory", "recursive":true})).unwrap();
        assert_eq!(
            serde_json::from_value::<DeleteWorkspaceEntryRequest>(
                serde_json::to_value(&delete).unwrap()
            )
            .unwrap(),
            delete
        );
        let create: CreateWorkspaceEntryRequest = serde_json::from_value(serde_json::json!({"spaceId":"space", "operationId":"op", "expectedCheckoutId":"checkout", "path":"src/new.rs", "kind":"file"})).unwrap();
        assert_eq!(create.kind, WorkspaceEntryKind::File);
        assert_eq!(
            serde_json::from_value::<CreateWorkspaceEntryRequest>(
                serde_json::to_value(&create).unwrap()
            )
            .unwrap(),
            create
        );
        let outcome = WorkspaceMutationOutcome::Rejected {
            operation_id: "op".into(),
            reason: WorkspaceMutationRejection::DestinationExists,
            message: "Destination exists".into(),
        };
        assert_eq!(
            serde_json::from_value::<WorkspaceMutationOutcome>(
                serde_json::to_value(&outcome).unwrap()
            )
            .unwrap(),
            outcome
        );
        assert!(
            serde_json::from_value::<WorkspaceMutationRejection>(serde_json::json!("overwrite"))
                .is_err()
        );
    }
}

#[cfg(test)]
mod space_icon_tests {
    use super::SpaceIcon;

    fn icon(emoji: Option<&str>, image: Option<&str>, hue: Option<&str>) -> SpaceIcon {
        SpaceIcon { emoji: emoji.map(Into::into), image: image.map(Into::into), hue: hue.map(Into::into) }
    }

    #[test]
    fn a_space_icon_is_trimmed_checked_and_empty_is_none() {
        assert_eq!(icon(Some(" 🚀 "), None, Some("violet")).normalized(), Ok(Some(icon(Some("🚀"), None, Some("violet")))));
        assert_eq!(icon(Some("  "), Some(""), None).normalized(), Ok(None));
        assert_eq!(icon(None, Some("https://e.test/auth/avatars/a"), None).normalized(), Ok(Some(icon(None, Some("https://e.test/auth/avatars/a"), None))));
        // A family with skin tones fits; a paragraph doesn't.
        assert!(icon(Some("👩🏽\u{200d}👩🏽\u{200d}👧🏽"), None, None).normalized().is_ok());
        assert_eq!(icon(Some(&"x".repeat(65)), None, None).normalized(), Err("emoji"));
        assert_eq!(icon(Some("a\nb"), None, None).normalized(), Err("emoji"));
        assert_eq!(icon(None, Some("http://e.test/a.png"), None).normalized(), Err("image"));
        assert_eq!(icon(None, Some("file:///etc/passwd"), None).normalized(), Err("image"));
        assert_eq!(icon(None, None, Some("Violet")).normalized(), Err("hue"));
        assert_eq!(icon(Some("🚀"), Some("https://e.test/a"), None).normalized(), Err("both"));
        // A hue alone colours the default tile.
        assert_eq!(icon(None, None, Some("amber")).normalized(), Ok(Some(icon(None, None, Some("amber")))));
    }
}
