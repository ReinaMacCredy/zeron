pub mod attachments;
pub mod auth;
pub mod catalog;
pub mod claude_config;
mod client;
pub mod computer;
pub mod cloud;
mod cloud_stage;
pub mod config;
pub mod connectivity;
mod crash;
mod demo;
pub mod device_key;
pub mod plugins;
pub mod error;
pub mod handoff;
pub mod events;
pub mod host_settings;
pub mod invocations;
mod host_stream;
mod live;
pub mod provider_login;
pub mod providers;
pub mod model_picks;
pub mod model_menu;
pub mod model_switch;
pub mod rpc;
pub mod runtime;
mod search;
pub mod session;
mod open_thread;
pub mod thread_mentions;
pub mod subagents;
pub mod terminal;
pub mod workspace;

pub use client::chat_files::ChatFolder;
pub use client::{
    Client, NewSession, PRELOAD_CAP, PushPrefs, SessionTarget, ToolOutput, WARM_SESSION_CAP,
};
pub use cloud::CloudRepoRef;
pub use config::{
    AuthTokens, ClientConfig, Credentials, DemoFixture, DemoOptions, StreamSpeed, TranscriptScale,
};
pub use connectivity::{Connectivity, ConnectivityState, SendState};
pub use error::ClientError;
pub use events::{ClientEvent, ClientListener};
pub use provider_login::{LoginProvider, ProviderLoginStart};
pub use search::{FileHit, MessageHit, MessagePage, MessageSearch};
pub use session::{
    AppendHint, BusyPolicy, ComposerState, ControlSessions, Entry, HostCapabilities, HostInfo,
    InputRequest, LiveStatus, LocalEcho, OutgoingAttachment, PendingKind, PendingSend, QueueEditAction,
    QueueEditFinish, QueueEditLease, QueueEditStart, QueueGate, QueueItem, QueuePrimaryAction,
    RoomState, SendOutcome, SendRequest, SessionHandle, SessionSnapshot, SkillFile, SnapshotDelta,
    SnapshotWatch, TranscriptLoad,
};
pub use subagents::{SubagentInfo, SubagentOrigin, SubagentSink, SubagentState, SubagentWatch};
pub use terminal::{TerminalInfo, TerminalLink, TerminalReplies, TerminalSink, TerminalUpdate};
pub use workspace::{
    ContextChat, DeviceView, FrontGroup, FrontPage, HostRef, MovedLists, OutlineRow, ProjectRef, ProjectView,
    PullRequestGroups, SearchField, SearchHit, SectionView, SessionRow, SidebarView, TaskDetail,
    TaskDraft, TaskRow, TasksPage, TodayPage, TodayPart, TodayPullRequests, TodaySlot, TodayTask,
    TodayUsage, ThreadGroup, ThreadLine, ThreadList, ThreadMark, WorkspaceChange, WorkspaceSnapshot, project_color_index, relative_time_label,
};
pub use zeron_term_link::remote::TerminalPath;

pub use zeron_doc::{MessagePart, MessageRole, MessageStatus, SessionMessageEntry};
pub use zeron_proto::sidebar_view::{SidebarOrganization, SidebarSort};
pub use zeron_proto::{
    ChangeRequestState, ChangeRequestSummary, ChatConfig, ChatIndicator, ContextUsage,
    UserInputAnswer, UserInputQuestion, WorktreeSpec,
};

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub(crate) fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn read<T>(lock: &std::sync::RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn write<T>(lock: &std::sync::RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
