use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use zeron_doc::{MessagePart, MessageRole, MessageStatus, SessionMessageEntry};
use zeron_proto::{ChatIndicator, ContextUsage, UserInputAnswer, UserInputQuestion};

use crate::connectivity::SendState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEcho {
    pub state: SendState,
    pub sent_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppendHint {
    pub base_rev: u64,
    pub part_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub rev: u64,
    pub message: Arc<SessionMessageEntry>,
    pub echo: Option<LocalEcho>,
    pub append: Option<AppendHint>,
}

impl Entry {
    pub fn role(&self) -> MessageRole {
        self.message.role
    }

    pub fn parts(&self) -> &[MessagePart] {
        &self.message.parts
    }

    pub fn is_streaming(&self) -> bool {
        self.message.status == Some(MessageStatus::Streaming)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotDelta {
    pub reset: bool,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl SnapshotDelta {
    pub fn is_empty(&self) -> bool {
        !self.reset && self.changed.is_empty() && self.removed.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SessionSnapshot {
    pub chat_id: String,
    pub revision: u64,
    pub entries: Vec<Arc<Entry>>,
    pub transcript_len: usize,
    pub streaming: bool,
    pub working: bool,
    /// The turn runs, and its host has not yet said that this is all of its text.
    pub behind: bool,
    /// The text that arrives now was said before the person looked: it is shown, not played.
    pub catching_up: bool,
    pub working_since_ms: Option<i64>,
    pub token_rate: Option<u32>,
    pub controls: Arc<super::ControlSessions>,
    pub limits_rev: u64,
    pub compaction: Option<(zeron_proto::transcript::CompactionWait, i64)>,
    /// This device's unadopted sends, oldest first. Their echo entries are
    /// `entries[transcript_len..]` (same order, same ids).
    pub pending: Vec<PendingSend>,
    pub context_usage: Option<ContextUsage>,
    pub hydrated: bool,
    pub restored_at_ms: Option<i64>,
    pub delta: SnapshotDelta,
    pub(crate) index: Arc<HashMap<String, usize>>,
    pub input_answers: Arc<HashMap<String, Vec<UserInputAnswer>>>,
}

impl SessionSnapshot {
    pub fn transcript(&self) -> &[Arc<Entry>] {
        &self.entries[..self.transcript_len]
    }

    pub fn transcript_messages(&self) -> Vec<Arc<SessionMessageEntry>> {
        self.transcript()
            .iter()
            .map(|e| e.message.clone())
            .collect()
    }

    pub fn entry(&self, id: &str) -> Option<&Arc<Entry>> {
        self.index.get(id).and_then(|&ix| self.entries.get(ix))
    }

    pub fn position(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    pub fn changes_since(&self, older: &SessionSnapshot) -> SnapshotDelta {
        if older.chat_id != self.chat_id || older.revision == 0 {
            return SnapshotDelta {
                reset: true,
                changed: self.entries.iter().map(|e| e.id.clone()).collect(),
                removed: Vec::new(),
            };
        }
        if Arc::ptr_eq(&older.index, &self.index) {
            let changed = self.entries.iter().zip(&older.entries).filter(|(new, old)| !Arc::ptr_eq(new, old));
            return SnapshotDelta {
                reset: false,
                changed: changed.map(|(new, _)| new.id.clone()).collect(),
                removed: Vec::new(),
            };
        }
        let changed = self
            .entries
            .iter()
            .filter(|entry| {
                older
                    .entry(&entry.id)
                    .is_none_or(|old| !Arc::ptr_eq(old, entry))
            })
            .map(|e| e.id.clone())
            .collect();
        let current: HashSet<&str> = self.entries.iter().map(|e| e.id.as_str()).collect();
        let removed = older
            .entries
            .iter()
            .filter(|e| !current.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect();
        SnapshotDelta {
            reset: false,
            changed,
            removed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueGate {
    Editing {
        owner_device_id: String,
        expires_at_ms: i64,
        mine: bool,
    },
    ReviewRequired { owner_device_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
    pub id: String,
    pub text: String,
    pub visible_text: String,
    pub attachments: Vec<String>,
    pub hold_for_turn_end: bool,
    pub issued_by: String,
    pub from_this_device: bool,
    pub issued_at_ms: i64,
    pub edited_at_ms: Option<i64>,
    pub gate: Option<QueueGate>,
    pub action_pending: bool,
    pub from_label: Option<String>,
    /// What the row's send button does; `None` while it cannot deliver.
    pub primary_action: Option<QueuePrimaryAction>,
    /// The first image attachment, for the row's thumbnail.
    pub image: Option<String>,
    /// What the row waits for: "Uploading photo", "Sending" once it was sent
    /// now, or why the host holds a steer.
    pub waits_label: Option<String>,
}

/// The desktop queue row's primary action (`crates/ui/src/queue.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePrimaryAction {
    /// Text into the live turn, which keeps running.
    Steer,
    /// Text at the next turn: this agent cannot steer mid-turn.
    SendNext,
    /// Attachments need a fresh request, so the live turn is interrupted.
    SendNow,
}

impl QueuePrimaryAction {
    pub fn resolve(
        blocked: bool,
        host_supports_actions: bool,
        has_attachments: bool,
        steers_mid_turn: bool,
    ) -> Option<Self> {
        (!blocked && host_supports_actions).then_some(if has_attachments {
            Self::SendNow
        } else if steers_mid_turn {
            Self::Steer
        } else {
            Self::SendNext
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    Run,
    Steer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSend {
    pub message_id: String,
    pub text: String,
    pub visible_text: String,
    pub images: Vec<String>,
    pub kind: PendingKind,
    pub sent_at_ms: i64,
    pub state: SendState,
    pub removable: bool,
    /// The host took it and it never came to the chat. It may have run, so only the person sends it again.
    pub lost: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputRequest {
    pub entry_id: String,
    pub request_id: String,
    pub questions: Vec<UserInputQuestion>,
    pub destructive: bool,
    /// An answer is on its way to the host, or was applied there and has not come back yet.
    pub answered: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostCapabilities {
    pub message_queue: bool,
    pub queue_actions: bool,
    pub queue_attachments: bool,
    pub clean_attachment_text: bool,
    pub queue_edit_lease: bool,
    /// The host sends a row marked `send_now` by any device.
    pub queue_send_now: bool,
    pub queued_attachments: bool,
    pub mid_turn_steering: Option<bool>,
    /// The access modes the chat's harness honors (unknown until a live catalog).
    pub access_modes: Option<Vec<zeron_proto::AccessMode>>,
    pub supports_plan: Option<bool>,
    /// The host moves the chat to another provider between turns; older
    /// hosts would resume one provider's session under another.
    pub provider_switch: bool,
    pub attachment_store: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub device_id: String,
    pub name: Option<String>,
    pub online: bool,
    pub capabilities: HostCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveStatus {
    pub indicator: ChatIndicator,
    pub turn_running: bool,
    pub working_since_ms: Option<i64>,
    pub streaming: bool,
    pub can_interrupt: bool,
    /// Nothing runs and the last turn stopped short: an empty composer's
    /// send button resumes it.
    pub resumable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomState {
    pub connected: bool,
    pub retry_at_ms: Option<i64>,
    pub degraded: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TranscriptLoad {
    #[default]
    Ready,
    Syncing,
    Reconnecting,
    Offline,
    HostAway,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LoadInputs {
    pub has_content: bool,
    pub has_messages: bool,
    pub network: bool,
    pub generation: u32,
    pub room_answered: bool,
    pub host_online: bool,
    pub waited_too_long: bool,
}

pub(crate) fn transcript_load(i: LoadInputs) -> TranscriptLoad {
    if i.has_content || !i.has_messages || i.generation < 2 {
        return TranscriptLoad::Ready;
    }
    if !i.network {
        return TranscriptLoad::Offline;
    }
    if !i.room_answered {
        return if i.waited_too_long { TranscriptLoad::Reconnecting } else { TranscriptLoad::Syncing };
    }
    if i.generation < zeron_proto::relay_gen::RELAY_ROOM_GEN {
        return TranscriptLoad::Ready;
    }
    if i.host_online && !i.waited_too_long {
        TranscriptLoad::Syncing
    } else {
        TranscriptLoad::HostAway
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposerState {
    pub chat_id: String,
    pub revision: u64,
    pub title: String,
    pub host: HostInfo,
    pub live: LiveStatus,
    pub queue: Vec<QueueItem>,
    pub pending_sends: Vec<PendingSend>,
    pub send_state: Option<SendState>,
    pub delivery_degraded: bool,
    pub room: RoomState,
    pub transfer_progress: Option<f64>,
    /// None of it has moved for a while: the host isn't answering, and the phone keeps trying.
    pub transfer_stalled: bool,
    pub open_input: Option<InputRequest>,
    pub queue_error: Option<String>,
    pub last_submitted_message_id: Option<String>,
    pub context_usage: Option<ContextUsage>,
    pub limit: Option<zeron_proto::LimitResume>,
    pub compacting: bool,
    pub compact_blocked: Option<String>,
    pub resume_compaction: Option<zeron_proto::compaction::ResumeCompaction>,
    pub prediction: Option<String>,
    pub review: Option<super::ReviewChip>,
    pub staged_comments: Vec<zeron_proto::comments::ReviewComment>,
    pub review_revision: u64,
    pub background_shells: usize,
    /// What to show in place of an empty transcript, if anything.
    pub transcript_load: TranscriptLoad,
}

#[cfg(test)]
mod load_tests {
    use super::*;

    fn relayed() -> LoadInputs {
        LoadInputs {
            has_messages: true,
            network: true,
            generation: 3,
            room_answered: true,
            host_online: true,
            ..Default::default()
        }
    }

    #[test]
    fn what_is_stored_here_always_shows() {
        for has_content in [LoadInputs { has_content: true, network: false, ..relayed() },
            LoadInputs { has_content: true, host_online: false, waited_too_long: true, ..relayed() }] {
            assert_eq!(transcript_load(has_content), TranscriptLoad::Ready);
        }
    }

    #[test]
    fn a_chat_with_no_messages_is_really_empty() {
        let empty = LoadInputs { has_messages: false, host_online: false, ..relayed() };
        assert_eq!(transcript_load(empty), TranscriptLoad::Ready);
    }

    #[test]
    fn no_network_says_offline_before_anything_else() {
        let i = LoadInputs { network: false, room_answered: false, ..relayed() };
        assert_eq!(transcript_load(i), TranscriptLoad::Offline);
        let stored = LoadInputs { network: false, generation: 2, room_answered: false, ..relayed() };
        assert_eq!(transcript_load(stored), TranscriptLoad::Offline);
    }

    #[test]
    fn a_relayed_chat_waits_on_its_host_and_never_forever() {
        assert_eq!(transcript_load(relayed()), TranscriptLoad::Syncing);
        let away = LoadInputs { host_online: false, ..relayed() };
        assert_eq!(transcript_load(away), TranscriptLoad::HostAway);
        let silent = LoadInputs { waited_too_long: true, ..relayed() };
        assert_eq!(transcript_load(silent), TranscriptLoad::HostAway);
    }

    #[test]
    fn a_stored_chat_believes_its_room() {
        let stored = LoadInputs { generation: 2, host_online: false, ..relayed() };
        assert_eq!(transcript_load(stored), TranscriptLoad::Ready);
    }

    #[test]
    fn a_room_that_doesnt_answer_stops_spinning() {
        let i = LoadInputs { room_answered: false, ..relayed() };
        assert_eq!(transcript_load(i), TranscriptLoad::Syncing);
        let i = LoadInputs { waited_too_long: true, ..i };
        assert_eq!(transcript_load(i), TranscriptLoad::Reconnecting);
    }

    #[test]
    fn a_retired_room_has_nothing_to_wait_for() {
        let i = LoadInputs { generation: 1, network: false, room_answered: false, ..relayed() };
        assert_eq!(transcript_load(i), TranscriptLoad::Ready);
    }
}
