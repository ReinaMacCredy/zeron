use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};

mod caller;
mod client;
mod computer_host;
mod device_key;
pub mod device_room;
pub mod ipc_auth;
mod server;
mod stream;
mod ws;

pub use caller::{Caller, caller, with_caller};
pub use client::{
    RpcClient, RpcSubscription, connect_ipc, connect_ipc_as_agent, connect_ipc_as_client, connect_ws,
};
pub use computer_host::ComputerHost;
pub use device_key::{DeviceKey, KEY_PROOF_PREFIX};
pub use device_room::{
    CallerProof, CallerProofFn, DeviceFrameHeader, DeviceLink, HostRelay, HostRelayConfig,
    DirectWay, LinkCache, LinkCacheConfig, caller_proof_message,
    NudgeHandler, PeerLiveness, PeerLivenessProbe, StaticToken, TokenError, TokenSource,
    decode_device_frame, device_room_ws_url, encode_device_frame, is_liveness_probe,
};
pub use stream::{DIRECT_UPLOADS, serve_stream, stream_client};
pub use server::{agent_service, serve_connection, serve_ws_listener, serve_ws_listener_scoped};

/// A host drops an upload's staged slices 10 minutes after the last one came. Past this, counted from
/// when that slice was sent, a sender takes them for lost: a slice may still sit in a slow link.
const UPLOAD_ACKS_FRESH_MS: i64 = 5 * 60_000;

/// Wall-clock times, as a sleeping device stops the monotonic one.
pub fn upload_acks_fresh(last_sent_ms: i64, now_ms: i64) -> bool {
    (0..=UPLOAD_ACKS_FRESH_MS).contains(&(now_ms - last_sent_ms))
}

pub const COMPUTER_RUN_SECRET_ENV: &str = zeron_proto::McpServer::RUN_SECRET_ENV;

/// RPC method names — single source of truth for both ends.
/// Full surface: docs/research/feature-inventory.md §2.
pub mod methods {
    pub const VOICE_CAPABILITIES_V2: &str = "VoiceCapabilitiesV2";
    pub const PREPARE_VOICE_V2: &str = "PrepareVoiceV2";
    pub const OWN_VOICE_V2: &str = "OwnVoiceV2";
    pub const NEGOTIATE_VOICE_V2: &str = "NegotiateVoiceV2";
    pub const CONFIRM_VOICE_MEDIA_V2: &str = "ConfirmVoiceMediaV2";
    pub const REPORT_VOICE_MEDIA_V2: &str = "ReportVoiceMediaV2";
    pub const STOP_VOICE_V2: &str = "StopVoiceV2";
    pub const CANCEL_VOICE_ATTEMPT_V2: &str = "CancelVoiceAttemptV2";
    pub const WATCH_PREVIEWS: &str = "WatchPreviews";
    pub const LIST_HARNESSES: &str = "ListHarnesses";
    pub const CANCEL_INSTALL: &str = "CancelInstall";
    pub const INSTALL_HARNESS: &str = "InstallHarness";
    pub const LIST_ACP_REGISTRY: &str = "ListAcpRegistry";
    pub const ADD_ACP_AGENT: &str = "AddAcpAgent";
    pub const REMOVE_ACP_AGENT: &str = "RemoveAcpAgent";
    pub const GET_ACP_AGENT_ENV: &str = "GetAcpAgentEnv";
    pub const SET_ACP_AGENT_ENV: &str = "SetAcpAgentEnv";
    pub const GET_ACP_AGENT_SIGN_IN: &str = "GetAcpAgentSignIn";
    pub const SIGN_OUT_ACP_AGENT: &str = "SignOutAcpAgent";
    pub const SET_ACP_AGENT_KEY: &str = "SetAcpAgentKey";
    pub const ADD_OWN_AGENT: &str = "AddOwnAgent";
    pub const GET_TITLE_SETTINGS: &str = "GetTitleSettings";
    pub const SET_TITLE_SETTINGS: &str = "SetTitleSettings";
    /// Zeron's `advisor` tool: on/off and who answers. No params /
    /// `AdvisorSettings` → `AdvisorSettings`.
    pub const GET_ADVISOR_SETTINGS: &str = "GetAdvisorSettings";
    pub const SET_ADVISOR_SETTINGS: &str = "SetAdvisorSettings";
    /// `{chatId, question?}` → `{advice, harness, model}`: the advisor reads
    /// the calling chat's whole transcript and answers.
    pub const CONSULT_ADVISOR: &str = "ConsultAdvisor";
    /// Suggested next prompts after Claude and Codex turns. No params /
    /// `{enabled}` → `{enabled}`.
    pub const GET_PREDICTION_SETTINGS: &str = "GetPredictionSettings";
    pub const SET_PREDICTION_SETTINGS: &str = "SetPredictionSettings";
    /// `create_chat` limits (d69). No params / `DelegationSettings` → `{}`.
    pub const GET_DELEGATION_SETTINGS: &str = "GetDelegationSettings";
    pub const SET_DELEGATION_SETTINGS: &str = "SetDelegationSettings";
    pub const GET_ROUTING_SETTINGS: &str = "GetRoutingSettings";
    pub const SET_ROUTING_SETTINGS: &str = "SetRoutingSettings";
    pub const PREVIEW_ROUTES: &str = "PreviewRoutes";
    pub const RESOLVE_LIMIT_OFFER: &str = "ResolveLimitOffer";
    /// Compact a long idle chat before its 1h prompt cache expires. No params /
    /// `CompactionSettings` → `CompactionSettings`.
    pub const GET_COMPACTION_SETTINGS: &str = "GetCompactionSettings";
    pub const SET_COMPACTION_SETTINGS: &str = "SetCompactionSettings";
    pub const GET_REVIEW_SETTINGS: &str = "GetReviewSettings";
    pub const SET_REVIEW_SETTINGS: &str = "SetReviewSettings";
    pub const START_REVIEW: &str = "StartReview";
    /// No params → `SidebarSettings`.
    pub const GET_SIDEBAR_SETTINGS: &str = "GetSidebarSettings";
    /// Settings > Tools opt-outs. No params / `ToolSettings` → `ToolSettingsState`.
    pub const GET_TOOL_SETTINGS: &str = "GetToolSettings";
    pub const SET_TOOL_SETTINGS: &str = "SetToolSettings";
    /// Whether agents' commits on this device credit Zeron
    /// (`{enabled, cloud}`; set with `{enabled}`).
    pub const GET_COMMIT_CREDIT: &str = "GetCommitCredit";
    pub const SET_COMMIT_CREDIT: &str = "SetCommitCredit";
    pub const GET_NATIVE_SUBAGENTS: &str = "GetNativeSubagents";
    pub const SET_NATIVE_SUBAGENTS: &str = "SetNativeSubagents";
    pub const GET_CODE_MODE: &str = "GetCodeMode";
    pub const SET_CODE_MODE: &str = "SetCodeMode";
    pub const GET_ACCOUNT_SWITCH: &str = "GetAccountSwitch";
    pub const SET_ACCOUNT_SWITCH: &str = "SetAccountSwitch";
    pub const GET_ZERON_MCP_ONLY: &str = "GetZeronMcpOnly";
    pub const SET_ZERON_MCP_ONLY: &str = "SetZeronMcpOnly";
    pub const SET_HARNESS_ENABLED: &str = "SetHarnessEnabled";
    pub const LIST_MODELS: &str = "ListModels";
    pub const LIST_SKILLS: &str = "ListSkills";
    pub const LIST_COMMANDS: &str = "ListCommands";
    pub const LIST_HARNESS_TOOLS: &str = "ListHarnessTools";
    pub const READ_CLAUDE_CONFIG: &str = "ReadClaudeConfig";
    pub const RUN_CLAUDE_LOCAL_COMMAND: &str = "RunClaudeLocalCommand";
    pub const WRITE_CHAT_NOTE: &str = "WriteChatNote";
    /// How a harness compacts its own context: `native`, `slash` or `none`.
    pub const HARNESS_COMPACTION: &str = "HarnessCompaction";
    /// Compact a chat's context in place. Returns once the harness is done —
    /// there is no live transcript to watch it through.
    pub const COMPACT_CHAT: &str = "CompactChat";
    pub const REQUEST_COMPACT: &str = "RequestCompact";
    /// Tandem mode: the planner's plan for its executor, and the executor's hand-back.
    pub const TANDEM_HANDOFF: &str = "TandemHandoff";
    pub const TANDEM_RETURN: &str = "TandemReturn";
    /// `{chatId}` -> `{text}`: the compaction reminder for a turn still
    /// running, asked by `zeron hook` after each Claude Code tool call.
    pub const MID_TURN_NUDGE: &str = "MidTurnNudge";
    /// `{chatId}` -> `{text}`: what a Claude Code compaction must keep, asked
    /// by `zeron hook` on PreCompact.
    pub const PRE_COMPACT_NOTE: &str = "PreCompactNote";
    /// `{chatId}` -> `{text}`: what Zeron kept from before a Claude Code
    /// compaction, asked by `zeron hook` on SessionStart after one.
    pub const COMPACTED_NOTE: &str = "CompactedNote";
    /// Tail of a live background process's output: `{chatId, taskId}` →
    /// stream of `{lines, running}`, ending after the task leaves the set.
    pub const WATCH_BACKGROUND_OUTPUT: &str = "WatchBackgroundOutput";
    /// Live output tokens/s of `chatId`'s running harness: `{chatId}` →
    /// stream of `{rate}` (`null` until enough output to measure).
    pub const WATCH_TOKEN_RATE: &str = "WatchTokenRate";
    /// The predicted next message for `chatId`'s composer: `{chatId}` →
    /// stream of `{prediction}` (`null` while there is none).
    pub const WATCH_COMPOSER_PREDICTION: &str = "WatchComposerPrediction";
    /// Create a sidechat of `sourceChatId` under the client-minted `chatId`,
    /// replying with the created `Chat` row. The first prompt is the caller's
    /// to send afterwards, as an ordinary `QueueCommand` Run on `chatId`.
    pub const CREATE_SIDECHAT: &str = "CreateSidechat";
    /// `{sourceChatId, chatId, harness, model?, reasoning?, profileId?}` → `Chat`.
    pub const CONTINUE_IN_NEW_THREAD: &str = "ContinueInNewThread";
    pub const MOVE_CHAT_TARGETS: &str = "MoveChatTargets";
    pub const MOVE_CHAT: &str = "MoveChat";
    pub const REQUEST_MOVE_CHAT: &str = "RequestMoveChat";
    pub const CANCEL_MOVE_CHAT: &str = "CancelMoveChat";
    pub const ADOPT_MOVED_CHAT: &str = "AdoptMovedChat";
    pub const READ_MOVE_BUNDLE: &str = "ReadMoveBundle";
    pub const WORK_OFFER: &str = "WorkOffer";
    pub const RECEIVE_WORK: &str = "ReceiveWork";
    pub const PACK_WORK: &str = "PackWork";
    pub const RELEASE_WORK: &str = "ReleaseWork";
    pub const SEND_WORK: &str = "SendWork";
    pub const FETCH_WORK: &str = "FetchWork";
    /// `{}` → `{sent: [{key, deviceId, device, branch?, back?}]}`: the work
    /// this device sent and has not been given back; `key` is the chat it
    /// was sent for, `back` the branch the last FetchWork wrote.
    pub const SENT_WORK: &str = "SentWork";
    pub const WORK_PROGRESS: &str = "WorkProgress";
    pub const SET_ACCEPT_WORK: &str = "SetAcceptWork";
    pub const DEVICE_PROFILE: &str = "DeviceProfile";
    pub const FORGET_PROJECT: &str = "ForgetProject";
    // Thread tools (peer chats, d25). IPC-only; the caller identity comes from
    // the engine-spawned `zeron mcp --chat` process, never from the agent.
    /// Bind this connection to a chat's live run: `{chatId, runSecret}` → `{}`.
    /// Every later `fromChatId` and `ownerChatId` on the connection must name that
    /// chat; an unbound connection may not send `fromChatId` at all.
    pub const BIND_RUN: &str = "BindRun";
    /// Bind this connection to the hidden chat of a client outside Zeron, made
    /// on first use: `{name, cwd?}` → `{chatId}`. Only a connection that dialed
    /// with the full token and `x-zeron-client` may; it is an agent's from the
    /// handshake on, and speaks for that chat alone.
    pub const BIND_CLIENT: &str = "BindClient";
    /// Open a peer chat in `fromChatId`'s project, stamped `createdByChatId`,
    /// and hand it `prompt` as its first turn. Omitted run settings copy the
    /// creator's. `{fromChatId, prompt, title?, harness?, model?, reasoning?}`
    /// → `{chatId}`.
    pub const CREATE_THREAD: &str = "CreateThread";
    /// Deliver `text` from one thread to another: a turn opens on an idle
    /// target, a working target finishes its own turn first. Self-send and
    /// cross-project sends are refused. `{chatId, fromChatId, text}` → `{id}`.
    pub const SEND_THREAD_MESSAGE: &str = "SendThreadMessage";
    /// Change the threads `chatId`'s agent is woken for when they block on
    /// input. `{chatId, add?, remove?}` → `{watching: [chatId]}`.
    pub const SET_THREAD_WATCHES: &str = "SetThreadWatches";
    pub const SET_TAKEOVER: &str = "SetTakeover";
    pub const MERGE_QUEUE: &str = "MergeQueue";
    /// A project's merge queue as the person's Git page shows it.
    /// `{spaceId}` → the queue, or null when the project has none. With
    /// `seen` (a stamp it gave, or null) it waits for a change:
    /// `{queue, stamp}`.
    pub const GET_MERGE_QUEUE: &str = "GetMergeQueue";
    /// The person's own decisions on the page (approve, send back, undo):
    /// the local person only, never an agent or another device.
    pub const ANSWER_MERGE_QUEUE: &str = "AnswerMergeQueue";
    /// The ids of this device's projects whose merge queue waits for the
    /// person (checks, a merge or a failing check to approve), as it changes:
    /// the rail's dot on Git. Local only.
    pub const WATCH_MERGE_QUEUE_WAITS: &str = "WatchMergeQueueWaits";
    pub const GET_TAKEOVER: &str = "GetTakeover";
    pub const WATCH_TAKEOVER: &str = "WatchTakeover";
    pub const CLOSE_TAKEOVER_TABS: &str = "CloseTakeoverTabs";
    pub const REPORT_TABS: &str = "ReportTabs";
    pub const REPORT_PERSON_TYPING: &str = "ReportPersonTyping";
    // Delegated child tasks (d67-d70), IPC-only like the thread tools.
    /// `DelegateTaskParams` → `TaskView`. Failures read `"<code>: <message>"`.
    pub const DELEGATE_TASK: &str = "DelegateTask";
    /// `{chatId, taskId}` → `TaskView`.
    pub const TASK_STATUS: &str = "TaskStatus";
    /// `{chatId, taskId}` → `{status}`: `cancel_requested` or the final status.
    pub const TASK_CANCEL: &str = "TaskCancel";
    /// `{botId | chat, action: list|read|write|delete, path?, content?}`: a
    /// Bot's memory notes, for a Bot that keeps them. The owner names the
    /// Bot (`botId`); an agent reaches the Bot its own chat belongs to.
    pub const BOT_MEMORY: &str = "BotMemory";
    pub const NOT_A_BOT: &str = "This chat isn't one of a Bot's";
    /// `{botId | chat, action: list|create|pause|resume|redate|close|delete, ...}`:
    /// a Bot's schedules and promises, each opening a new chat of the Bot
    /// when due: `at`, `everyMinutes`, or `time` ("HH:MM", local) on `days`
    /// (mon..sun).
    pub const BOT_SCHEDULE: &str = "BotSchedule";
    /// `{method, params}` → that method's reply: BotMemory or BotSchedule
    /// asked of the device that keeps the Bot's files, by another device.
    pub const BOT_FILES_AT: &str = "BotFilesAt";
    pub const BOT_AWAY: &str = "This Bot's memory and schedules are kept on";
    /// `{botId, toDeviceId}` → `{homeDeviceId}`: the Bot's memory and
    /// schedules move to that device, which then fires its schedules.
    pub const MOVE_BOT: &str = "MoveBot";
    /// `{botId, key, first, notes, schedules?}` → `{adopted}`: a batch of a
    /// moving Bot's notes; the one carrying `schedules` is the last.
    pub const ADOPT_BOT_FILES: &str = "AdoptBotFiles";
    pub const REPORT_PROGRESS: &str = "ReportProgress";
    pub const RESOLVE_REVIEW_FINDINGS: &str = "ResolveReviewFindings";
    pub const HAND_REVIEW_FINDINGS: &str = "HandReviewFindings";
    /// Compact joined transcript count, last role and bounded prose preview. `{chatId}`.
    pub const GET_THREAD_SUMMARY: &str = "GetThreadSummary";
    pub const SEARCH_THREADS: &str = "SearchThreads";
    pub const READ_SUBAGENT_TRANSCRIPT: &str = "ReadSubagentTranscript";
    /// `{chatId, timeoutMs}` → `{caughtUp}`: opens the chat's copy on this
    /// device, starts its sync and waits up to `timeoutMs` (at most 30 s) for
    /// it to hold all the relay has. A chat hosted here is caught up at once.
    pub const CATCH_UP_CHAT: &str = "CatchUpChat";
    /// `{chatIds}` (at most 256) → `{<chatId>: SessionStats}` for the chats
    /// whose document has recorded stats. Opens each existing chat's
    /// document locally, but no sync room; unknown ids are skipped.
    pub const GET_SESSION_STATS: &str = "GetSessionStats";
    /// `{days}` → `UsageSummary`: tokens and API-priced cost from the Claude,
    /// Codex and Grok CLI transcripts; `days: 1` is the past 24 hours by hour.
    pub const GET_USAGE_SUMMARY: &str = "GetUsageSummary";
    /// Move the inter-thread messages waiting on `chatId`'s queue into its
    /// transcript, for an agent that asked for them mid-turn.
    /// `{chatId}` → `{messages: [{id, fromChatId, text}]}`.
    pub const TAKE_THREAD_MESSAGES: &str = "TakeThreadMessages";
    /// Ask the person in `chatId`'s own transcript and wait for the answer,
    /// authenticated by the run secret. `{chatId, runSecret, questions:
    /// [UserInputQuestion]}` → `{answers: [UserInputAnswer]}`; empty when the
    /// turn ended or nobody answered in time.
    pub const ASK_USER: &str = "AskUser";
    /// Ask the person in `chatId`'s transcript for a secret in a private card
    /// and wait, authenticated by the run secret. `{chatId, runSecret, label,
    /// reason, placeholder?, timeoutMs?, clientRequestId?}` → `{status, file?}`.
    pub const REQUEST_SECRET: &str = "RequestSecret";
    /// The person's answer to a secret card: `{chatId, requestId, secret?}`,
    /// no `secret` declining. Served only to connections on this device; the
    /// value goes to an owner-only file and never into the chat.
    pub const ANSWER_SECRET: &str = "AnswerSecret";
    /// The person's answer on a sign-in card. It never carries what they typed. This Mac only.
    pub const ANSWER_SIGN_IN: &str = "AnswerSignIn";
    /// Fork `sourceChatId` after the assistant entry `entryId` into the
    /// client-minted `chatId`, replying with the created `Chat` row.
    pub const FORK_CHAT: &str = "ForkChat";
    /// Rewind `chatId` to before the user entry `entryId`, replying with
    /// `{prompt, removed}`.
    pub const REWIND_CHAT: &str = "RewindChat";
    pub const QUEUE_COMMAND: &str = "QueueCommand";
    pub const WARM_START: &str = "WarmStart";
    pub const WARM_STOP: &str = "WarmStop";
    pub const TAKE_PROJECT_ACTION_SETUP: &str = "TakeProjectActionSetup";
    pub const RELAY_COMMAND: &str = "RelayCommand";
    pub const RETRY_DELIVERY: &str = "RetryDelivery";
    pub const FORK_SIDE_CHAT: &str = "ForkSideChat";
    pub const WATCH_DOC_MESSAGES: &str = "WatchDocMessages";
    pub const FOCUS_CHAT: &str = "FocusChat";
    pub const SET_VIEWPORT_FOCUS: &str = "SetViewportFocus";
    pub const WATCH_QUEUE: &str = "WatchQueue";
    pub const QUEUE_MESSAGE: &str = "QueueMessage";
    pub const UPDATE_QUEUED_MESSAGE: &str = "UpdateQueuedMessage";
    pub const BEGIN_QUEUED_MESSAGE_EDIT: &str = "BeginQueuedMessageEdit";
    pub const RENEW_QUEUED_MESSAGE_EDIT: &str = "RenewQueuedMessageEdit";
    pub const FINISH_QUEUED_MESSAGE_EDIT: &str = "FinishQueuedMessageEdit";
    pub const MOVE_QUEUED_MESSAGE: &str = "MoveQueuedMessage";
    pub const REMOVE_QUEUED_MESSAGE: &str = "RemoveQueuedMessage";
    pub const SEND_QUEUED_MESSAGE_NOW: &str = "SendQueuedMessageNow";
    pub const STEER_QUEUED_MESSAGE_NOW: &str = "SteerQueuedMessageNow";
    pub const PROBE_SYNC: &str = "ProbeSync";
    pub const SYNC_STATUS: &str = "SyncStatus";
    pub const WATCH_CONNECTIVITY: &str = "WatchConnectivity";
    pub const WATCH_TRANSFERS: &str = "WatchTransfers";
    pub const WATCH_HELD_SENDS: &str = "WatchHeldSends";
    pub const WATCH_WAITING_MESSAGES: &str = "WatchWaitingMessages";
    pub const REMOVE_HELD_SEND: &str = "RemoveHeldSend";
    pub const WATCH_CHATS: &str = "WatchChats";
    pub const WATCH_SIDEBAR_PREFERENCES: &str = "WatchSidebarPreferences";
    pub const WATCH_DESKTOP_TABS: &str = "WatchDesktopTabs";
    pub const WATCH_DEVICES: &str = "WatchDevices";
    pub const WATCH_SESSIONS: &str = "WatchSessions";
    pub const WATCH_SPACES: &str = "WatchSpaces";
    pub const WATCH_TASKS: &str = "WatchTasks";
    pub const WATCH_TASK_STEPS: &str = "WatchTaskSteps";
    pub const WATCH_BOTS: &str = "WatchBots";
    /// Entity mutations against the workspace doc (feature-inventory §2 DataRpc).
    /// Params are tagged `{op: createChat|createSpace|renameSpace|setSpaceIcon|
    /// deleteSpace|renameChat|setChatArchived|archiveChats|deleteChat|renameDevice|
    /// removeDevice|markChatSeen, …}`.
    pub const MUTATE: &str = "Mutate";
    pub const LOCAL_DEVICE: &str = "LocalDevice";
    pub const ENGINE_INFO: &str = "EngineInfo";
    pub const DEVICE_STATS: &str = "DeviceStats";
    pub const ENGINE_READY: &str = "EngineReady";
    pub const STOP_ENGINE: &str = "StopEngine";
    pub const GET_BACKGROUND_SETTINGS: &str = "GetBackgroundSettings";
    pub const SET_BACKGROUND_SETTINGS: &str = "SetBackgroundSettings";
    pub const GET_PRIVACY_SETTINGS: &str = "GetPrivacySettings";
    pub const SET_PRIVACY_SETTINGS: &str = "SetPrivacySettings";
    /// A quitting app asks what's still working: `{ keepRunning, working }`.
    pub const QUIT_CHECK: &str = "QuitCheck";
    pub const APP_QUITTING: &str = "AppQuitting";
    pub const QUIESCE_FOR_SLEEP: &str = "QuiesceForSleep";
    pub const AUTH_STATUS: &str = "AuthStatus";
    pub const SIGN_IN: &str = "SignIn";
    pub const SIGN_IN_HEADLESS: &str = "SignInHeadless";
    pub const COMPLETE_SIGN_IN: &str = "CompleteSignIn";
    pub const SIGN_OUT: &str = "SignOut";
    pub const ACCESS_TOKEN: &str = "AccessToken";
    pub const STEP_UP: &str = "StepUp";
    pub const DELETE_ACCOUNT: &str = "DeleteAccount";
    pub const LIST_ORGS: &str = "ListOrgs";
    pub const CREATE_ORG: &str = "CreateOrg";
    pub const SELECT_ORG: &str = "SelectOrg";
    pub const LOCAL_IMPORT_STATUS: &str = "LocalImportStatus";
    pub const IMPORT_LOCAL_WORKSPACE: &str = "ImportLocalWorkspace";
    pub const LIST_REPOS: &str = "ListRepos";
    pub const ADD_REPO: &str = "AddRepo";
    pub const CLONE_REPO: &str = "CloneRepo";
    pub const CREATE_REPO: &str = "CreateRepo";
    pub const LIST_BRANCHES: &str = "ListBranches";
    pub const LIST_REFS: &str = "ListRefs";
    pub const LIST_GIT_HISTORY: &str = "ListGitHistory";
    pub const SEARCH_GIT_HISTORY: &str = "SearchGitHistory";
    pub const RESOLVE_GIT_AVATARS: &str = "ResolveGitAvatars";
    pub const FETCH_ALL: &str = "FetchAll";
    pub const SWITCH_REF: &str = "SwitchRef";
    pub const LIST_FOLDERS: &str = "ListFolders";
    pub const CREATE_FOLDER: &str = "CreateFolder";
    pub const GET_WORKTREE_SETTINGS: &str = "GetWorktreeSettings";
    pub const SET_WORKTREE_SETTINGS: &str = "SetWorktreeSettings";
    pub const LIST_DRIVES: &str = "ListDrives";
    pub const SEARCH_HOME_FOLDERS: &str = "SearchHomeFolders";
    pub const RELEASE_HOME_FOLDER_SEARCH: &str = "ReleaseHomeFolderSearch";
    pub const SEARCH_FILES: &str = "SearchFiles";
    pub const LIST_WORKSPACE_DIRECTORY: &str = "ListWorkspaceDirectory";
    pub const SEARCH_WORKSPACE_FILES: &str = "SearchWorkspaceFiles";
    pub const WARM_WORKSPACE_SEARCH: &str = "WarmWorkspaceSearch";
    pub const SEARCH_WORKSPACE_CONTENT: &str = "SearchWorkspaceContent";
    pub const READ_WORKSPACE_IMAGE: &str = "ReadWorkspaceImage";
    /// `ChatWallpaperRequest` → `ChatWallpaper`: the new-thread artwork and chat
    /// background settings from this device's `ui-settings.json`, for Sync with Mac.
    pub const GET_CHAT_WALLPAPER: &str = "GetChatWallpaper";
    pub const READ_WORKSPACE_FILE: &str = "ReadWorkspaceFile";
    pub const MOVE_WORKSPACE_ENTRY: &str = "MoveWorkspaceEntry";
    pub const DELETE_WORKSPACE_ENTRY: &str = "DeleteWorkspaceEntry";
    pub const CREATE_WORKSPACE_ENTRY: &str = "CreateWorkspaceEntry";
    pub const WRITE_WORKSPACE_FILE: &str = "WriteWorkspaceFile";
    pub const WATCH_WORKSPACE_FILES: &str = "WatchWorkspaceFiles";
    pub const CREATE_WORKTREE: &str = "CreateWorktree";
    pub const DELETE_WORKTREE: &str = "DeleteWorktree";
    pub const LIST_PROJECT_ACTIONS: &str = "ListProjectActions";
    pub const WATCH_PROJECT_ACTIONS: &str = "WatchProjectActions";
    pub const UPSERT_PROJECT_ACTION: &str = "UpsertProjectAction";
    pub const DELETE_PROJECT_ACTION: &str = "DeleteProjectAction";
    pub const RUN_PROJECT_ACTION: &str = "RunProjectAction";
    pub const LIST_AGENT_PROFILES: &str = "ListAgentProfiles";
    pub const UPSERT_AGENT_PROFILE: &str = "UpsertAgentProfile";
    pub const DELETE_AGENT_PROFILE: &str = "DeleteAgentProfile";
    pub const REORDER_AGENT_PROFILES: &str = "ReorderAgentProfiles";
    pub const LIST_PROVIDER_INSTANCES: &str = "ListProviderInstances";
    pub const UPSERT_PROVIDER_INSTANCE: &str = "UpsertProviderInstance";
    pub const DELETE_PROVIDER_INSTANCE: &str = "DeleteProviderInstance";
    /// `ProviderInstancesSnapshot` stream: current set first, then one per write.
    pub const WATCH_PROVIDER_INSTANCES: &str = "WatchProviderInstances";
    pub const LIST_ACP_AUTH_METHODS: &str = "ListAcpAuthMethods";
    pub const SEARCH_ACP_REGISTRY: &str = "SearchAcpRegistry";
    pub const PREPARE_ACP_AGENT: &str = "PrepareAcpAgent";
    pub const GET_SYSTEM_PROMPT: &str = "GetSystemPrompt";
    pub const SET_SYSTEM_PROMPT: &str = "SetSystemPrompt";
    // A chat's background processes (`Session::background_tasks`) live in
    // its host's runtime: `{chatId, taskId}`, relay-forwardable.
    pub const STOP_BACKGROUND_TASK: &str = "StopBackgroundTask";
    pub const READ_BACKGROUND_TASK_OUTPUT: &str = "ReadBackgroundTaskOutput";
    pub const AWAIT_BACKGROUND: &str = "AwaitBackground";
    /// `{chatId, delegated?}` → `{stopped}`: what the chat's agent said it
    /// waits on no longer; with `delegated`, the children it waits on stopped.
    pub const STOP_WAITING: &str = "StopWaiting";
    /// `{chatId}` → `{cleared}`: the person's Clear (or Stop and clear) of
    /// the chat's Claude Code goal. Relay-forwardable, to the chat's host.
    pub const CLEAR_GOAL: &str = "ClearGoal";
    pub const MESSAGE_SUBAGENT: &str = "MessageSubagent";
    /// Delegated work (`zeron_proto::delegation`), kept by the parent's host.
    /// `{chatId, childChatId, messageId, mode?, completionWake?, title?}` →
    /// `DelegatedTask`: the parent `chatId` is about to send its child this
    /// message. An agent's always names its own chat. Local, like
    /// `AWAIT_BACKGROUND`.
    pub const REGISTER_DELEGATED_TASK: &str = "RegisterDelegatedTask";
    pub const NOTE_HANDED: &str = "NoteHanded";
    pub const UPDATE_DELEGATED_TASK: &str = "UpdateDelegatedTask";
    pub const LIST_DELEGATED_TASKS: &str = "ListDelegatedTasks";
    /// Legacy compatibility RPCs for pre-upgrade clients; background delegation is always on.
    pub const GET_ASYNC_DELEGATION: &str = "GetAsyncDelegation";
    pub const SET_ASYNC_DELEGATION: &str = "SetAsyncDelegation";
    pub const READ_TOOL_OUTPUT: &str = "ReadToolOutput";
    pub const OPEN_TERMINAL: &str = "OpenTerminal";
    pub const SUBSCRIBE_TERMINAL: &str = "SubscribeTerminal";
    pub const WRITE_TERMINAL: &str = "WriteTerminal";
    pub const RESIZE_TERMINAL: &str = "ResizeTerminal";
    pub const CLOSE_TERMINAL: &str = "CloseTerminal";
    pub const LIST_TERMINALS: &str = "ListTerminals";
    pub const READ_TERMINAL: &str = "ReadTerminal";
    pub const SEND_TERMINAL_INPUT: &str = "SendTerminalInput";
    pub const SET_TERMINAL_SELECTION: &str = "SetTerminalSelection";
    pub const WATCH_AGENT_TERMINALS: &str = "WatchAgentTerminals";
    // Device hub: refused to relay clients; no reply may carry the hub's origin.
    pub const WATCH_DEVICE_HUB: &str = "WatchDeviceHub";
    pub const CONFIGURE_DEVICE_HUB: &str = "ConfigureDeviceHub";
    pub const LIST_HUB_DEVICES: &str = "ListHubDevices";
    pub const OPEN_HUB_DEVICE: &str = "OpenHubDevice";
    pub const CLOSE_HUB_DEVICE: &str = "CloseHubDevice";
    pub const SHUTDOWN_HUB_DEVICE: &str = "ShutdownHubDevice";
    pub const WATCH_HUB_DEVICE_FRAMES: &str = "WatchHubDeviceFrames";
    pub const SEND_HUB_DEVICE_INPUT: &str = "SendHubDeviceInput";
    pub const SET_HUB_DEVICE_HINGE: &str = "SetHubDeviceHinge";
    pub const HUB_DEVICE_FOLD: &str = "HubDeviceFold";
    pub const GET_HUB_DEVICE_DETAIL: &str = "GetHubDeviceDetail";
    pub const RUN_HUB_DEVICE_ACTION: &str = "RunHubDeviceAction";
    pub const HUB_DEVICE_SCREENSHOT: &str = "HubDeviceScreenshot";
    pub const GET_HUB_DEVICE_AX_TREE: &str = "GetHubDeviceAxTree";
    pub const WATCH_HUB_DEVICE_APP_STATE: &str = "WatchHubDeviceAppState";
    pub const WATCH_HUB_DEVICE_EVENTS: &str = "WatchHubDeviceEvents";
    pub const TEST_DEVICE_HOST: &str = "TestDeviceHost";
    pub const DEVICE_TOOL_LIST: &str = "DeviceToolList";
    pub const DEVICE_TOOL_OPEN: &str = "DeviceToolOpen";
    pub const DEVICE_TOOL_SCREENSHOT: &str = "DeviceToolScreenshot";
    pub const DEVICE_TOOL_CLOSE: &str = "DeviceToolClose";
    /// `html_render`: store an agent's page in its chat (run-secret gated).
    pub const PUBLISH_HTML_RENDER: &str = "PublishHtmlRender";
    pub const CLOSE_PICK_PAGE: &str = "ClosePickPage";
    /// Between the person's devices: a thread's page for another chat to show, and news of one it shows.
    pub const SHARE_PAGE: &str = "SharePage";
    pub const PAGE_NEWS: &str = "PageNews";
    /// `html_preview`: lay a page out in the desktop app and return a
    /// screenshot (run-secret gated, never relay-forwarded).
    pub const HTML_PREVIEW: &str = "HtmlPreview";
    pub const READ_WORKSPACE_PAGE: &str = "ReadWorkspacePage";
    /// The desktop app's stream of pages to preview, and its answers.
    pub const WATCH_HTML_PREVIEW_HOST: &str = "WatchHtmlPreviewHost";
    pub const RESPOND_HTML_PREVIEW: &str = "RespondHtmlPreview";
    /// Whether closing a terminal would end a program running in it.
    pub const TERMINAL_STATUS: &str = "TerminalStatus";
    pub const RUN_COMMAND: &str = "RunCommand";
    pub const READ_COMMAND_OUTPUT: &str = "ReadCommandOutput";
    pub const STOP_COMMAND: &str = "StopCommand";
    pub const LIST_BACKGROUND_COMMANDS: &str = "ListBackgroundCommands";
    pub const WATCH_BACKGROUND_COMMANDS: &str = "WatchBackgroundCommands";
    pub const WATCH_CHECKOUT_DIFFS: &str = "WatchCheckoutDiffs";
    pub const WATCH_WORKSPACE_GIT_STATUS: &str = "WatchWorkspaceGitStatus";
    pub const WATCH_CHECKOUT_CHANGE_REQUEST: &str = "WatchCheckoutChangeRequest";
    pub const GET_GIT_ACTIVITY: &str = "GetGitActivity";
    pub const LIST_LISTENING_SERVICES: &str = "ListListeningServices";
    pub const GET_SYSTEM_STATS: &str = "GetSystemStats";
    pub const GET_TODAY_RUNS: &str = "GetTodayRuns";
    pub const LIST_PLAYBOOKS: &str = "ListPlaybooks";
    pub const CREATE_PLAYBOOK: &str = "CreatePlaybook";
    pub const START_TRIAGE: &str = "StartTriage";
    /// One page of a repository's open pull requests (`filter`, `after`
    /// cursor), with the total count.
    pub const LIST_CHANGE_REQUEST_PAGE: &str = "ListChangeRequestPage";
    pub const GET_CHANGE_REQUEST_REPOSITORY: &str = "GetChangeRequestRepository";
    pub const GET_CHANGE_REQUEST: &str = "GetChangeRequest";
    pub const POST_CHANGE_REQUEST_COMMENT: &str = "PostChangeRequestComment";
    pub const POST_CHANGE_REQUEST_REVIEW_COMMENT: &str = "PostChangeRequestReviewComment";
    pub const REPLY_CHANGE_REQUEST_THREAD: &str = "ReplyChangeRequestThread";
    pub const RESOLVE_CHANGE_REQUEST_THREAD: &str = "ResolveChangeRequestThread";
    pub const GET_CHANGE_REQUEST_DIFF: &str = "GetChangeRequestDiff";
    pub const GET_CHANGE_REQUEST_CONTROLS: &str = "GetChangeRequestControls";
    pub const MERGE_CHANGE_REQUEST: &str = "MergeChangeRequest";
    pub const LIST_CHANGE_REQUEST_LABEL_CANDIDATES: &str = "ListChangeRequestLabelCandidates";
    pub const SET_CHANGE_REQUEST_LABEL: &str = "SetChangeRequestLabel";
    pub const LIST_CHANGE_REQUEST_REVIEWER_CANDIDATES: &str = "ListChangeRequestReviewerCandidates";
    pub const SET_CHANGE_REQUEST_REVIEWER: &str = "SetChangeRequestReviewer";
    pub const SUBMIT_CHANGE_REQUEST_REVIEW: &str = "SubmitChangeRequestReview";
    pub const REPLY_TO_CHANGE_REQUEST_THREAD: &str = "ReplyToChangeRequestThread";
    pub const SET_CHANGE_REQUEST_THREAD_RESOLVED: &str = "SetChangeRequestThreadResolved";
    pub const GET_CHECKOUT_DIFF: &str = "GetCheckoutDiff";
    pub const DISCARD_WORKING_TREE: &str = "DiscardWorkingTree";
    pub const GET_CHECKOUT_FILE_DIFF_TEXT: &str = "GetCheckoutFileDiffText";
    // Source control for one space checkout, addressed by `WorkspaceTarget`.
    pub const GET_WORKING_TREE: &str = "GetWorkingTree";
    pub const GET_WORKING_TREE_FILE_DIFF: &str = "GetWorkingTreeFileDiff";
    pub const RUN_WORKING_TREE_ACTION: &str = "RunWorkingTreeAction";
    pub const SYNC_BRANCH: &str = "SyncBranch";
    pub const GENERATE_COMMIT_MESSAGE: &str = "GenerateCommitMessage";
    pub const DRAFT_INSTRUCTIONS: &str = "DraftInstructions";
    pub const CANCEL_INSTRUCTIONS_DRAFT: &str = "CancelInstructionsDraft";
    pub const CLAUDE_MEMORY: &str = "ClaudeMemory";
    pub const CLAUDE_SETTINGS: &str = "ClaudeSettings";
    // Agent accounts (ControlRpc, relay-forwardable — CLI logins are per-device).
    pub const LIST_AGENT_ACCOUNTS: &str = "ListAgentAccounts";
    pub const ACTIVATE_AGENT_ACCOUNT: &str = "ActivateAgentAccount";
    pub const FORGET_AGENT_ACCOUNT: &str = "ForgetAgentAccount";
    pub const ADD_AGENT_API_KEY: &str = "AddAgentApiKey";
    pub const RENAME_AGENT_ACCOUNT: &str = "RenameAgentAccount";
    pub const START_AGENT_LOGIN: &str = "StartAgentLogin";
    pub const RELAY_AGENT_LOGIN_CALLBACK: &str = "RelayAgentLoginCallback";
    pub const COMPLETE_AGENT_LOGIN: &str = "CompleteAgentLogin";
    pub const POLL_AGENT_LOGIN: &str = "PollAgentLogin";
    pub const CANCEL_AGENT_LOGIN: &str = "CancelAgentLogin";
    pub const CONSUME_CODEX_RESET_CREDIT: &str = "ConsumeCodexResetCredit";
    pub const UPLOAD_CHUNK: &str = "UploadChunk";
    pub const UPLOAD_COMMIT: &str = "UploadCommit";
    pub const READ_ATTACHMENT_CHUNK: &str = "ReadAttachmentChunk";
    pub const READ_CHAT_IMAGE_CHUNK: &str = "ReadChatImageChunk";
    pub const PUBLISH_VISUAL: &str = "PublishVisual";
    pub const PUBLISH_IMAGE: &str = "PublishImage";
    pub const FETCH_TOOL_BLOB: &str = "FetchToolBlob";
    pub const UPDATE_STATUS: &str = "UpdateStatus";
    pub const APPLY_UPDATE: &str = "ApplyUpdate";
    // Computer use (w88). Never relay-forwarded; relay clients are refused every
    // method here except the settings, status, still-frame and audit-history reads.
    /// Register as the desktop host that owns `cua-driver`. First stream wins; a
    /// second is refused. `{bundleId}` → stream of `ComputerHostStreamItem`: first
    /// `registered {hostToken}` then `request`/`cancel` items, or a lone
    /// `refused {retryAfterMs}` before the stream ends.
    pub const WATCH_COMPUTER_HOST_REQUESTS: &str = "WatchComputerHostRequests";
    /// The host's answer to one streamed request; unknown or cancelled ids are
    /// a no-op. `{hostToken, correlationId, result: CuaReply}` → `{}`.
    pub const RESPOND_COMPUTER_HOST_REQUEST: &str = "RespondComputerHostRequest";
    pub const WATCH_ZERON_BROWSER_HOST: &str = "WatchZeronBrowserHost";
    pub const RESPOND_ZERON_BROWSER: &str = "RespondZeronBrowser";
    /// `zeron mcp` relays `notifications/cancelled` for one in-flight action.
    /// `{chatId, runSecret, requestId}` → `{cancelled}`.
    pub const CANCEL_COMPUTER_ACTION: &str = "CancelComputerAction";
    /// Written only by a Settings page on the engine's Mac. `ComputerSettings` → `{}`.
    pub const SET_COMPUTER_SETTINGS: &str = "SetComputerSettings";
    /// No params → `ComputerSettings`.
    pub const GET_COMPUTER_SETTINGS: &str = "GetComputerSettings";
    /// No params → `ComputerHostStatus`; never engages the driver.
    pub const GET_COMPUTER_STATUS: &str = "GetComputerStatus";
    /// The run's `computer_*` tool list for `tools/list`. `{chatId, runSecret}` →
    /// `ComputerCatalog`.
    pub const GET_COMPUTER_CATALOG: &str = "GetComputerCatalog";
    /// One `computer_*` tool call from `zeron mcp`, authenticated by the run
    /// secret. `{chatId, runSecret, tool, arguments, requestId}` → `McpToolResult`.
    pub const COMPUTER_ACTION: &str = "ComputerAction";
    /// Recent Computer mutations, newest first. `ComputerGetAuditHistoryInput`
    /// → `ComputerGetAuditHistoryResult`.
    pub const GET_COMPUTER_AUDIT_HISTORY: &str = "GetComputerAuditHistory";
    /// Latest still frame of a chat's Computer task, for remote viewers. `{chatId}`
    /// → `{frame: ComputerStillFrame | null}`.
    pub const GET_COMPUTER_STILL_FRAME: &str = "GetComputerStillFrame";
    /// Physical Escape from the desktop host. No params → `{stoppedChatIds}`.
    pub const COMPUTER_EMERGENCY_STOP: &str = "ComputerEmergencyStop";
    pub const COMPUTER_REVOKE_DESKTOP: &str = "ComputerRevokeDesktop";
    /// No params → stream of `ComputerEvent`, across desktop host changes.
    pub const WATCH_COMPUTER_EVENTS: &str = "WatchComputerEvents";
    /// What a chat's agent does in the browser or the Mac's apps (`zeron_proto::control`).
    /// `{chatId}` → stream of `{session: ControlSession | null}`, the newest at once.
    pub const WATCH_CONTROL: &str = "WatchControl";
    /// `{chatId, turn}` → `{session}`, of a turn long over too.
    pub const GET_CONTROL_SESSION: &str = "GetControlSession";
    /// `{chatId, turn, seq}` → `{picture: ControlPicture | null}`.
    pub const GET_CONTROL_PICTURE: &str = "GetControlPicture";
    /// Ends the browser and the apps for the rest of the turn; the agent goes on. `{chatId}` → `{}`.
    pub const STOP_CONTROL: &str = "StopControl";
    /// The person takes over or hands back, on the engine's own machine. `{chatId, held}` → `{}`.
    pub const HOLD_CONTROL: &str = "HoldControl";
    /// The desktop app's own sightings: `ReportControlParams` → `{}`.
    pub const REPORT_CONTROL: &str = "ReportControl";
    /// Device-local agent CLI update lifecycle. The stream emits the complete
    /// ordered status list initially and after every transition.
    pub const WATCH_HARNESS_UPDATES: &str = "WatchHarnessUpdates";
    pub const CHECK_HARNESS_UPDATES: &str = "CheckHarnessUpdates";
    pub const APPLY_HARNESS_UPDATE: &str = "ApplyHarnessUpdate";
    pub const CANCEL_HARNESS_UPDATE: &str = "CancelHarnessUpdate";
    pub const DISMISS_HARNESS_UPDATE: &str = "DismissHarnessUpdate";
    pub const SET_HARNESS_UPDATE_POLICY: &str = "SetHarnessUpdatePolicy";
    /// `{harnesses, continueThreads}` → `{interrupted}`: stops the running
    /// turns on those agents, updates them one by one, then continues the
    /// stopped turns when asked.
    pub const UPDATE_HARNESSES: &str = "UpdateHarnesses";
    /// `{continueThreads}` → `{interrupted}`: stops every running turn before
    /// an app restart and, when asked, continues them on the next boot.
    pub const PREPARE_RESTART: &str = "PrepareRestart";
    /// Stream of `LimitResumes`.
    pub const WATCH_LIMIT_RESUMES: &str = "WatchLimitResumes";
    /// `{chatId, auto}` → `{changed}`.
    pub const SET_LIMIT_RESUME: &str = "SetLimitResume";
    /// `{enabled}` → `LimitResumes`.
    pub const SET_AUTO_RESUME_LIMITS: &str = "SetAutoResumeLimits";
    // Cloud (docs/design/cloud-device.md). IPC-only: the engine calls the
    // edge's CloudAccount DO with the user's bearer; never routed by
    // targetDeviceId.
    /// The account: `{}` → `CloudStatus`.
    pub const CLOUD_STATUS: &str = "CloudStatus";
    pub const CLOUD_ENABLE: &str = "CloudEnable";
    pub const CLOUD_DELETE: &str = "CloudDelete";
    pub const CLOUD_SESSIONS: &str = "CloudSessions";
    pub const CLOUD_SET_MACHINE: &str = "CloudSetMachine";
    pub const CLOUD_SET_REACH: &str = "CloudSetReach";
    pub const CLOUD_SESSION_SET_REACH: &str = "CloudSessionSetReach";
    pub const CLOUD_SESSION_WAKE: &str = "CloudSessionWake";
    pub const CLOUD_SESSION_SLEEP: &str = "CloudSessionSleep";
    pub const CLOUD_SESSION_RETRY: &str = "CloudSessionRetry";
    pub const CLOUD_SESSION_DELETE: &str = "CloudSessionDelete";
    pub const CLOUD_USAGE: &str = "CloudUsage";
    pub const BILLING_STATUS: &str = "BillingStatus";
    pub const BILLING_CHECKOUT: &str = "BillingCheckout";
    pub const BILLING_PORTAL: &str = "BillingPortal";
    pub const VAULT_STATUS: &str = "VaultStatus";
    pub const VAULT_CONNECT_CODEX: &str = "VaultConnectCodex";
    pub const VAULT_CONNECT_CLAUDE: &str = "VaultConnectClaude";
    pub const VAULT_PUT_API_KEY: &str = "VaultPutApiKey";
    pub const VAULT_AUTHORIZE: &str = "VaultAuthorize";
    pub const VAULT_DISCONNECT: &str = "VaultDisconnect";
    pub const VAULT_REVOKE_DEVICE: &str = "VaultRevokeDevice";
    pub const GITHUB_CONNECT_START: &str = "GithubConnectStart";
    pub const GITHUB_CONNECT_POLL: &str = "GithubConnectPoll";
    pub const GITHUB_ACCOUNTS: &str = "GithubAccounts";
    pub const GITHUB_ACCOUNT_FORGET: &str = "GithubAccountForget";
    pub const GITHUB_ACCOUNT_ACTIVATE: &str = "GithubAccountActivate";
    pub const LIST_GITHUB_REPOS: &str = "ListGithubRepos";
    pub const LIST_CLOUD_BRANCHES: &str = "ListCloudBranches";

    pub const LIST_PLUGINS: &str = "ListPlugins";
    pub const WATCH_PLUGINS: &str = "WatchPlugins";
    pub const DECIDE_PLUGIN: &str = "DecidePlugin";
    pub const REVIEW_PLUGIN: &str = "ReviewPlugin";
    pub const SET_PLUGIN_OFF: &str = "SetPluginOff";
    pub const REMOVE_PLUGIN: &str = "RemovePlugin";
    pub const NEW_PLUGIN: &str = "NewPlugin";
    pub const SIGN_PLUGIN: &str = "SignPlugin";
    pub const VERIFY_PLUGIN: &str = "VerifyPlugin";
    pub const LIST_PLUGIN_TOOLS: &str = "ListPluginTools";
    pub const WATCH_PLUGIN_TOOLS: &str = "WatchPluginTools";
    pub const CALL_PLUGIN_TOOL: &str = "CallPluginTool";
    pub const SERVE_PLUGIN_TOOLS: &str = "ServePluginTools";
    pub const PLUGIN_TOOL_RESULT: &str = "PluginToolResult";
    pub const PLUGIN_SEND: &str = "PluginSend";
    pub const PLUGIN_DELIVER: &str = "PluginDeliver";
    pub const CALL_PLUGIN_SERVICE: &str = "CallPluginService";
    pub const SERVE_PLUGIN_CALL: &str = "ServePluginCall";
    pub const PLUGIN_AGENTS: &str = "PluginAgents";
    pub const SERVE_PLUGIN_AGENTS: &str = "ServePluginAgents";
    pub const WATCH_PLUGIN_CHANNEL: &str = "WatchPluginChannel";
    pub const PLUGIN_SIGNING_KEY: &str = "PluginSigningKey";
    pub const CHECK_PLUGIN_KEY: &str = "CheckPluginKey";
    pub const LIST_TEMPLATES: &str = "ListTemplates";
    pub const CREATE_TEMPLATE: &str = "CreateTemplate";
    pub const USE_TEMPLATE: &str = "UseTemplate";
    pub const TEMPLATE_STATUS: &str = "TemplateStatus";
    pub const DELETE_TEMPLATE: &str = "DeleteTemplate";
    pub const EXPORT_TEMPLATE: &str = "ExportTemplate";
    pub const IMPORT_TEMPLATE: &str = "ImportTemplate";
    pub const DECIDE_TEMPLATE: &str = "DecideTemplate";
    pub const REVIEW_TEMPLATE: &str = "ReviewTemplate";
    pub const CHECK_TEMPLATE_UPDATES: &str = "CheckTemplateUpdates";
    pub const UPDATE_TEMPLATE: &str = "UpdateTemplate";
    pub const DESCRIBE_APP: &str = "DescribeApp";
    pub const LIST_THEMES: &str = "ListThemes";
    pub const GET_THEME: &str = "GetTheme";
    pub const CREATE_THEME: &str = "CreateTheme";
    pub const UPDATE_THEME: &str = "UpdateTheme";
    pub const DELETE_THEME: &str = "DeleteTheme";
    pub const USE_THEME: &str = "UseTheme";
    pub const WATCH_THEMES: &str = "WatchThemes";
    pub const DESCRIBE_ELEMENTS: &str = "DescribeElements";
    pub const PLUGIN_STATUS: &str = "PluginStatus";
    pub const SET_BUILTIN_PLUGINS: &str = "SetBuiltinPlugins";
    pub const INSTALL_PLUGIN: &str = "InstallPlugin";
    pub const STAGE_PLUGIN_PACKAGE: &str = "StagePluginPackage";
    pub const CHECK_PLUGIN_UPDATES: &str = "CheckPluginUpdates";
    pub const UPDATE_PLUGIN: &str = "UpdatePlugin";
    pub const EXPORT_PLUGIN: &str = "ExportPlugin";
    pub const POST_NOTIFICATION: &str = "PostNotification";

    pub const WATCH_MCP_SERVERS: &str = "WatchMcpServers";
    pub const LIST_MCP_SERVERS: &str = "ListMcpServers";
    pub const UPSERT_MCP_SERVER: &str = "UpsertMcpServer";
    pub const SET_MCP_SERVER_ENABLED: &str = "SetMcpServerEnabled";
    pub const DELETE_MCP_SERVER: &str = "DeleteMcpServer";
    pub const START_MCP_AUTH: &str = "StartMcpAuth";
    pub const REQUEST_MCP_CHANGE: &str = "RequestMcpChange";
    pub const GET_MCP_REQUEST: &str = "GetMcpRequest";
    pub const RESOLVE_MCP_REQUEST: &str = "ResolveMcpRequest";
    pub const POLL_MCP_AUTH: &str = "PollMcpAuth";
    pub const CANCEL_MCP_AUTH: &str = "CancelMcpAuth";
    pub const DISCONNECT_MCP_AUTH: &str = "DisconnectMcpAuth";
    pub const REFRESH_MCP_SERVERS: &str = "RefreshMcpServers";
    pub const RELAY_MCP_AUTH_CALLBACK: &str = "RelayMcpAuthCallback";
    pub const READ_SKILL: &str = "ReadSkill";
    pub const UNINSTALL_SKILL: &str = "UninstallSkill";
}

pub fn local_only(method: &str) -> bool {
    matches!(
        method,
        methods::ACCESS_TOKEN
            | methods::STEP_UP
            | methods::GET_BACKGROUND_SETTINGS
            | methods::SET_BACKGROUND_SETTINGS
            | methods::SET_PRIVACY_SETTINGS
            | methods::SET_ACCEPT_WORK
            | methods::SENT_WORK
            | methods::WORK_PROGRESS
            | methods::FORGET_PROJECT
            | methods::QUIT_CHECK
            | methods::APP_QUITTING
            | methods::DELETE_ACCOUNT
            | methods::REVIEW_TEMPLATE
            | methods::NEW_PLUGIN
            | methods::SIGN_PLUGIN
            | methods::VERIFY_PLUGIN
            | methods::LIST_PLUGIN_TOOLS
            | methods::WATCH_PLUGIN_TOOLS
            | methods::CALL_PLUGIN_TOOL
            | methods::SERVE_PLUGIN_TOOLS
            | methods::PLUGIN_TOOL_RESULT
            | methods::PLUGIN_SEND
            | methods::CALL_PLUGIN_SERVICE
            | methods::PLUGIN_AGENTS
            | methods::WATCH_PLUGIN_CHANNEL
            | methods::PLUGIN_SIGNING_KEY
            | methods::LIST_TEMPLATES
            | methods::CREATE_TEMPLATE
            | methods::USE_TEMPLATE
            | methods::TEMPLATE_STATUS
            | methods::DELETE_TEMPLATE
            | methods::EXPORT_TEMPLATE
            | methods::IMPORT_TEMPLATE
            | methods::DECIDE_TEMPLATE
            | methods::CHECK_TEMPLATE_UPDATES
            | methods::UPDATE_TEMPLATE
            | methods::DESCRIBE_APP
            | methods::DESCRIBE_ELEMENTS
            | methods::LIST_THEMES
            | methods::GET_THEME
            | methods::CREATE_THEME
            | methods::UPDATE_THEME
            | methods::DELETE_THEME
            | methods::USE_THEME
            | methods::WATCH_THEMES
            | methods::SET_BUILTIN_PLUGINS
            | methods::POST_NOTIFICATION
            | methods::EXPORT_PLUGIN
            | methods::CLOUD_SET_REACH
            | methods::CLOUD_SESSION_SET_REACH
            | methods::UPSERT_MCP_SERVER
            | methods::SET_MCP_SERVER_ENABLED
            | methods::DELETE_MCP_SERVER
            | methods::START_MCP_AUTH
            | methods::POLL_MCP_AUTH
            | methods::CANCEL_MCP_AUTH
            | methods::DISCONNECT_MCP_AUTH
            | methods::REQUEST_MCP_CHANGE
            | methods::GET_MCP_REQUEST
            | methods::RESOLVE_MCP_REQUEST
            // Who looks after this device's threads is its person's to say, here.
            | methods::SET_TAKEOVER
            | methods::CLOSE_TAKEOVER_TABS
            // It merges into this device's checkout and runs its project's commands.
            | methods::MERGE_QUEUE
            | methods::GET_MERGE_QUEUE
            | methods::ANSWER_MERGE_QUEUE
            | methods::WATCH_MERGE_QUEUE_WAITS
            | methods::REPORT_TABS
            | methods::REPORT_PERSON_TYPING
    )
}

pub fn peer_refused(method: &str, params: &serde_json::Value) -> bool {
    if local_only(method) {
        return true;
    }
    match method {
        methods::INSTALL_PLUGIN => params.get("path").is_some_and(|path| !path.is_null()),
        _ => false,
    }
}

/// The answer to a request [`peer_refused`] keeps here, the same on every way another device can reach this one.
pub fn refuse_peer(method: &str, params: &serde_json::Value) -> Result<(), RpcError> {
    if !peer_refused(method, params) {
        return Ok(());
    }
    Err(RpcError::Failed(if local_only(method) {
        format!("{method} is only answered over this device's local IPC")
    } else {
        format!("{method}: only this device's own window can do that")
    }))
}

pub fn app_forward_only(method: &str, params: &serde_json::Value) -> bool {
    match method {
        methods::REVIEW_PLUGIN | methods::STAGE_PLUGIN_PACKAGE => true,
        methods::DECIDE_PLUGIN => params.get("allow").is_none_or(|allow| allow != &serde_json::Value::Bool(false)),
        methods::INSTALL_PLUGIN => params.get("upload").is_some_and(|upload| !upload.is_null()),
        _ => false,
    }
}

/// What a device of this person's reaches beyond [`peer_refused`] once its
/// dial proved which device it is, as this device's own window can: its MCP
/// servers and skills. Never a Cloud runner, never forwarded on to another
/// engine. Kept apart from [`local_only`] so upstream's list merges clean.
pub fn proven_device_allowed(method: &str) -> bool {
    matches!(
        method,
        methods::UPSERT_MCP_SERVER
            | methods::SET_MCP_SERVER_ENABLED
            | methods::DELETE_MCP_SERVER
            | methods::START_MCP_AUTH
            | methods::POLL_MCP_AUTH
            | methods::CANCEL_MCP_AUTH
            | methods::DISCONNECT_MCP_AUTH
            | methods::RELAY_MCP_AUTH_CALLBACK
            | methods::UNINSTALL_SKILL
    )
}

/// The refusal of a peer whose dial wasn't stamped with a device: its key
/// isn't registered yet, so its person has to confirm it.
pub const DEVICE_UNPROVEN: &str = "device.unproven";

/// Why the relay refuses a [`proven_device_allowed`] method to `device`, if it does.
pub fn proven_device_refusal(method: &str, device: Option<&str>) -> Option<RpcError> {
    match device.filter(|device| !device.is_empty()) {
        None => Some(RpcError::Capability(DEVICE_UNPROVEN.into())),
        Some(device) if device.starts_with(zeron_proto::CLOUD_DEVICE_PREFIX) => Some(RpcError::Failed(format!(
            "{method}: a Cloud machine can't change this computer's MCP servers or skills"
        ))),
        Some(_) => None,
    }
}

pub fn agent_allowed(method: &str) -> bool {
    matches!(
        method,
        methods::ENGINE_INFO
            | methods::LOCAL_DEVICE
            | methods::WATCH_DEVICES
            | methods::DEVICE_STATS
            | methods::WATCH_SPACES
            | methods::WATCH_CHATS
            | methods::WATCH_SESSIONS
            | methods::WATCH_DOC_MESSAGES
            | methods::LIST_HARNESSES
            | methods::LIST_MODELS
            | methods::LIST_AGENT_ACCOUNTS
            | methods::MUTATE
            | methods::QUEUE_MESSAGE
            | methods::QUEUE_COMMAND
            | methods::PUBLISH_VISUAL
            | methods::PUBLISH_IMAGE
            | methods::AWAIT_BACKGROUND
            | methods::REGISTER_DELEGATED_TASK
            | methods::UPDATE_DELEGATED_TASK
            | methods::NOTE_HANDED
            | methods::LIST_DELEGATED_TASKS
            | methods::RUN_COMMAND
            | methods::READ_COMMAND_OUTPUT
            | methods::STOP_COMMAND
            | methods::LIST_BACKGROUND_COMMANDS
            | methods::LIST_PLUGINS
            | methods::PLUGIN_STATUS
            | methods::NEW_PLUGIN
            | methods::INSTALL_PLUGIN
            | methods::CHECK_PLUGIN_UPDATES
            | methods::EXPORT_PLUGIN
            | methods::LIST_PLUGIN_TOOLS
            | methods::WATCH_PLUGIN_TOOLS
            | methods::CALL_PLUGIN_TOOL
            | methods::DESCRIBE_ELEMENTS
            | methods::LIST_TEMPLATES
            | methods::DESCRIBE_APP
            | methods::CREATE_TEMPLATE
            | methods::USE_TEMPLATE
            | methods::TEMPLATE_STATUS
            | methods::DELETE_TEMPLATE
            | methods::EXPORT_TEMPLATE
            | methods::IMPORT_TEMPLATE
            | methods::LIST_MCP_SERVERS
            | methods::REQUEST_MCP_CHANGE
            | methods::GET_MCP_REQUEST
            | methods::LIST_THEMES
            | methods::GET_THEME
            | methods::CREATE_THEME
            | methods::UPDATE_THEME
            | methods::DELETE_THEME
            | methods::USE_THEME
    )
}

/// What the fork's thread tools reach beyond [`agent_allowed`], kept apart so
/// upstream's list merges clean. The engine's agent gate still decides each
/// call (`crates/engine/src/rpc/agent_gate.rs`): terminals and the computer
/// only for a full-access chat, every tool behind its Settings switch.
pub fn fork_agent_allowed(method: &str) -> bool {
    matches!(
        method,
        methods::ASK_USER
            | methods::BIND_RUN
            | methods::CANCEL_COMPUTER_ACTION
            | methods::CATCH_UP_CHAT
            | methods::CLOSE_TAKEOVER_TABS
            | methods::COMPUTER_ACTION
            | methods::CONSULT_ADVISOR
            | methods::CREATE_THREAD
            | methods::DELEGATE_TASK
            | methods::DELETE_AGENT_PROFILE
            | methods::DELETE_PROJECT_ACTION
            | methods::DEVICE_PROFILE
            | methods::DEVICE_TOOL_CLOSE
            | methods::DEVICE_TOOL_LIST
            | methods::DEVICE_TOOL_OPEN
            | methods::DEVICE_TOOL_SCREENSHOT
            | methods::FETCH_WORK
            | methods::GET_COMPUTER_CATALOG
            | methods::GET_DELEGATION_SETTINGS
            | methods::GET_SIDEBAR_SETTINGS
            | methods::GET_TAKEOVER
            | methods::GET_THREAD_SUMMARY
            | methods::GET_TOOL_SETTINGS
            | methods::HTML_PREVIEW
            | methods::LIST_AGENT_PROFILES
            | methods::LIST_PROJECT_ACTIONS
            | methods::LIST_TERMINALS
            | methods::MERGE_QUEUE
            | methods::MID_TURN_NUDGE
            | methods::PRE_COMPACT_NOTE
            | methods::COMPACTED_NOTE
            | methods::OPEN_TERMINAL
            | methods::PREVIEW_ROUTES
            | methods::PUBLISH_HTML_RENDER
            | methods::READ_TERMINAL
            | methods::READ_SUBAGENT_TRANSCRIPT
            | methods::READ_TOOL_OUTPUT
            | methods::READ_WORKSPACE_PAGE
            | methods::REPORT_PROGRESS
            | methods::REQUEST_COMPACT
            | methods::REQUEST_MOVE_CHAT
            | methods::REQUEST_SECRET
            | methods::RESOLVE_REVIEW_FINDINGS
            | methods::SEARCH_THREADS
            | methods::SEND_TERMINAL_INPUT
            | methods::SEND_THREAD_MESSAGE
            | methods::SEND_WORK
            | methods::SET_TAKEOVER
            | methods::SET_THREAD_WATCHES
            | methods::START_REVIEW
            | methods::TAKE_THREAD_MESSAGES
            | methods::TANDEM_HANDOFF
            | methods::TANDEM_RETURN
            | methods::TASK_CANCEL
            | methods::TASK_STATUS
            | methods::UPSERT_AGENT_PROFILE
            | methods::UPSERT_PROJECT_ACTION
            | methods::WATCH_QUEUE
            | methods::WATCH_SIDEBAR_PREFERENCES
            | methods::WATCH_TASKS
            | methods::WATCH_TASK_STEPS
    )
}

pub use zeron_proto::capability_errors;

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("unknown method: {0}")]
    UnknownMethod(String),
    #[error("bad params: {0}")]
    BadParams(String),
    #[error("capability error: {0}")]
    Capability(String),
    #[error("{0}")]
    Failed(String),
    #[error("transport: {0}")]
    Transport(String),
    #[error("connection closed")]
    Closed,
}

/// Nobody waits for that request's answer any more. Its handler goes on, unlike after a `cancel`: it may be
/// half way through a commit.
#[derive(Serialize, Deserialize)]
pub(crate) struct Unwanted {
    pub id: u64,
    pub unwanted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientFrame {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub params: serde_json::Value,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancel: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServerFrame {
    pub id: u64,
    #[serde(
        default,
        deserialize_with = "present_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub ok: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

fn present_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    serde_json::Value::deserialize(deserializer).map(Some)
}

pub enum RpcReply {
    Value(serde_json::Value),
    Stream(BoxStream<'static, serde_json::Value>),
}

impl RpcReply {
    pub fn value<T: Serialize>(value: &T) -> Result<Self, RpcError> {
        serde_json::to_value(value)
            .map(RpcReply::Value)
            .map_err(|e| RpcError::Failed(format!("serialize response: {e}")))
    }
}

#[async_trait]
pub trait RpcService: Send + Sync + 'static {
    async fn handle(&self, method: &str, params: serde_json::Value) -> Result<RpcReply, RpcError>;

    /// A service that binds state to one connection (the caller a `BindRun` proved) serves it here.
    fn connection(&self) -> Option<Arc<dyn RpcService>> {
        None
    }
}

pub fn parse_params<T: serde::de::DeserializeOwned>(
    params: serde_json::Value,
) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::BadParams(e.to_string()))
}

pub fn memory_client(service: Arc<dyn RpcService>) -> RpcClient {
    let (client_out, server_in) = tokio::sync::mpsc::channel::<String>(256);
    let (server_out, client_in) = tokio::sync::mpsc::channel::<String>(256);
    tokio::spawn(serve_connection(service, server_out, server_in));
    RpcClient::new(client_out, client_in)
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;
    use std::sync::Mutex;

    struct TestService;

    struct CancelAwareService {
        dropped: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    }

    struct DropSignal(Option<tokio::sync::oneshot::Sender<()>>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            if let Some(dropped) = self.0.take() {
                let _ = dropped.send(());
            }
        }
    }

    #[async_trait]
    impl RpcService for CancelAwareService {
        async fn handle(
            &self,
            method: &str,
            _params: serde_json::Value,
        ) -> Result<RpcReply, RpcError> {
            if !matches!(
                method,
                methods::WATCH_CHECKOUT_CHANGE_REQUEST | methods::WATCH_HARNESS_UPDATES | "Silent"
            ) {
                return Err(RpcError::UnknownMethod(method.into()));
            }
            let guard = DropSignal(self.dropped.lock().unwrap().take());
            let stream = futures::stream::unfold(guard, |guard| async move {
                let item = std::future::pending::<Option<(serde_json::Value, DropSignal)>>().await;
                drop(guard);
                item
            });
            if method == methods::WATCH_HARNESS_UPDATES {
                return Ok(RpcReply::Stream(
                    futures::stream::once(async { serde_json::json!([]) })
                        .chain(stream)
                        .boxed(),
                ));
            }
            Ok(RpcReply::Stream(stream.boxed()))
        }
    }

    #[async_trait]
    impl RpcService for TestService {
        async fn handle(
            &self,
            method: &str,
            params: serde_json::Value,
        ) -> Result<RpcReply, RpcError> {
            match method {
                "Echo" => Ok(RpcReply::Value(params)),
                "Count" => {
                    let n = params.get("n").and_then(|v| v.as_u64()).unwrap_or(0);
                    Ok(RpcReply::Stream(
                        futures::stream::iter((0..n).map(|i| serde_json::json!(i))).boxed(),
                    ))
                }
                "Never" => Ok(RpcReply::Stream(futures::stream::pending().boxed())),
                "Boom" => Err(RpcError::Failed("boom".into())),
                "Capability" => Err(RpcError::Capability(
                    capability_errors::PULL_REQUESTS_AUTHENTICATION.into(),
                )),
                other => Err(RpcError::UnknownMethod(other.into())),
            }
        }
    }

    #[test]
    fn what_a_cloud_chat_reaches_is_set_by_this_devices_app_alone() {
        for method in [methods::CLOUD_SET_REACH, methods::CLOUD_SESSION_SET_REACH] {
            assert!(local_only(method), "{method}");
            assert!(peer_refused(method, &serde_json::Value::Null), "{method}");
            assert!(!agent_allowed(method), "{method}");
        }
    }

    #[test]
    fn managed_mcp_server_mutations_and_auth_are_local_only_and_never_agent_allowed() {
        for method in [
            methods::UPSERT_MCP_SERVER,
            methods::SET_MCP_SERVER_ENABLED,
            methods::DELETE_MCP_SERVER,
            methods::START_MCP_AUTH,
            methods::POLL_MCP_AUTH,
            methods::CANCEL_MCP_AUTH,
            methods::DISCONNECT_MCP_AUTH,
        ] {
            assert!(local_only(method), "{method}");
            assert!(peer_refused(method, &serde_json::Value::Null), "{method}");
            assert!(!agent_allowed(method), "{method}");
            assert!(proven_device_allowed(method), "{method}");
        }
        for method in [methods::RELAY_MCP_AUTH_CALLBACK, methods::UNINSTALL_SKILL] {
            assert!(proven_device_allowed(method), "{method}");
            assert!(!agent_allowed(method) && !fork_agent_allowed(method), "{method}");
        }
        assert!(!proven_device_allowed(methods::READ_SKILL) && !peer_refused(methods::READ_SKILL, &serde_json::Value::Null));
        assert!(!agent_allowed(methods::READ_SKILL) && !fork_agent_allowed(methods::READ_SKILL));
        for method in [
            methods::REQUEST_MCP_CHANGE,
            methods::GET_MCP_REQUEST,
            methods::RESOLVE_MCP_REQUEST,
            methods::LIST_MCP_SERVERS,
        ] {
            assert!(!proven_device_allowed(method), "{method}");
        }
        assert!(matches!(
            proven_device_refusal(methods::UPSERT_MCP_SERVER, None),
            Some(RpcError::Capability(code)) if code == DEVICE_UNPROVEN
        ));
        assert!(matches!(proven_device_refusal(methods::UPSERT_MCP_SERVER, Some("")), Some(RpcError::Capability(_))));
        assert!(matches!(proven_device_refusal(methods::UPSERT_MCP_SERVER, Some("cloud-abc")), Some(RpcError::Failed(_))));
        assert!(proven_device_refusal(methods::UPSERT_MCP_SERVER, Some("ios-1")).is_none());
        for method in [methods::WATCH_MCP_SERVERS, methods::REFRESH_MCP_SERVERS] {
            assert!(!local_only(method), "{method}");
            assert!(!agent_allowed(method), "{method}");
        }
        assert!(!local_only(methods::LIST_MCP_SERVERS));
        assert!(agent_allowed(methods::LIST_MCP_SERVERS));
        for method in [methods::REQUEST_MCP_CHANGE, methods::GET_MCP_REQUEST] {
            assert!(local_only(method), "{method}");
            assert!(agent_allowed(method), "{method}");
        }
        assert!(local_only(methods::RESOLVE_MCP_REQUEST));
        assert!(peer_refused(methods::RESOLVE_MCP_REQUEST, &serde_json::Value::Null));
        assert!(!agent_allowed(methods::RESOLVE_MCP_REQUEST));
    }

    #[test]
    fn plugin_methods_are_local_only_but_managing_delivering_and_serving() {
        for method in [
            methods::NEW_PLUGIN,
            methods::SIGN_PLUGIN,
            methods::VERIFY_PLUGIN,
            methods::LIST_PLUGIN_TOOLS,
            methods::WATCH_PLUGIN_TOOLS,
            methods::CALL_PLUGIN_TOOL,
            methods::SERVE_PLUGIN_TOOLS,
            methods::PLUGIN_TOOL_RESULT,
            methods::PLUGIN_SEND,
            methods::CALL_PLUGIN_SERVICE,
            methods::WATCH_PLUGIN_CHANNEL,
            methods::PLUGIN_SIGNING_KEY,
            methods::LIST_TEMPLATES,
            methods::CREATE_TEMPLATE,
            methods::USE_TEMPLATE,
            methods::TEMPLATE_STATUS,
            methods::DELETE_TEMPLATE,
            methods::EXPORT_TEMPLATE,
            methods::IMPORT_TEMPLATE,
            methods::DECIDE_TEMPLATE,
            methods::CHECK_TEMPLATE_UPDATES,
            methods::UPDATE_TEMPLATE,
            methods::DESCRIBE_APP,
            methods::LIST_THEMES,
            methods::GET_THEME,
            methods::CREATE_THEME,
            methods::UPDATE_THEME,
            methods::DELETE_THEME,
            methods::USE_THEME,
            methods::WATCH_THEMES,
        ] {
            assert!(local_only(method), "{method}");
        }
        assert!(!local_only(methods::PLUGIN_DELIVER));
        assert!(!local_only(methods::SERVE_PLUGIN_CALL));
        assert!(local_only(methods::PLUGIN_AGENTS));
        assert!(!local_only(methods::SERVE_PLUGIN_AGENTS));
        assert!(!agent_allowed(methods::PLUGIN_AGENTS) && !agent_allowed(methods::SERVE_PLUGIN_AGENTS));
        for method in [
            methods::LIST_PLUGINS,
            methods::WATCH_PLUGINS,
            methods::DECIDE_PLUGIN,
            methods::SET_PLUGIN_OFF,
            methods::REMOVE_PLUGIN,
            methods::INSTALL_PLUGIN,
            methods::STAGE_PLUGIN_PACKAGE,
            methods::REVIEW_PLUGIN,
            methods::CHECK_PLUGIN_UPDATES,
            methods::UPDATE_PLUGIN,
            methods::PLUGIN_STATUS,
        ] {
            assert!(!local_only(method), "{method}");
        }
    }

    #[tokio::test]
    async fn memory_call_stream_and_error() {
        let client = memory_client(Arc::new(TestService));

        let echoed = client
            .call("Echo", serde_json::json!({"x": 1}))
            .await
            .unwrap();
        assert_eq!(echoed, serde_json::json!({"x": 1}));

        let mut items = client
            .subscribe("Count", serde_json::json!({"n": 3}))
            .await
            .unwrap();
        let mut seen = Vec::new();
        while let Some(v) = items.recv().await {
            seen.push(v);
        }
        assert_eq!(
            seen,
            vec![
                serde_json::json!(0),
                serde_json::json!(1),
                serde_json::json!(2)
            ]
        );

        let err = client
            .call("Boom", serde_json::Value::Null)
            .await
            .unwrap_err();
        assert!(matches!(err, RpcError::Failed(m) if m == "boom"));

        let err = client
            .call("Capability", serde_json::Value::Null)
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            RpcError::Capability(code)
                if code == capability_errors::PULL_REQUESTS_AUTHENTICATION
        ));
    }

    #[tokio::test]
    async fn checked_stream_acknowledges_support_and_preserves_unknown_method() {
        let client = memory_client(Arc::new(TestService));

        let mut items = client
            .subscribe_checked("Count", serde_json::json!({"n": 1}))
            .await
            .unwrap();
        assert_eq!(items.recv().await, Some(serde_json::json!(0)));
        assert_eq!(items.recv().await, None);

        let error = match client
            .subscribe_checked("FutureStream", serde_json::Value::Null)
            .await
        {
            Ok(_) => panic!("old service must reject unknown stream"),
            Err(error) => error,
        };
        assert!(matches!(error, RpcError::UnknownMethod(method) if method == "FutureStream"));
    }

    #[tokio::test]
    async fn dropping_checked_subscription_cancels_pending_server_stream() {
        let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
        let client = memory_client(Arc::new(CancelAwareService {
            dropped: Mutex::new(Some(dropped_tx)),
        }));
        let stream = client
            .subscribe_checked(
                methods::WATCH_CHECKOUT_CHANGE_REQUEST,
                serde_json::Value::Null,
            )
            .await
            .unwrap();

        drop(stream);

        tokio::time::timeout(std::time::Duration::from_secs(1), dropped_rx)
            .await
            .expect("server stream cancelled")
            .expect("drop signal");
    }

    #[tokio::test]
    async fn scoped_subscription_returns_before_first_item_and_cancels_silence() {
        let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
        let service = Arc::new(CancelAwareService {
            dropped: Mutex::new(Some(dropped_tx)),
        });
        let client = memory_client(service.clone());
        let stream = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            client.subscribe_scoped("Silent", serde_json::Value::Null),
        )
        .await
        .unwrap()
        .unwrap();
        while service.dropped.lock().unwrap().is_some() {
            tokio::task::yield_now().await;
        }
        drop(stream);
        tokio::time::timeout(std::time::Duration::from_secs(1), dropped_rx)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn dropping_one_device_update_watch_preserves_the_other() {
        let (first_tx, first_rx) = tokio::sync::oneshot::channel();
        let (second_tx, mut second_rx) = tokio::sync::oneshot::channel();
        let first = memory_client(Arc::new(CancelAwareService {
            dropped: Mutex::new(Some(first_tx)),
        }));
        let second = memory_client(Arc::new(CancelAwareService {
            dropped: Mutex::new(Some(second_tx)),
        }));
        let first_watch = first
            .subscribe_checked(methods::WATCH_HARNESS_UPDATES, serde_json::Value::Null)
            .await
            .unwrap();
        let second_watch = second
            .subscribe_checked(methods::WATCH_HARNESS_UPDATES, serde_json::Value::Null)
            .await
            .unwrap();

        drop(first_watch);
        tokio::time::timeout(std::time::Duration::from_secs(1), first_rx)
            .await
            .expect("first device's quiet stream cancelled")
            .expect("first drop signal");
        assert!(matches!(
            second_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));

        drop(second_watch);
        tokio::time::timeout(std::time::Duration::from_secs(1), second_rx)
            .await
            .expect("second device's quiet stream cancelled")
            .expect("second drop signal");
    }

    #[tokio::test]
    async fn unary_null_reply_resolves_the_call() {
        let client = memory_client(Arc::new(TestService));
        let reply = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            client.call("Echo", serde_json::Value::Null),
        )
        .await
        .expect("a null reply is a reply")
        .unwrap();
        assert_eq!(reply, serde_json::Value::Null);
        let frame: ServerFrame = serde_json::from_str(r#"{"id":1,"ok":null}"#).unwrap();
        assert_eq!(frame.ok, Some(serde_json::Value::Null));
        let frame: ServerFrame = serde_json::from_str(r#"{"id":1,"done":true}"#).unwrap();
        assert_eq!(frame.ok, None);
    }

    async fn serve_test(token: &str) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve_ws_listener(
            listener,
            Arc::new(TestService),
            token.to_string(),
        ));
        port
    }

    #[tokio::test]
    async fn websocket_round_trip() {
        let token = ipc_auth::generate_token().unwrap();
        let port = serve_test(&token).await;

        let client = connect_ws(&format!("ws://127.0.0.1:{port}"), Some(&token))
            .await
            .unwrap();
        let echoed = client
            .call("Echo", serde_json::json!("hello"))
            .await
            .unwrap();
        assert_eq!(echoed, serde_json::json!("hello"));

        let mut items = client
            .subscribe("Count", serde_json::json!({"n": 2}))
            .await
            .unwrap();
        assert_eq!(items.recv().await, Some(serde_json::json!(0)));
        assert_eq!(items.recv().await, Some(serde_json::json!(1)));
        assert_eq!(items.recv().await, None);
    }

    #[tokio::test]
    async fn websocket_carries_messages_past_the_default_frame_cap() {
        let token = ipc_auth::generate_token().unwrap();
        let port = serve_test(&token).await;
        let big = "é".repeat(9_500_000);

        let client = connect_ws(&format!("ws://127.0.0.1:{port}"), Some(&token))
            .await
            .unwrap();
        let echoed = client.call("Echo", serde_json::json!(big)).await.unwrap();
        assert_eq!(echoed.as_str().map(str::len), Some(big.len()));
        assert_eq!(client.close_reason(), None);

        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
        let mut req = format!("ws://127.0.0.1:{port}")
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("authorization", format!("Bearer {token}").parse().unwrap());
        let (mut legacy, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        let request = serde_json::to_string(&ClientFrame {
            id: 1,
            method: Some("Echo".into()),
            params: serde_json::json!(big),
            cancel: false,
        })
        .unwrap();
        assert!(request.len() > 16 << 20);
        legacy.send(Message::Text(request)).await.unwrap();
        let reply = loop {
            match legacy.next().await.unwrap().unwrap() {
                Message::Text(text) => break text,
                _ => continue,
            }
        };
        let frame: ServerFrame = serde_json::from_str(&reply).unwrap();
        assert_eq!(
            frame.ok.and_then(|v| v.as_str().map(str::len)),
            Some(big.len())
        );
    }

    async fn handshake_status(port: u16, headers: &[(&str, &str)]) -> Option<u16> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut req = format!("ws://127.0.0.1:{port}")
            .into_client_request()
            .unwrap();
        for (name, value) in headers {
            req.headers_mut().insert(
                tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(name.as_bytes())
                    .unwrap(),
                value.parse().unwrap(),
            );
        }
        match tokio_tungstenite::connect_async(req).await {
            Ok(_) => None,
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
                Some(response.status().as_u16())
            }
            Err(other) => panic!("unexpected handshake failure: {other}"),
        }
    }

    #[tokio::test]
    async fn handshake_with_origin_header_is_rejected() {
        let token = ipc_auth::generate_token().unwrap();
        let port = serve_test(&token).await;
        let bearer = format!("Bearer {token}");

        assert_eq!(
            handshake_status(
                port,
                &[
                    ("origin", "https://evil.example"),
                    ("authorization", &bearer)
                ]
            )
            .await,
            Some(403),
            "handshake carrying an Origin header must be rejected"
        );

        let client = connect_ws(&format!("ws://127.0.0.1:{port}"), Some(&token))
            .await
            .unwrap();
        let echoed = client.call("Echo", serde_json::json!("ok")).await.unwrap();
        assert_eq!(echoed, serde_json::json!("ok"));
    }

    struct WhoAsked;
    #[async_trait]
    impl RpcService for WhoAsked {
        async fn handle(&self, _method: &str, _params: serde_json::Value) -> Result<RpcReply, RpcError> {
            Ok(RpcReply::Value(serde_json::json!(format!("{:?}", crate::caller()))))
        }
    }

    #[tokio::test]
    async fn the_agent_token_refuses_everything_that_grants_power() {
        let tokens = ipc_auth::IpcTokens::generate().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve_ws_listener_scoped(listener, Arc::new(WhoAsked), tokens.clone()));
        let url = format!("ws://127.0.0.1:{port}");

        let agent = connect_ws(&url, Some(&tokens.agent)).await.unwrap();
        for method in [
            methods::DECIDE_PLUGIN,
            methods::REVIEW_PLUGIN,
            methods::STAGE_PLUGIN_PACKAGE,
            methods::SIGN_PLUGIN,
            methods::PLUGIN_SIGNING_KEY,
            methods::DECIDE_TEMPLATE,
            methods::REVIEW_TEMPLATE,
            methods::UPDATE_PLUGIN,
            methods::UPDATE_TEMPLATE,
            methods::APPLY_UPDATE,
            methods::ACCESS_TOKEN,
            methods::STEP_UP,
            methods::DELETE_ACCOUNT,
            methods::SIGN_IN,
            methods::COMPLETE_SIGN_IN,
            methods::SIGN_OUT,
            methods::SET_PLUGIN_OFF,
            methods::REMOVE_PLUGIN,
            methods::SET_BUILTIN_PLUGINS,
            methods::WRITE_TERMINAL,
            methods::WRITE_WORKSPACE_FILE,
            methods::WATCH_THEMES,
        ] {
            assert!(!agent_allowed(method), "{method}");
            match agent.call(method, serde_json::json!({})).await {
                Err(RpcError::Failed(message)) => assert!(message.contains("isn't open to agents"), "{method}: {message}"),
                other => panic!("an agent reached {method}: {other:?}"),
            }
        }
        let asked = agent.call(methods::LIST_PLUGINS, serde_json::json!({})).await.unwrap();
        assert!(asked.as_str().unwrap().starts_with("Agent"), "{asked}");
        let asked = agent.call(methods::EXPORT_PLUGIN, serde_json::json!({})).await.unwrap();
        assert!(asked.as_str().unwrap().starts_with("Agent"), "{asked}");
        let asked = agent
            .call(methods::RUN_COMMAND, serde_json::json!({}))
            .await
            .unwrap();
        assert!(asked.as_str().unwrap().starts_with("Agent"), "{asked}");
        let asked = agent
            .call(methods::READ_TOOL_OUTPUT, serde_json::json!({}))
            .await
            .unwrap();
        assert!(asked.as_str().unwrap().starts_with("Agent"), "{asked}");
        // The theme tools' methods, exactly: data only.
        for method in [methods::LIST_THEMES, methods::GET_THEME, methods::CREATE_THEME, methods::UPDATE_THEME, methods::DELETE_THEME, methods::USE_THEME] {
            assert!(agent_allowed(method), "{method}");
            let asked = agent.call(method, serde_json::json!({})).await.unwrap();
            assert!(asked.as_str().unwrap().starts_with("Agent"), "{method}: {asked}");
        }

        let app = connect_ws(&url, Some(&tokens.full)).await.unwrap();
        for method in [methods::DECIDE_PLUGIN, methods::ACCESS_TOKEN] {
            let asked = app.call(method, serde_json::json!({})).await.unwrap();
            assert_eq!(asked, serde_json::json!("Local"), "{method}");
        }
    }

    #[test]
    fn peers_may_review_allow_and_install_but_not_sign_or_name_a_path() {
        let hash = "ab".repeat(32);
        assert!(!peer_refused(methods::DECIDE_PLUGIN, &serde_json::json!({"id": "x", "allow": true, "hash": hash, "review": "r"})));
        assert!(!peer_refused(methods::DECIDE_PLUGIN, &serde_json::json!({"id": "x", "allow": false})));
        assert!(!peer_refused(methods::REVIEW_PLUGIN, &serde_json::json!({"id": "x", "hash": hash})));
        assert!(!peer_refused(methods::STAGE_PLUGIN_PACKAGE, &serde_json::json!({"data": ""})));
        assert!(!peer_refused(methods::INSTALL_PLUGIN, &serde_json::json!({"upload": "u"})));
        assert!(peer_refused(methods::INSTALL_PLUGIN, &serde_json::json!({"path": "/x"})));
        assert!(!peer_refused(methods::INSTALL_PLUGIN, &serde_json::json!({"url": "https://x", "path": null})));
        assert!(peer_refused(methods::REVIEW_TEMPLATE, &serde_json::json!({})));
        assert!(peer_refused(methods::SIGN_PLUGIN, &serde_json::json!({})));
        assert!(peer_refused(methods::DELETE_ACCOUNT, &serde_json::json!({})));
    }

    #[test]
    fn approvals_and_files_go_to_another_device_only_from_the_app() {
        for (method, params) in [
            (methods::REVIEW_PLUGIN, serde_json::json!({})),
            (methods::STAGE_PLUGIN_PACKAGE, serde_json::json!({})),
            (methods::DECIDE_PLUGIN, serde_json::json!({"allow": true})),
            (methods::DECIDE_PLUGIN, serde_json::json!({"allow": "yes"})),
            (methods::INSTALL_PLUGIN, serde_json::json!({"upload": "u"})),
        ] {
            assert!(app_forward_only(method, &params), "{method} {params}");
            assert!(!agent_allowed(method) || method == methods::INSTALL_PLUGIN, "{method}");
        }
        assert!(!app_forward_only(methods::DECIDE_PLUGIN, &serde_json::json!({"allow": false})));
        assert!(!app_forward_only(methods::INSTALL_PLUGIN, &serde_json::json!({"url": "https://x"})));
        assert!(!app_forward_only(methods::LIST_PLUGINS, &serde_json::json!({})));
    }

    #[tokio::test]
    async fn handshake_requires_the_engine_bearer() {
        let token = ipc_auth::generate_token().unwrap();
        let port = serve_test(&token).await;

        assert_eq!(handshake_status(port, &[]).await, Some(401));
        let wrong = format!("Bearer {}", ipc_auth::generate_token().unwrap());
        assert_eq!(
            handshake_status(port, &[("authorization", &wrong)]).await,
            Some(401)
        );
        assert_eq!(
            handshake_status(port, &[("authorization", &token)]).await,
            Some(401),
            "the Bearer scheme is required"
        );
        let url = format!("ws://127.0.0.1:{port}");
        assert!(connect_ws(&url, None).await.is_err());
        let error = match connect_ws(&url, Some("not-the-token")).await {
            Ok(_) => panic!("a wrong token must not be served"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("401"), "{error}");

        let right = format!("Bearer {token}");
        assert_eq!(
            handshake_status(port, &[("authorization", &right)]).await,
            None
        );
        let client = connect_ws(&url, Some(&token)).await.unwrap();
        assert_eq!(
            client.call("Echo", serde_json::json!(7)).await.unwrap(),
            serde_json::json!(7)
        );
    }

    #[tokio::test]
    async fn connect_ipc_reads_the_published_token_at_dial_time() {
        let dir = tempfile::tempdir().unwrap();
        let first = ipc_auth::issue_token(dir.path()).unwrap();
        let first_port = serve_test(&first).await;
        let client = connect_ipc(first_port, Some(dir.path())).await.unwrap();
        assert_eq!(
            client.call("Echo", serde_json::json!(1)).await.unwrap(),
            serde_json::json!(1)
        );

        let second = ipc_auth::issue_token(dir.path()).unwrap();
        let second_port = serve_test(&second).await;
        let client = connect_ipc(second_port, Some(dir.path())).await.unwrap();
        assert_eq!(
            client.call("Echo", serde_json::json!(2)).await.unwrap(),
            serde_json::json!(2)
        );

        let stale = tempfile::tempdir().unwrap();
        ipc_auth::write_token(&ipc_auth::token_path(stale.path()), &first).unwrap();
        let error = match connect_ipc(second_port, Some(stale.path())).await {
            Ok(_) => panic!("a rotated token must not be served"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("rejected"), "{error}");
    }

    #[tokio::test]
    async fn dropping_stream_receiver_cancels_server_side() {
        let client = memory_client(Arc::new(TestService));
        let items = client
            .subscribe("Never", serde_json::Value::Null)
            .await
            .unwrap();
        drop(items);
        let echoed = client.call("Echo", serde_json::json!(2)).await.unwrap();
        assert_eq!(echoed, serde_json::json!(2));
    }
}
