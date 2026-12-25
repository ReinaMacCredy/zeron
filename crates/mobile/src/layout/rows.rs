use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use zeron_doc::parts::MessagePart;
use zeron_doc::parts::MessageStatus;
use zeron_client::workspace::WorkspaceSnapshot;
use zeron_doc::schema::{MessageRole, SessionMessageEntry};
use zeron_markdown::parser::{Block, IncrementalParser, InlineRun, InlineStyle, TopBlock};
use zeron_proto::computer::cards::{computer_notice, consent_question, is_control_denied};
use zeron_proto::computer::presentation::computer_call;
use zeron_proto::tools::BROWSER_TOOL;
use zeron_proto::{HarnessId, UserInputAnswer};
use zeron_text::WhiteSpace;

use super::cards::{Card, consent_row, denied_row, foreground_question, foreground_row, notice_row, place_card, sign_in_site};
use super::display::{ColorRole, DisplayBuilder, FadeEdge, LinkHit, TextRun, WidgetKind};
use super::file_icons::file_icon_asset;
use super::facts::{Facts, FactsMemo};
use super::markdown::geom::PARA_GAP;
use super::mentions::Drawn;
use super::markdown::{Ctx, PBlock, PText, Px, TextKind, place, place_stack, place_text, prepare_block, prepare_plain, prepare_runs};
use super::seams::{self, Chats};
use super::strip::{Strip, place_strip};
use super::style::{Family, TYPE, Weight};
use super::tools::{ThoughtState, ToolGroup, display_tool, hidden_call, place_tools};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RowKind {
    Markdown,
    User,
    Tools,
    Chip,
    Notice,
    Image,
    Working,
    Card,
    Visual,
    Html,
    Control,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingUser {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct TranscriptInput {
    pub entries: Vec<Arc<SessionMessageEntry>>,
    pub pending: Vec<PendingUser>,
    pub working: bool,
    pub behind: bool,
    pub catching_up: bool,
    pub working_since_ms: Option<i64>,
    pub token_rate: Option<u32>,
    pub controls: Arc<zeron_client::ControlSessions>,
    pub compaction: Option<(zeron_proto::transcript::CompactionWait, i64)>,
    pub streaming: bool,
    pub input_answers: Arc<HashMap<String, Vec<UserInputAnswer>>>,
    pub harness: Option<HarnessId>,
    pub chat_id: Option<String>,
    pub chats: Arc<Chats>,
    /// The chats this workspace lists, for an agent message's sender: its
    /// live title and provider, and whether it opens.
    pub workspace: Option<Arc<zeron_client::workspace::WorkspaceSnapshot>>,
    pub mentions: Arc<super::mentions::Mentions>,
    pub files: Option<Arc<super::files::FileScope>>,
    /// A file opened on its own: the rows are its lines, not a chat.
    pub document: Option<Arc<super::document::Document>>,
}

pub const OPEN_CHAT_SCHEME: &str = "zeron-chat";

pub(super) fn work_key(entry_id: &str) -> String {
    format!("{entry_id}#work")
}

/// The first part of the closing reply; the words before it are folded with the work.
fn reply_start(parts: &[MessagePart]) -> Option<usize> {
    let prose = |p: &MessagePart| matches!(p, MessagePart::Text { text, .. } if !text.trim().is_empty());
    let mut start = parts.iter().rposition(prose)?;
    while start > 0 && prose(&parts[start - 1]) {
        start -= 1;
    }
    Some(start)
}

/// Whether the first words that match are folded with the work.
pub(super) fn said_at_work(parts: &[MessagePart], says: impl Fn(&str) -> bool) -> bool {
    let first = parts.iter().position(|p| matches!(p, MessagePart::Text { text, .. } if says(text)));
    first.is_some_and(|first| reply_start(parts).is_some_and(|reply| first < reply))
}

pub(crate) fn row_key(id: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

static VERSION: AtomicU64 = AtomicU64::new(1);
pub(crate) fn next_version() -> u64 {
    VERSION.fetch_add(1, Ordering::Relaxed)
}

pub(crate) struct UserBubble {
    pub sender: Option<PText>,
    pub text: PText,
    pub md: Vec<PBlock>,
    pub images: Vec<String>,
    /// Non-image attachments (desktop-sent ZIPs, docs): icon asset, name and
    /// the preview a pasted text opens.
    pub files: Vec<(String, PText, Option<String>)>,
    pub pending: bool,
    pub expanded: bool,
    pub more: PText,
    pub badges: Vec<UserBadge>,
}

pub(crate) struct UserBadge {
    pub icon: &'static str,
    pub title: String,
    pub label: PText,
    pub details: Vec<zeron_proto::badges::BadgeDetail>,
}

pub(crate) struct Chip {
    pub icon: &'static str,
    pub color: ColorRole,
    pub text: PText,
}

pub(crate) struct Notice {
    pub text: PText,
    pub action: Option<(&'static str, &'static str)>,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Content {
    Block(PBlock),
    User(UserBubble),
    Tools(ToolGroup),
    Chip(Chip),
    Notice(Notice),
    Caption { text: PText, pending: bool },
    Image { reference: String },
    Working {
        since_ms: Option<i64>,
        word: String,
        rate: Option<u32>,
        divider: bool,
    },
    Card(Card),
    Command(super::command_cards::CommandCardView),
    /// An agent visual: its height comes from its worker.
    Visual(Arc<crate::visual::VisualSlot>),
    Strip(Strip),
    Html(super::html::HtmlRow),
    Control(super::control::ControlRow),
    Mention(super::mentions::Card),
    Files(super::files::Card),
    Merged,
    /// A file's numbered lines (`document::Lines`).
    Lines(super::document::Lines),
}

pub(crate) struct RowCore {
    pub key: u64,
    pub version: u64,
    pub kind: RowKind,
    pub entry_id: Arc<str>,
    pub content: Content,
    pub copy_text: String,
}

#[derive(Clone)]
pub(crate) struct Placed {
    pub core: Arc<RowCore>,
    pub gap: Gap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Gap {
    First,
    Turn,
    Reply,
    Block,
    Heading,
    Flush,
}

pub(crate) mod geom {
    pub const MARGIN_X: f32 = 18.0;
    pub const READING_WIDTH: f32 = 768.0;
    pub const GAP_FIRST: f32 = 14.0;
    pub const GAP_TURN: f32 = 30.0;
    pub const GAP_REPLY: f32 = 18.0;
    pub const GAP_BLOCK: f32 = 12.0;
    pub const GAP_HEADING: f32 = 22.0;
    pub const BUBBLE_PAD_X: f32 = 15.0;
    pub const BUBBLE_PAD_Y: f32 = 10.0;
    pub const BUBBLE_RADIUS: f32 = 20.0;
    pub const FADE: f32 = 28.0;
    pub const BUBBLE_FOLD_LINES: usize = 8;
    pub const BUBBLE_FOLD_SHOW: usize = 6;
    pub const THUMB: f32 = 76.0;
    pub const FILE_PILL: f32 = 32.0;
    pub const BADGE: f32 = 26.0;
    /// Between a caption over a user bubble (an agent sender) and the bubble.
    pub const CAPTION_GAP: f32 = 6.0;
    pub const CHIP_LINE: f32 = 32.0;
    pub const NOTICE_PAD: f32 = 12.0;
    pub const NOTICE_BUTTON: f32 = 32.0;
    pub const NOTICE_BUTTON_W: f32 = 80.0;
    pub const IMAGE: f32 = 260.0;
    pub const WORKING: f32 = 36.0;
    pub const VISUAL_LOADING: f32 = 18.0;
}

impl Gap {
    pub fn px(self, px: Px) -> f32 {
        use geom::*;
        px.v(match self {
            Gap::First => GAP_FIRST,
            Gap::Turn => GAP_TURN,
            Gap::Reply => GAP_REPLY,
            Gap::Block => GAP_BLOCK,
            Gap::Heading => GAP_HEADING,
            Gap::Flush => 0.0,
        })
    }
}

struct PartState {
    parser: IncrementalParser,
    source_len: usize,
    source_hash: u64,
    streaming: bool,
    mentions: u64,
    files: Option<u64>,
    blocks: Vec<(Arc<TopBlock>, Arc<RowCore>)>,
    drawn: Vec<Drawn>,
    chip_room: f32,
}

enum FilePlan {
    Words,
    Card(Option<Block>, Vec<super::files::Found>),
    Merged,
}

struct EntryState {
    entry: Arc<SessionMessageEntry>,
    sig: u64,
    /// Its turn's run as its rows tell it.
    run: u64,
    rows: Vec<Placed>,
    drawn: Drawn,
    /// When `drawn` was last looked at.
    drawn_at: u64,
    /// Its parts in `parts` and `thoughts`.
    keys: HashSet<String>,
    kept: HashMap<String, Kept>,
    stale: bool,
}

/// A row of the message being written, and what it was made of.
struct Kept {
    parts: Vec<MessagePart>,
    live: bool,
    core: Arc<RowCore>,
    drawn: Drawn,
}

/// What rows read outside their messages. `rev` moves on with any of it.
#[derive(Default)]
struct Outside {
    rev: u64,
    chat_id: Option<String>,
    workspace: Option<Arc<WorkspaceSnapshot>>,
    chats: Arc<Chats>,
    mentions: Arc<super::mentions::Mentions>,
}

impl Outside {
    fn follow(&mut self, input: &TranscriptInput) {
        let same = self.workspace.as_ref().map(Arc::as_ptr) == input.workspace.as_ref().map(Arc::as_ptr)
            && Arc::ptr_eq(&self.chats, &input.chats)
            && Arc::ptr_eq(&self.mentions, &input.mentions)
            && self.chat_id == input.chat_id;
        if !same {
            *self = Self {
                rev: self.rev + 1,
                chat_id: input.chat_id.clone(),
                workspace: input.workspace.clone(),
                chats: input.chats.clone(),
                mentions: input.mentions.clone(),
            };
        }
    }
}

#[derive(Default)]
pub(crate) struct RowBuilder {
    parts: HashMap<String, PartState>,
    pub(crate) thoughts: HashMap<String, ThoughtState>,
    entries: HashMap<String, EntryState>,
    pending: HashMap<String, (String, Arc<RowCore>, Drawn)>,
    working: Option<Arc<RowCore>>,
    pub expanded: HashSet<u64>,
    pub collapsed: HashSet<u64>,
    pub detail_open: HashMap<u64, bool>,
    /// The rows a person opened or closed something in.
    pub folded: HashSet<u64>,
    pub visual_slots: HashMap<String, Arc<crate::visual::VisualSlot>>,
    pub(crate) harness: Option<HarnessId>,
    in_fold: bool,
    pub html_slots: HashMap<String, Arc<super::html::HtmlSlot>>,
    pub(crate) runs: super::control::Runs,
    pub(crate) blobs: HashMap<String, (Blob, u64)>,
    pub(crate) blob_clock: u64,
    /// The row each blob was fetched for, by its key in `detail_open`.
    pub(crate) blob_rows: HashMap<String, u64>,
    /// Results its open rows need and nobody has asked the host for.
    pub(crate) wants: Vec<String>,
    pub(crate) chat_id: Option<String>,
    pub(crate) facts: FactsMemo,
    outside: Outside,
    /// The rows of the message being laid out, and those it had before.
    kept: HashMap<String, Kept>,
    kept_before: HashMap<String, Kept>,
    chip_room: f32,
    pub(crate) known: super::files::Known,
    pub(crate) file_scope: Option<Arc<super::files::FileScope>>,
    file_entries: HashSet<String>,
    pub(crate) document: Option<(u64, Vec<Placed>)>,
}

pub(crate) enum Blob {
    Loading,
    Ready(Arc<str>),
    Whole(Arc<super::mcp::Whole>),
    Failed(super::mcp::Miss),
}

/// What closed rows may keep of their results. Parsed, a 64 KiB one is about
/// 1 MB; a dropped one is asked for again as its row opens.
const CLOSED_BLOB_BYTES: usize = 8 << 20;

impl Blob {
    fn bytes(&self) -> usize {
        match self {
            Blob::Loading | Blob::Failed(_) => 0,
            Blob::Ready(text) => text.len(),
            Blob::Whole(whole) => whole.bytes(),
        }
    }

    fn tag(&self) -> u64 {
        match self {
            Blob::Loading => 1,
            Blob::Ready(_) => 2,
            Blob::Whole(_) => 3,
            Blob::Failed(_) => 4,
        }
    }
}

pub(crate) fn quick_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl RowBuilder {
    pub fn build(&mut self, ctx: &mut Ctx, input: &TranscriptInput) -> Vec<Placed> {
        if let Some(doc) = &input.document {
            return self.document_rows(ctx, doc);
        }
        if self.harness != input.harness {
            self.harness = input.harness;
            self.entries.values_mut().for_each(|s| s.stale = true);
        }
        if self.chat_id != input.chat_id {
            self.chat_id = input.chat_id.clone();
            self.blobs.clear();
            self.blob_rows.clear();
        }
        if self.known.enter(input.files.as_ref().map_or("", |scope| &scope.cwd)) {
            // What was laid with no folder known is not in `file_entries`.
            self.entries.values_mut().for_each(|s| s.stale = true);
        } else if let Some(scope) = &input.files
            && self.file_scope.is_none()
        {
            self.known.ask_again(scope);
        }
        self.file_scope = input.files.clone();
        let mut out: Vec<Placed> = Vec::with_capacity(self.entries.len() * 2 + 4);
        let mut prev_role: Option<MessageRole> = None;
        let mentions = (!input.mentions.is_empty()).then(|| input.mentions.clone());
        if self.chip_room != ctx.chip_room {
            self.chip_room = ctx.chip_room;
            self.entries.values_mut().for_each(|s| s.stale = true);
            self.pending.clear();
        }
        self.outside.follow(input);
        let blobs_sig = self.blobs_sig();
        let mut facts = std::mem::take(&mut self.facts);
        let mut turn = None;
        let mut run_placed = false;
        for (entry, facts) in facts.follow(&input.entries, Facts::of) {
            let entry = &*entry;
            if entry.role == MessageRole::User {
                turn = Some(entry.id.as_str());
                run_placed = false;
            }
            self.runs.enter(turn, input, run_placed);
            let run = if facts.said.controls { self.runs.sig(input) } else { 0 };
            let first = out.is_empty();
            let sig = self.entry_sig(entry, facts, blobs_sig, first, prev_role, input);
            let rev = self.outside.rev;
            let stands = self.entries.get_mut(&entry.id).filter(|s| {
                !s.stale && s.sig == sig && (s.drawn_at == rev || s.drawn.current(input.workspace.as_deref(), Some(&*input.mentions)))
            });
            let from = out.len();
            match stands {
                Some(state) if Arc::ptr_eq(&state.entry, entry) && state.run == run => {
                    state.drawn_at = rev;
                    out.extend_from_slice(&state.rows);
                }
                stands => {
                    self.kept_before = stands.map(|s| std::mem::take(&mut s.kept)).unwrap_or_default();
                    ctx.mentions = mentions.clone().filter(|_| entry.role == MessageRole::Assistant);
                    ctx.named = entry.status != Some(MessageStatus::Streaming);
                    ctx.shells = facts.said.shells.clone();
                    ctx.drawn = Drawn::default();
                    if facts.said.controls {
                        self.runs.want();
                    }
                    let folded = ctx.mentions.clone().and_then(|m| m.folded(entry, &mut ctx.drawn));
                    let mut keys = HashSet::new();
                    let rows = self.entry_rows(ctx, folded.as_ref().unwrap_or(entry), first, prev_role, input, &mut keys, &mut 0);
                    ctx.mentions = None;
                    out.extend_from_slice(&rows);
                    if let Some(old) = self.entries.remove(&entry.id) {
                        self.forget(old.keys.difference(&keys));
                    }
                    self.entries.insert(
                        entry.id.clone(),
                        EntryState {
                            entry: entry.clone(),
                            sig,
                            run,
                            rows,
                            drawn: std::mem::take(&mut ctx.drawn),
                            drawn_at: rev,
                            keys,
                            kept: std::mem::take(&mut self.kept),
                            stale: false,
                        },
                    );
                }
            };
            if out.len() > from {
                prev_role = Some(entry.role);
            }
            run_placed |= self.runs.known() && out[from..].iter().any(|row| row.core.kind == RowKind::Control);
        }
        self.runs.enter(turn, input, run_placed);
        if let Some(core) = self.runs.tail(ctx, input, &mut self.expanded) {
            out.push(Placed { core, gap: if out.is_empty() { Gap::First } else { Gap::Block } });
        }
        self.facts = facts;
        if self.entries.len() != input.entries.len() {
            let live: HashSet<&str> = input.entries.iter().map(|entry| entry.id.as_str()).collect();
            let gone: Vec<String> = self.entries.keys().filter(|id| !live.contains(id.as_str())).cloned().collect();
            for id in gone {
                if let Some(old) = self.entries.remove(&id) {
                    self.forget(old.keys.iter());
                }
            }
        }

        let mut live_pending = HashSet::new();
        for p in &input.pending {
            if self.entries.contains_key(&p.id) {
                continue;
            }
            live_pending.insert(p.id.clone());
            let gap = if out.is_empty() { Gap::First } else { Gap::Turn };
            let cached = self
                .pending
                .get(&p.id)
                .filter(|(text, _, drawn)| *text == p.text && drawn.current(input.workspace.as_deref(), None))
                .map(|(_, row, _)| row.clone());
            let core = cached.unwrap_or_else(|| {
                let row = Arc::new(self.user_row(ctx, &p.id, &p.text, true, None));
                self.pending.insert(p.id.clone(), (p.text.clone(), row.clone(), std::mem::take(&mut ctx.drawn)));
                row
            });
            out.push(Placed { core, gap });
        }
        self.pending.retain(|id, _| live_pending.contains(id));

        if input.working || input.compaction.is_some() {
            let (word, since_ms, token_rate) = match &input.compaction {
                Some((wait, since)) => {
                    let (lead, tail) = wait.words();
                    let word = [Some(lead), tail.map(str::to_owned)].into_iter().flatten().collect::<Vec<_>>().join(" ");
                    (word, wait.timed().then_some(*since), None)
                }
                None if input.behind => ("Syncing".to_owned(), None, None),
                None if input.entries.last().is_some_and(|e| zeron_doc::schema::consulting_advisor(e)) => {
                    ("Consulting advisor".to_owned(), input.working_since_ms, input.token_rate)
                }
                None if input.streaming => ("Writing".to_owned(), input.working_since_ms, input.token_rate),
                None => ("Working".to_owned(), input.working_since_ms, input.token_rate),
            };
            let divider = input.compaction.is_some();
            let stale = self
                .working
                .as_ref()
                .is_none_or(|w| !matches!(&w.content, Content::Working { since_ms: shown_since, word: shown, rate, divider: shown_divider } if *shown_since == since_ms && *shown == word && *rate == token_rate && *shown_divider == divider));
            if stale {
                self.working = Some(Arc::new(RowCore {
                    key: row_key("#working"),
                    version: next_version(),
                    kind: RowKind::Working,
                    entry_id: Arc::from(""),
                    content: Content::Working {
                        since_ms,
                        word,
                        rate: token_rate,
                        divider,
                    },
                    copy_text: String::new(),
                }));
            }
            let core = self.working.clone().expect("set above");
            out.push(Placed { core, gap: Gap::Reply });
        }
        out
    }

    /// Drops the closed rows' results past their budget, the oldest first.
    pub(crate) fn trim_blobs(&mut self) {
        let open = |r: &String| self.blob_rows.get(r).is_some_and(|row| self.detail_open.get(row) == Some(&true));
        let mut closed: Vec<(u64, usize, String)> =
            self.blobs.iter().filter(|(r, (blob, _))| blob.bytes() > 0 && !open(r)).map(|(r, (blob, order))| (*order, blob.bytes(), r.clone())).collect();
        closed.sort_unstable_by_key(|(order, ..)| std::cmp::Reverse(*order));
        let mut kept = 0;
        for (_, bytes, r) in closed {
            kept += bytes;
            if kept > CLOSED_BLOB_BYTES {
                self.blobs.remove(&r);
                self.blob_rows.remove(&r);
            }
        }
    }

    fn forget<'a>(&mut self, keys: impl Iterator<Item = &'a String>) {
        for key in keys {
            self.parts.remove(key);
            self.thoughts.remove(key);
        }
    }

    /// As a view opened anew has it: no row stands open and no result is held. What the view held of its client, its
    /// channel and the chat list stays behind.
    pub fn put_away(&mut self) {
        self.detail_open.clear();
        let mut other = std::mem::take(&mut self.folded);
        other.extend(self.expanded.drain().chain(self.collapsed.drain()));
        other.extend(self.runs.put_away());
        for key in other {
            self.lay_again(key);
        }
        self.blobs.clear();
        self.blob_rows.clear();
        self.wants.clear();
        self.html_slots.values().for_each(|slot| slot.uncap());
        self.file_scope = None;
        self.outside = Outside { rev: self.outside.rev, ..Default::default() };
    }

    /// A row opened or closed.
    pub fn invalidate(&mut self, key: u64) {
        self.folded.insert(key);
        self.lay_again(key);
    }

    fn lay_again(&mut self, key: u64) {
        for state in self.entries.values_mut() {
            state.stale |= state.rows.iter().any(|p| p.core.key == key);
        }
        self.pending.retain(|_, (_, row, _)| row.key != key);
        self.runs.invalidate(key);
    }

    /// A row of a message still being written stays as it is, and keeps its version, while its own parts do.
    fn keep(
        &mut self,
        ctx: &mut Ctx,
        streaming: bool,
        id: &str,
        parts: &[&MessagePart],
        live: bool,
        build: impl FnOnce(&mut Self, &mut Ctx) -> RowCore,
    ) -> Arc<RowCore> {
        if !streaming {
            return Arc::new(build(self, ctx));
        }
        let before = self.kept_before.remove(id).filter(|k| k.live == live && k.parts.iter().eq(parts.iter().copied()));
        let kept = before.unwrap_or_else(|| {
            let outer = std::mem::take(&mut ctx.drawn);
            let core = Arc::new(build(self, ctx));
            let drawn = std::mem::replace(&mut ctx.drawn, outer);
            Kept { parts: parts.iter().map(|part| (*part).clone()).collect(), live, core, drawn }
        });
        ctx.drawn.add(&kept.drawn);
        let core = kept.core.clone();
        self.kept.insert(id.to_owned(), kept);
        core
    }

    /// Nothing read or laid out before counts, except the parts of the message still being written.
    #[cfg(test)]
    pub fn start_over(&mut self, writing: &str) {
        self.entries.clear();
        self.pending.clear();
        self.working = None;
        self.runs.restyle();
        self.facts = Default::default();
        self.outside = Default::default();
        self.parts.retain(|key, _| key.split('#').next() == Some(writing));
    }

    /// What the held results are, for the entries that show them.
    fn blobs_sig(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        self.blobs.iter().fold(0, |sig, (key, (blob, order))| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (key, blob.tag(), order).hash(&mut h);
            sig ^ h.finish()
        })
    }

    /// Context outside the entry that changes its rows: gaps, answers on
    /// their way to the entry's questions, and the chats it names.
    fn entry_sig(&self, entry: &SessionMessageEntry, facts: &mut Facts, blobs_sig: u64, first: bool, prev: Option<MessageRole>, input: &TranscriptInput) -> u64 {
        let Facts { said, chats, blobs, named } = facts;
        let own = input.chat_id.as_deref();
        let gaps = (first as u64) | ((prev.map_or(0, |r| r as u64 + 1)) << 1);
        let sig = gaps ^ chats.get(self.outside.rev, || said.chats_sig(own, &input.chats, input.workspace.as_deref())).rotate_left(11);
        let sig = said
            .asks
            .iter()
            .filter_map(|request_id| input.input_answers.get(request_id))
            .fold(sig, |sig, answers| sig.rotate_left(7) ^ quick_hash(&format!("{answers:?}")));
        let sig = if self.blobs.is_empty() {
            sig
        } else {
            let held = blobs.get(blobs_sig, || {
                entry
                    .parts
                    .iter()
                    .flat_map(|p| super::tools::blob_refs(own, p))
                    .flatten()
                    .filter_map(|r| self.blobs.get(&r))
                    .fold(0, |sig: u64, (blob, order)| sig.rotate_left(7) ^ blob.tag() ^ order << 3)
            });
            if held == 0 { sig } else { sig.rotate_left(7) ^ held }
        };
        let sig = if said.command_note {
            let model = own.and_then(|id| input.chats.get(id)).and_then(|c| c.model.as_deref());
            let stale = command_payload(entry)
                .filter(|payload| payload.contains("\"pending\":true"))
                .and_then(|payload| zeron_proto::claude_config::CommandCard::from_note(zeron_proto::claude_config::COMMAND_NOTE_PREFIX, Some(payload)))
                .is_some_and(|card| zeron_proto::claude_cards::stale_card(&card, chrono::Utc::now().timestamp_millis()).is_some());
            sig.rotate_left(7) ^ model.map_or(0, quick_hash) ^ stale as u64
        } else {
            sig
        };
        let m = &input.mentions;
        let named = !m.is_empty()
            && entry.role == MessageRole::Assistant
            && named.get(m.names_sig(), || entry.parts.iter().any(|p| matches!(p, MessagePart::Text { text, .. } if m.may_name(text))));
        let sig = if named { sig.rotate_left(7) ^ m.names_sig() } else { sig };
        if self.file_entries.contains(&entry.id) { sig.rotate_left(7) ^ self.known.rev } else { sig }
    }

    #[allow(clippy::too_many_arguments)]
    fn entry_rows(
        &mut self,
        ctx: &mut Ctx,
        entry: &SessionMessageEntry,
        first: bool,
        prev: Option<MessageRole>,
        input: &TranscriptInput,
        live_parts: &mut HashSet<String>,
        groups: &mut usize,
    ) -> Vec<Placed> {
        let sent = &*input.input_answers;
        let chats = &*input.chats;
        let own = input.chat_id.as_deref();
        let mut rows: Vec<Placed> = Vec::new();
        let gap_for = |rows: &Vec<Placed>, heading: bool| {
            if rows.is_empty() {
                if first {
                    Gap::First
                } else if prev == Some(MessageRole::User) || prev.is_none() {
                    Gap::Reply
                } else {
                    Gap::Block
                }
            } else if heading {
                Gap::Heading
            } else {
                Gap::Block
            }
        };
        if entry.role == MessageRole::User {
            let text = seams::user_text(entry);
            let gap = if first { Gap::First } else { Gap::Turn };
            if zeron_proto::delegation::wake_notice(&text).is_some() {
                return rows;
            }
            if let Some(from) = entry.from_chat_id.as_deref() {
                if Some(from) == own {
                    rows.push(Placed { core: Arc::new(seams::auto_continue(ctx, &entry.id)), gap });
                    rows.push(Placed { core: Arc::new(self.user_row(ctx, &entry.id, &text, false, input.workspace.as_deref())), gap: Gap::First });
                    return rows;
                }
                let delegate = own.is_some() && chats.get(from).and_then(|c| c.delegated_by.as_deref()) == own;
                if let Some(ids) = zeron_proto::transcript::wake_task_ids(&text).filter(|_| delegate) {
                    rows.push(Placed { core: Arc::new(seams::wake_row(ctx, &entry.id, &ids, chats)), gap });
                    return rows;
                }
                let steps = zeron_proto::transcript::step_handback_threads(&text);
                let ids = if steps.len() > 1 { steps } else { vec![from.to_owned()] };
                let senders: Vec<(String, String)> = ids.into_iter().map(|id| (seams::sender_title(chats, &id), id)).map(|(t, id)| (id, t)).collect();
                rows.push(Placed { core: Arc::new(seams::peer_header(ctx, entry, &senders, chats)), gap });
                let body = zeron_proto::transcript::handback_quotes(&text).unwrap_or_else(|| zeron_proto::transcript::agent_message_display(&text));
                let pkey = format!("{}#peer", entry.id);
                live_parts.insert(pkey.clone());
                for (bi, (_, core)) in self.text_blocks(ctx, &pkey, &body, false).iter().enumerate() {
                    if matches!(core.content, Content::Merged) {
                        continue;
                    }
                    let heading = matches!(core.content, Content::Block(PBlock::Heading(_)));
                    rows.push(Placed { core: core.clone(), gap: if heading && bi > 0 { Gap::Heading } else if bi == 0 { Gap::First } else { Gap::Block } });
                }
                return rows;
            }
            if let Some(relay) = zeron_proto::agent_messages::relayed(&text) {
                rows.push(Placed {
                    core: Arc::new(seams::relay_line(ctx, &entry.id, relay.title, relay.text)),
                    gap,
                });
                return rows;
            }
            if text.trim() == zeron_proto::RESUME_PROMPT {
                let core = seams::divider(ctx, format!("{}#resumed", entry.id), &entry.id, "Resumed", Some(zeron_proto::RESUME_PROMPT));
                rows.push(Placed { core: Arc::new(core), gap });
                return rows;
            }
            rows.push(Placed { core: Arc::new(self.user_row(ctx, &entry.id, &text, false, input.workspace.as_deref())), gap });
            return rows;
        }
        if entry.role == MessageRole::System {
            if entry.parts.iter().any(|p| matches!(p, MessagePart::Classifier { .. })) {
                return rows;
            }
            let gap = if first { Gap::First } else { Gap::Turn };
            for part in &entry.parts {
                let core = match part {
                    MessagePart::Handoff { id, harness, text, route } => {
                        let key = format!("{}#{id}", entry.id);
                        let open = self.expanded.contains(&row_key(&key));
                        seams::handoff(ctx, key, &entry.id, *harness, text, route, open)
                    }
                    MessagePart::Page { id, html_render } => {
                        self.page_rows(ctx, &mut rows, entry, part, false, id, html_render, gap, input.workspace.as_deref());
                        return rows;
                    }
                    MessagePart::PageAnswer { id, page_from } => page_caption(ctx, &entry.id, id, "Sent to", page_from, &picked_codes(page_from), input.workspace.as_deref()),
                    _ => continue,
                };
                rows.push(Placed { core: Arc::new(core), gap });
                return rows;
            }
            let mut texts = entry.parts.iter().filter_map(|p| match p {
                MessagePart::Text { text, .. } => Some(text.as_str()),
                _ => None,
            });
            let text = texts.next().unwrap_or_default();
            let hint = texts.next().filter(|hint| !hint.trim().is_empty());
            if let Some(notice) = computer_notice(text) {
                if let Some(core) = notice_row(ctx, &format!("{}#notice", entry.id), &entry.id, notice, text, hint) {
                    rows.push(Placed { core: Arc::new(core), gap });
                }
                return rows;
            }
            if let Some(card) = zeron_proto::claude_config::CommandCard::from_note(text, command_payload(entry)) {
                let card = zeron_proto::claude_cards::stale_card(&card, chrono::Utc::now().timestamp_millis()).unwrap_or(card);
                let live = own.and_then(|id| chats.get(id)).and_then(|c| c.model.as_deref());
                let core = super::command_cards::command_card(ctx, &format!("{}#command", entry.id), &entry.id, &card, live);
                rows.push(Placed { core: Arc::new(core), gap });
                return rows;
            }
            if let Some(core) = super::command_cards::summary_card(ctx, &format!("{}#config", entry.id), &entry.id, text.trim()) {
                rows.push(Placed { core: Arc::new(core), gap });
                return rows;
            }
            if !text.trim().is_empty() {
                rows.push(Placed { core: Arc::new(seams::divider(ctx, format!("{}#divider", entry.id), &entry.id, text.trim(), hint)), gap });
            }
            return rows;
        }
        let streaming = entry.status == Some(MessageStatus::Streaming);
        if !streaming && !self.in_fold {
            self.in_fold = true;
            let folded = self.work_fold(ctx, entry, first, prev, input, live_parts);
            self.in_fold = false;
            if let Some(rows) = folded {
                return rows;
            }
        }
        let mut tools: Vec<&MessagePart> = Vec::new();
        let mut group_ix = *groups;
        let flush_tools = |this: &mut Self, ctx: &mut Ctx, rows: &mut Vec<Placed>, tools: &mut Vec<&MessagePart>, group_ix: &mut usize, tail: bool| {
            if tools.is_empty() {
                return;
            }
            let id = format!("{}#g{}", entry.id, group_ix);
            *group_ix += 1;
            let gap = gap_for(rows, false);
            let agents = tools.iter().any(|p| matches!(p, MessagePart::Tool { call, .. } if is_agent_call(call)));
            let live = streaming && tail;
            let core = this.keep(ctx, streaming, &id, tools, live, |this, ctx| {
                this.tool_row(ctx, &entry.id, &id, tools, live, agents, chats, own.and_then(|id| chats.get(id)), input.workspace.as_deref())
            });
            rows.push(Placed { core, gap });
            tools.clear();
        };
        let nparts = entry.parts.len();
        let denied = first_denials(&entry.parts);
        for (pi, part) in entry.parts.iter().enumerate() {
            if self.runs.known() && controls(part) && !denied.contains(&part.id()) {
                flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                let gap = gap_for(&rows, false);
                if let Some(core) = self.runs.row(ctx, &entry.id, input, &mut self.expanded) {
                    rows.push(Placed { core, gap });
                }
                continue;
            }
            match part {
                MessagePart::Tool { .. } if hidden_call(&entry.parts, pi, streaming) => {}
                MessagePart::Tool { id, call, is_error: true, .. } if let Some(tool) = display_tool(call) => {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    let gap = gap_for(&rows, false);
                    let words = if tool == "show_visual" { "Couldn't show this visual" } else { "Couldn't show this image" };
                    rows.push(Placed { core: Arc::new(chip_row(ctx, &entry.id, id, "exclamationmark.triangle", ColorRole::Danger, words, WhiteSpace::Normal)), gap });
                }
                // Consecutive tools and thoughts share a group; subagent
                // spawns never share one with ordinary tools (desktop genus).
                MessagePart::Tool { id, call, subagent_ref: Some(thread), .. } if call.is_create_thread() => {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    let input = match call {
                        zeron_proto::ToolCall::Mcp { input, .. } | zeron_proto::ToolCall::Unknown { input, .. } => input.as_ref(),
                        _ => None,
                    };
                    let title = chats
                        .get(thread)
                        .and_then(|c| c.title.clone())
                        .or_else(|| input.and_then(|i| i.get("title")?.as_str()).map(str::to_owned))
                        .map(|t| seams::single_line(&t))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| "thread".into());
                    let gap = gap_for(&rows, false);
                    let key = format!("{}#{id}-thread", entry.id);
                    let core = self.keep(ctx, streaming, &key, &[part], false, |_, ctx| seams::started_thread(ctx, key.clone(), &entry.id, thread, &title));
                    rows.push(Placed { core, gap });
                }
                MessagePart::Tool { call, subagent_ref: None, delegate_route: Some(_), .. } if call.is_delegate_task() => {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    tools.push(part);
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                }
                MessagePart::Tool { id, call, is_error, resolved, .. }
                    if let Some(sent) = zeron_proto::agent_messages::outgoing_messages(call) =>
                {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    for (mi, message) in sent.iter().enumerate() {
                        let gap = gap_for(&rows, false);
                        let id = format!("{id}.m{mi}");
                        let core = self.keep(ctx, streaming, &id, &[part], false, |this, ctx| {
                            this.outgoing_row(ctx, &entry.id, &id, message, !*resolved, *is_error, input.workspace.as_deref())
                        });
                        rows.push(Placed { core, gap });
                    }
                }
                MessagePart::Tool { id, call, is_error, resolved, chats, .. }
                    if !ctx.shells.plain(part) && let Some((kind, started)) = zeron_proto::delegation::delegating(call) =>
                {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    for (mi, one) in started.iter().enumerate() {
                        let gap = gap_for(&rows, false);
                        let chat = chats.get(mi).filter(|chat| !chat.is_empty());
                        let failed = *is_error || (!chats.is_empty() && chat.is_none());
                        let lead = delegated_lead(kind, failed);
                        let id = format!("{id}.d{mi}");
                        let core = self.keep(ctx, streaming, &id, &[part], false, |_, ctx| {
                            delegated_row_core(ctx, &entry.id, &id, lead, chat.or(one.chat.as_ref()), one, !*resolved, input.workspace.as_deref())
                        });
                        rows.push(Placed { core, gap });
                    }
                }
                // While the reply streams, a visual being made is its line, then the visual: no tool row between.
                MessagePart::Tool { id, call, is_error: false, resolved, .. }
                    if streaming
                        && let Some(title) = show_visual_title(call)
                        && let made = entry.parts[pi + 1..].iter().any(|p| matches!(p, MessagePart::Visual { .. }))
                        && (made || !resolved) =>
                {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    if made {
                        continue;
                    }
                    let key = format!("{}#{id}-building", entry.id);
                    let slot_id = format!("s:{key}:{title}");
                    let slot = self
                        .visual_slots
                        .entry(slot_id.clone())
                        .or_insert_with(|| crate::visual::VisualSlot::building(&slot_id, title))
                        .clone();
                    let core = RowCore {
                        key: row_key(&key),
                        version: next_version(),
                        kind: RowKind::Visual,
                        entry_id: Arc::from(entry.id.as_str()),
                        content: Content::Visual(slot),
                        copy_text: String::new(),
                    };
                    let gap = gap_for(&rows, false);
                    rows.push(Placed { core: Arc::new(core), gap });
                }
                MessagePart::Tool { id, call, html_render, .. } => {
                    let genus = Genus::of(call);
                    let genus_flip = tools.iter().any(|p| match p {
                        MessagePart::Tool { call, .. } => Genus::of(call) != genus,
                        _ => genus != Genus::Other,
                    });
                    if genus_flip {
                        flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    }
                    tools.push(part);
                    if let Some(page) = html_render
                        && call.is_html_render()
                        && page.url.is_none()
                    {
                        // Outside the work fold, like the desktop: the page stays above the reply.
                        flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                        let gap = gap_for(&rows, false);
                        self.page_rows(ctx, &mut rows, entry, part, streaming, id, page, gap, input.workspace.as_deref());
                    }
                    if denied.contains(&id.as_str()) {
                        flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                        let gap = gap_for(&rows, false);
                        let core = denied_row(ctx, &format!("{}#{}-denied", entry.id, id), &entry.id);
                        rows.push(Placed { core: Arc::new(core), gap });
                    }
                }
                MessagePart::Reasoning { text, .. } if !text.trim().is_empty() => {
                    if tools.iter().any(|p| matches!(p, MessagePart::Tool { call, .. } if Genus::of(call) != Genus::Other)) {
                        flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    }
                    live_parts.insert(format!("{}#{}", entry.id, part.id()));
                    tools.push(part);
                }
                MessagePart::Reasoning { .. } => {}
                _ => {
                    flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, false);
                    match part {
                        MessagePart::Text { id, text } => {
                            let pkey = format!("{}#{}", entry.id, id);
                            live_parts.insert(pkey.clone());
                            let part_streaming = streaming && pi + 1 == nparts;
                            let blocks = self.text_blocks(ctx, &pkey, text, part_streaming);
                            for (bi, (top, core)) in blocks.iter().enumerate() {
                                if matches!(core.content, Content::Merged) {
                                    continue;
                                }
                                let heading = matches!(core.content, Content::Block(PBlock::Heading(_)));
                                let gap = gap_for(&rows, heading && bi > 0);
                                let writing = part_streaming && bi + 1 == blocks.len();
                                let drawn = (entry.role == MessageRole::Assistant).then(|| self.fence_visual(&pkey, bi, top, core, text, writing)).flatten();
                                let core = match drawn {
                                    Some(row) => {
                                        let fence = MessagePart::Text { id: id.clone(), text: text[top.range.clone()].to_owned() };
                                        self.keep(ctx, streaming, &format!("{pkey}:{bi}"), &[&fence], writing, |_, _| row)
                                    }
                                    None => core.clone(),
                                };
                                rows.push(Placed { core, gap });
                            }
                        }
                        MessagePart::Image { id, path, .. } => {
                            let gap = gap_for(&rows, false);
                            let core = self.keep(ctx, streaming, id, &[part], false, |_, _| RowCore {
                                key: row_key(&format!("{}#{}", entry.id, id)),
                                version: next_version(),
                                kind: RowKind::Image,
                                entry_id: Arc::from(entry.id.as_str()),
                                content: Content::Image { reference: path.clone() },
                                copy_text: String::new(),
                            });
                            rows.push(Placed { core, gap });
                        }
                        MessagePart::Visual { id, path, title, caption } => {
                            let gap = gap_for(&rows, false);
                            let slot = self
                                .visual_slots
                                .entry(id.clone())
                                .or_insert_with(|| crate::visual::VisualSlot::new(id, path, title, caption.as_deref()))
                                .clone();
                            let core = self.keep(ctx, streaming, id, &[part], false, |_, _| RowCore {
                                key: row_key(&format!("{}#{}", entry.id, id)),
                                version: next_version(),
                                kind: RowKind::Visual,
                                entry_id: Arc::from(entry.id.as_str()),
                                content: Content::Visual(slot),
                                copy_text: title.clone(),
                            });
                            rows.push(Placed { core, gap });
                        }
                        MessagePart::Input { id, request_id, questions, resolved, answers, .. } => {
                            let gap = gap_for(&rows, false);
                            let answers_or_sent = answers.as_deref().or_else(|| sent.get(request_id).map(Vec::as_slice));
                            if let Some(question) = consent_question(questions) {
                                let core = consent_row(ctx, &format!("{}#{}", entry.id, id), &entry.id, id, request_id, question, *resolved, answers_or_sent);
                                rows.push(Placed { core: Arc::new(core), gap });
                                continue;
                            }
                            if foreground_question(questions).is_some() {
                                if let Some(core) = foreground_row(ctx, &format!("{}#{}", entry.id, id), &entry.id, id, request_id, questions, *resolved, answers_or_sent) {
                                    rows.push(Placed { core: Arc::new(core), gap });
                                }
                                continue;
                            }
                            if let Some(question) = questions.iter().find(|q| q.is_secret()) {
                                let text = match zeron_proto::view::secret_status(
                                    *resolved,
                                    answers.as_deref(),
                                ) {
                                    zeron_proto::view::SecretStatus::Pending => match sign_in_site(question) {
                                        Some(site) => format!("Sign in to {site} on your Mac"),
                                        None => format!("{}: enter it on your Mac", question.header),
                                    },
                                    status => match (sign_in_site(question), status) {
                                        (Some(site), zeron_proto::view::SecretStatus::Saved) => format!("Filled in on {site}"),
                                        (Some(site), _) => format!("Nothing was filled in on {site}"),
                                        _ => format!("{} · {}", question.header, status.label()),
                                    },
                                };
                                rows.push(Placed {
                                    core: Arc::new(chip_row(
                                        ctx,
                                        &entry.id,
                                        id,
                                        "lock.shield",
                                        ColorRole::Accent,
                                        &text,
                                        WhiteSpace::Normal,
                                    )),
                                    gap,
                                });
                                continue;
                            }
                            if !*resolved
                                && let [question] = questions.as_slice()
                                && let Some(command) = zeron_proto::approval_command(&question.question, None)
                            {
                                rows.push(Placed { core: Arc::new(asked_row(ctx, &entry.id, id, &question.question, command)), gap });
                                if command.contains('\n') {
                                    rows.push(Placed { core: Arc::new(asked_code_row(ctx, &entry.id, id, command)), gap: Gap::Block });
                                }
                                continue;
                            }
                            use zeron_proto::view::InputOutcome;
                            let (text, white_space) = match zeron_proto::view::input_outcome(questions, *resolved, answers.as_deref()) {
                                InputOutcome::Pending => (questions.first().map_or("Awaiting your answer…".to_owned(), |q| q.question.clone()), WhiteSpace::Normal),
                                InputOutcome::Unrecorded => ("Answered a question".to_owned(), WhiteSpace::Normal),
                                InputOutcome::Closed(line) => (line.to_string(), WhiteSpace::Normal),
                                InputOutcome::Answered(lines) => (lines.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"), WhiteSpace::PreLine),
                            };
                            rows.push(Placed { core: Arc::new(chip_row(ctx, &entry.id, id, "questionmark.bubble", ColorRole::Accent, &text, white_space)), gap });
                        }
                        MessagePart::Error { id, message } => {
                            let gap = gap_for(&rows, false);
                            rows.push(Placed { core: Arc::new(error_notice_row(ctx, &entry.id, id, message)), gap });
                        }
                        MessagePart::Fork { id, source_title, .. } => {
                            let gap = gap_for(&rows, false);
                            let text = format!("Forked from {source_title}");
                            rows.push(Placed { core: Arc::new(chip_row(ctx, &entry.id, id, "arrow.triangle.branch", ColorRole::TextTertiary, &text, WhiteSpace::Normal)), gap });
                        }
                        MessagePart::Switch { id, from, to, from_harness, to_harness } => {
                            let gap = gap_for(&rows, false);
                            rows.push(Placed {
                                core: Arc::new(switch_row(ctx, &entry.id, id, (from, from_harness.as_deref()), (to, to_harness.as_deref()))),
                                gap,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        flush_tools(self, ctx, &mut rows, &mut tools, &mut group_ix, true);
        *groups = group_ix;
        rows
    }

    fn work_fold(
        &mut self,
        ctx: &mut Ctx,
        entry: &SessionMessageEntry,
        first: bool,
        prev: Option<MessageRole>,
        input: &TranscriptInput,
        live_parts: &mut HashSet<String>,
    ) -> Option<Vec<Placed>> {
        let parts = &entry.parts;
        let reply_start = reply_start(parts);
        let run_known = self.runs.known();
        let denied = first_denials(parts);
        let is_work = |ix: usize, part: &MessagePart| match part {
            // Outside the fold, like a page.
            MessagePart::Tool { id, .. } if run_known && controls(part) && !denied.contains(&id.as_str()) => false,
            MessagePart::Tool { call, html_render: Some(page), .. } if call.is_html_render() && page.url.is_none() => false,
            MessagePart::Tool { call, .. } => display_tool(call).is_none(),
            MessagePart::Reasoning { text, .. } => !text.trim().is_empty(),
            MessagePart::Text { text, .. } => !text.trim().is_empty() && reply_start.is_none_or(|start| ix < start),
            _ => false,
        };
        let first_work = parts.iter().enumerate().position(|(ix, p)| is_work(ix, p) && !hidden_call(parts, ix, false))?;
        let pick = |keep: &dyn Fn(usize, &MessagePart) -> bool| SessionMessageEntry {
            parts: parts.iter().enumerate().filter(|(ix, p)| keep(*ix, p) && !hidden_call(parts, *ix, false)).map(|(_, p)| p.clone()).collect(),
            ..entry.clone()
        };
        let before = pick(&|ix, p| ix < first_work && !is_work(ix, p));
        let work = pick(&|ix, p| is_work(ix, p));
        let after = pick(&|ix, p| ix > first_work && !is_work(ix, p));
        let mut groups = 0;
        let mut rows = if before.parts.is_empty() { Vec::new() } else { self.entry_rows(ctx, &before, first, prev, input, live_parts, &mut groups) };
        // One group per part at most: the groups after the fold have the same numbers open and closed.
        let mut after_groups = groups + work.parts.len();
        let gap = match (rows.is_empty(), first, prev) {
            (false, ..) => Gap::Block,
            (true, true, _) => Gap::First,
            (true, false, Some(MessageRole::User) | None) => Gap::Reply,
            (true, false, _) => Gap::Block,
        };
        let key = work_key(&entry.id);
        let open = self.expanded.contains(&row_key(&key));
        let worked_secs = entry.duration_ms.filter(|ms| *ms > 0).map(|ms| (ms / 1000).max(1));
        let header = self.work_header(ctx, &entry.id, &key, &work.parts, worked_secs, open);
        rows.push(Placed { core: Arc::new(header), gap });
        let settled = Some(MessageRole::Assistant);
        if open {
            rows.extend(self.entry_rows(ctx, &work, false, settled, input, live_parts, &mut groups));
        } else {
            for id in first_denials(&work.parts) {
                let core = denied_row(ctx, &format!("{}#{id}-denied", entry.id), &entry.id);
                rows.push(Placed { core: Arc::new(core), gap: Gap::Block });
            }
        }
        if !after.parts.is_empty() {
            rows.extend(self.entry_rows(ctx, &after, false, settled, input, live_parts, &mut after_groups));
        }
        Some(rows)
    }

    /// The visual an agent's own `visual` fence draws as. `None` leaves it code: another
    /// language, a script that does not load, or a fence the reply ended without closing.
    fn fence_visual(&mut self, pkey: &str, bi: usize, top: &TopBlock, code_row: &RowCore, text: &str, writing: bool) -> Option<RowCore> {
        let Block::CodeBlock { language: Some(language), code } = &top.block else {
            return None;
        };
        if !language.eq_ignore_ascii_case("visual") {
            return None;
        }
        let closed = fence_closed(text.get(top.range.clone())?);
        if !closed && !writing {
            return None;
        }
        let id = format!("b:{pkey}:{bi}");
        let slot = self.visual_slots.entry(id.clone()).or_insert_with(|| crate::visual::VisualSlot::fence(&id)).clone();
        slot.write(code, closed).then(|| RowCore {
            key: code_row.key,
            version: next_version(),
            kind: RowKind::Visual,
            entry_id: code_row.entry_id.clone(),
            content: Content::Visual(slot),
            copy_text: code_row.copy_text.clone(),
        })
    }

    pub(crate) fn text_blocks(&mut self, ctx: &mut Ctx, pkey: &str, text: &str, streaming: bool) -> Vec<(Arc<TopBlock>, Arc<RowCore>)> {
        let hash = quick_hash(text);
        let state = self.parts.entry(pkey.to_owned()).or_insert_with(|| PartState {
            parser: IncrementalParser::new(),
            source_len: usize::MAX,
            source_hash: 0,
            streaming,
            mentions: 0,
            files: None,
            blocks: Vec::new(),
            drawn: Vec::new(),
            chip_room: 0.0,
        });
        let mentions = ctx.mentions.clone().filter(|m| m.may_name(text));
        let msig = mentions.as_ref().map_or(0, |m| m.names_sig() ^ (ctx.named as u64) << 1);
        let same_room = state.chip_room == ctx.chip_room;
        let stands = |drawn: &Drawn, ctx: &Ctx| (same_room || !drawn.chips) && drawn.current(ctx.workspace.as_deref(), ctx.mentions.as_deref());
        let scope = self.file_scope.clone().filter(|_| !streaming);
        let files_same = scope.is_some() == state.files.is_some() && state.files.is_none_or(|rev| rev == u64::MAX || rev == self.known.rev);
        if state.source_len == text.len() && state.source_hash == hash && state.streaming == streaming && state.mentions == msig && files_same && state.drawn.iter().all(|d| stands(d, ctx)) {
            state.drawn.iter().for_each(|d| ctx.drawn.add(d));
            return state.blocks.clone();
        }
        let same = state.mentions == msig;
        state.mentions = msig;
        state.parser.set_text(text);
        state.source_len = text.len();
        state.source_hash = hash;
        state.streaming = streaming;
        let tree = if streaming { state.parser.display_tree() } else { state.parser.tree().clone() };
        let mut plans: Vec<FilePlan> = Vec::with_capacity(tree.blocks.len());
        state.files = scope.as_ref().map(|_| u64::MAX);
        if let Some(scope) = &scope {
            let mut found: Vec<Option<(Option<Block>, Vec<super::files::Found>)>> = tree
                .blocks
                .iter()
                .map(|b| {
                    let (lead, items) = match super::files::items_of(&b.block) {
                        Some(items) => (None, items),
                        None => super::files::led(&b.block).map(|(lead, items)| (Some(lead), items))?,
                    };
                    state.files = Some(self.known.rev);
                    self.known.all(&items, scope).map(|files| (lead, files))
                })
                .collect();
            let mut i = 0;
            while i < found.len() {
                let Some((lead, mut files)) = found[i].take() else {
                    plans.push(FilePlan::Words);
                    i += 1;
                    continue;
                };
                let mut j = i + 1;
                while lead.is_none()
                    && let Some(Some((None, more))) = found.get(j)
                    && files.len() + more.len() <= super::files::MOST
                {
                    for f in more {
                        if !files.contains(f) {
                            files.push(f.clone());
                        }
                    }
                    j += 1;
                }
                plans.push(FilePlan::Card(lead, files));
                plans.extend((i + 1..j).map(|_| FilePlan::Merged));
                i = j;
            }
            if state.files != Some(u64::MAX) {
                self.file_entries.insert(pkey.split('#').next().unwrap_or("").to_owned());
            }
        }
        let mut next = Vec::with_capacity(tree.blocks.len());
        let mut all_drawn = Vec::with_capacity(tree.blocks.len());
        let outer = std::mem::take(&mut ctx.drawn);
        for (bi, block) in tree.blocks.iter().enumerate() {
            let copy = text.get(block.range.clone()).unwrap_or("").trim_end();
            let plan = plans.get(bi).unwrap_or(&FilePlan::Words);
            let reuse = state
                .blocks
                .get(bi)
                .filter(|(b, core)| same && (Arc::ptr_eq(b, block) || b.block == block.block) && core.copy_text == copy)
                .filter(|(_, core)| match (plan, &core.content) {
                    (FilePlan::Card(lead, files), Content::Files(card)) => card.sig == super::files::sig(lead.is_some(), files, &self.known.cwd),
                    (FilePlan::Merged, Content::Merged) => true,
                    (FilePlan::Words, content) => !matches!(content, Content::Files(_) | Content::Merged),
                    _ => false,
                })
                .filter(|_| state.drawn.get(bi).is_some_and(|d| stands(d, ctx)))
                .map(|(_, core)| core.clone());
            if reuse.is_some() {
                ctx.drawn.clone_from(&state.drawn[bi]);
            }
            let card = match (&mentions, &block.block) {
                (Some(m), Block::Paragraph { runs }) if ctx.named => m.card_target(runs).map(|target| (m.clone(), target)),
                _ => None,
            };
            let core = reuse.unwrap_or_else(|| {
                let id = format!("{pkey}.{bi}");
                let entry_id = pkey.split('#').next().unwrap_or("");
                let filed = match (plan, &scope) {
                    (FilePlan::Card(lead, files), Some(scope)) => Some(Content::Files(super::files::card(ctx, lead.as_ref(), files, &scope.cwd))),
                    (FilePlan::Merged, _) => Some(Content::Merged),
                    _ => None,
                };
                if let Some(content) = filed {
                    return Arc::new(RowCore {
                        key: row_key(&id),
                        version: next_version(),
                        kind: RowKind::Markdown,
                        entry_id: Arc::from(entry_id),
                        content,
                        copy_text: copy.to_owned(),
                    });
                }
                if let Some((m, target)) = card
                    && let Some(core) = super::mentions::card_row(ctx, &id, entry_id, copy, &target, &m)
                {
                    ctx.drawn.kid(&target, &m);
                    return Arc::new(core);
                }
                // Each block is its own row: its formulas share one budget.
                ctx.math_area = 0.0;
                let content = prepare_block(ctx, &block.block, 0, false);
                Arc::new(RowCore {
                    key: row_key(&id),
                    version: next_version(),
                    kind: RowKind::Markdown,
                    entry_id: Arc::from(pkey.split('#').next().unwrap_or("")),
                    content: Content::Block(content),
                    copy_text: copy.to_owned(),
                })
            });
            next.push((block.clone(), core));
            all_drawn.push(std::mem::take(&mut ctx.drawn));
        }
        ctx.drawn = outer;
        all_drawn.iter().for_each(|d| ctx.drawn.add(d));
        state.drawn = all_drawn;
        state.chip_room = ctx.chip_room;
        state.blocks = next.clone();
        next
    }

    /// An agent's page, under the name of its thread when that is another.
    #[allow(clippy::too_many_arguments)]
    fn page_rows(
        &mut self,
        ctx: &mut Ctx,
        rows: &mut Vec<Placed>,
        entry: &SessionMessageEntry,
        part: &MessagePart,
        streaming: bool,
        part_id: &str,
        page: &zeron_proto::html_render::HtmlRenderRef,
        gap: Gap,
        workspace: Option<&WorkspaceSnapshot>,
    ) {
        let mut gap = gap;
        if let Some(from) = &page.from {
            let id = format!("{part_id}-from");
            let core = self.keep(ctx, streaming, &id, &[part], false, |_, ctx| page_caption(ctx, &entry.id, &id, "From", from, "", workspace));
            rows.push(Placed { core, gap });
            gap = Gap::Flush;
        }
        let core = self.keep(ctx, streaming, part_id, &[part], false, |this, ctx| this.html_row(ctx, entry, part_id, page));
        rows.push(Placed { core, gap });
    }

    fn html_row(&mut self, ctx: &mut Ctx, entry: &SessionMessageEntry, part_id: &str, page: &zeron_proto::html_render::HtmlRenderRef) -> RowCore {
        let id = format!("{}#html-{part_id}", entry.id);
        let key = row_key(&id);
        let slot = match self.html_slots.get(&id) {
            Some(slot) if slot.same_page(&entry.device_id, page) => slot.clone(),
            _ => {
                let slot = super::html::HtmlSlot::new(id.clone(), &entry.device_id, page);
                self.html_slots.insert(id, slot.clone());
                slot
            }
        };
        RowCore {
            key,
            version: next_version(),
            kind: RowKind::Html,
            entry_id: Arc::from(entry.id.as_str()),
            content: Content::Html(super::html::html_row(ctx, slot, &page.title, page.closed)),
            copy_text: page.title.clone(),
        }
    }

    /// A message this chat's agent sent another (`send_message`): one line
    /// naming the recipient. Faded while sending; a failed send says so.
    #[allow(clippy::too_many_arguments)]
    fn outgoing_row(
        &mut self,
        ctx: &mut Ctx,
        entry_id: &str,
        part_id: &str,
        message: &zeron_proto::agent_messages::OutgoingMessage,
        pending: bool,
        failed: bool,
        workspace: Option<&WorkspaceSnapshot>,
    ) -> RowCore {
        let (title, harness, id) = recipient_chat(&message.chat, workspace);
        let lead = if failed { "Couldn't message" } else { "Message to" };
        RowCore {
            key: row_key(&format!("{entry_id}#{part_id}")),
            version: next_version(),
            kind: RowKind::Markdown,
            entry_id: Arc::from(entry_id),
            content: Content::Caption { text: chat_caption(ctx, lead, &title, harness.as_deref(), id.as_deref()), pending },
            copy_text: format!("{lead} {title}"),
        }
    }

    fn user_row(&mut self, ctx: &mut Ctx, id: &str, content: &str, pending: bool, workspace: Option<&WorkspaceSnapshot>) -> RowCore {
        let key = row_key(&format!("{id}#u"));
        let (sender, content) = match zeron_proto::agent_messages::agent_message_sender(content) {
            Some((sender, body)) => (Some(sender_caption(ctx, "Message from", &sender, workspace)), body),
            None => (None, content),
        };
        let (sender, content) = match zeron_proto::agent_messages::forwarded(content) {
            Some(forward) => (Some(sender_caption(ctx, "Forwarded by", &forward.by, workspace)), forward.message),
            None => (sender, content),
        };
        let (body, from_visual) = crate::visual::label::split(content);
        let sender = from_visual.map(|title| visual_caption(ctx, title)).or(sender);
        // Shared parser: strips the image trailer *and* hidden Appshot context.
        let mut parsed = zeron_client::attachments::parse_user_message(content);
        let (rest, badges) = zeron_proto::badges::split(&parsed.text);
        // Picks on an agent's page read as chips; the open pages' note is the agent's alone.
        let (rest, picked) = zeron_proto::html_render::extract_picks(&rest);
        let (badges, picked) = if from_visual.is_some() {
            // An agent wrote these words: they show as written and attach nothing.
            parsed.text = body.to_owned();
            parsed.images.clear();
            Default::default()
        } else {
            parsed.text = rest;
            (badges, picked)
        };
        let (size, lh) = TYPE.body;
        let style = ctx.typo.style(Family::Sans, Weight::Regular, false, size);
        let lh = ctx.typo.px(lh);
        // Chips stand in for their attachments (as on the desktop): those
        // leave the strip, and an image or pasted-text chip opens its upload on tap.
        let mentions = zeron_proto::attachment_mentions::attachment_mentions(&parsed.text);
        let chipped = |path: &str| mentions.iter().any(|mention| mention.names_attachment(path));
        let previews: Vec<(u32, bool, String)> = mentions
            .iter()
            .filter_map(|mention| {
                let upload = parsed.images.iter().find(|image| mention.names_attachment(&image.path))?;
                Some((mention.index, mention.is_image, preview_link(&upload.path)?))
            })
            .collect();
        let trimmed = parsed.text.trim();
        let tree = user_chips(trimmed, &previews, None).iter().all(|chip| chip.chat.is_some()).then(|| zeron_markdown::parser::user_markdown(trimmed)).flatten();
        ctx.math_area = 0.0;
        let md = tree.map_or_else(Vec::new, |tree| tree.blocks.iter().map(|top| prepare_block(ctx, &top.block, 0, false)).collect());
        let text = prepare_user_text(ctx, trimmed, style, lh, &previews);
        // Copied text reads attachment chips as their plain label.
        let body = zeron_proto::attachment_mentions::attachment_mention_prompt(&parsed.text);
        let (msize, mlh) = TYPE.small;
        let mstyle = ctx.typo.style(Family::Sans, Weight::Medium, false, msize);
        let (images, others): (Vec<_>, Vec<_>) = parsed
            .images
            .into_iter()
            .filter(|i| !chipped(&i.path))
            .partition(|i| zeron_proto::attachment_mentions::is_image_path(&i.path));
        let images = images.into_iter().map(|i| i.path).collect();
        let files = others
            .iter()
            .map(|f| {
                let name = zeron_proto::attachment_mentions::attachment_display_name(&f.path);
                match zeron_proto::attachment_mentions::pasted_text_index_from_name(&f.path) {
                    Some(index) => (
                        file_icon_asset(name),
                        zeron_proto::attachment_mentions::pasted_text_pill_label(index, None),
                        preview_link(&f.path),
                    ),
                    None => (file_icon_asset(name), name.to_owned(), None),
                }
            })
            .map(|(icon, name, open)| (icon, prepare_plain(ctx, &name, mstyle, ctx.typo.px(mlh), ColorRole::Text, WhiteSpace::Pre), open))
            .collect();
        let mut badges: Vec<UserBadge> = badges
            .into_iter()
            .map(|badge| UserBadge {
                icon: badge_icon(badge.kind),
                label: prepare_plain(ctx, &badge.label, mstyle, ctx.typo.px(mlh), ColorRole::TextSecondary, WhiteSpace::Pre),
                title: badge.label,
                details: badge.details,
            })
            .collect();
        for (card, picks) in picked {
            for pick in picks {
                let label = match &pick.group {
                    Some(_) => format!("{} · {}", pick.code, pick.label),
                    None => pick.label.clone(),
                };
                badges.push(UserBadge {
                    icon: "checkmark.circle",
                    label: prepare_plain(ctx, &label, mstyle, ctx.typo.px(mlh), ColorRole::TextSecondary, WhiteSpace::Pre),
                    title: label,
                    details: vec![zeron_proto::badges::BadgeDetail { location: card.clone(), tag: pick.group, body: pick.label }],
                });
            }
        }
        let expanded = self.expanded.contains(&key);
        let more = prepare_plain(
            ctx,
            if expanded { "Show less" } else { "Show more" },
            mstyle,
            ctx.typo.px(mlh),
            ColorRole::TextSecondary,
            WhiteSpace::Pre,
        );
        RowCore {
            key,
            version: next_version(),
            kind: RowKind::User,
            entry_id: Arc::from(id),
            content: Content::User(UserBubble {
                sender,
                text,
                md,
                images,
                files,
                pending,
                expanded,
                more,
                badges,
            }),
            copy_text: body,
        }
    }

}

/// The title a `show_visual` call gives, empty while it is still coming.
fn show_visual_title(call: &zeron_proto::ToolCall) -> Option<&str> {
    use zeron_proto::ToolCall;
    let input = match call {
        ToolCall::Mcp { server, tool, input } if server == "zeron" && tool == "show_visual" => input,
        ToolCall::Unknown { name, input } if matches!(name.as_str(), "zeron_show_visual" | "mcp__zeron__show_visual" | "zeron/show_visual") => input,
        _ => return None,
    };
    Some(input.as_ref().and_then(|i| i.get("title")?.as_str()).map_or("", str::trim))
}

fn badge_icon(kind: zeron_proto::badges::BadgeKind) -> &'static str {
    use zeron_proto::badges::BadgeKind;
    match kind {
        BadgeKind::PullRequest => "arrow.triangle.pull",
        BadgeKind::Comments => "bubble.left",
        BadgeKind::Terminal | BadgeKind::Selection => "text.quote",
    }
}

/// One chip in a sent prompt: its source range, label and icon, and for an
/// image or pasted-text chip the link that opens its upload.
struct UserChip {
    range: std::ops::Range<usize>,
    label: String,
    icon: String,
    open: Option<String>,
    chat: Option<String>,
    /// The chip read aloud, and as the plain text it stands for.
    says: String,
}

/// The link an image or pasted text opens: the host attachment ref,
/// percent-encoded. Other files have no preview.
fn preview_link(reference: &str) -> Option<String> {
    let kind = if zeron_proto::attachment_mentions::is_image_path(reference) {
        "image"
    } else if zeron_proto::attachment_mentions::pasted_text_index_from_name(reference).is_some() {
        "text"
    } else {
        return None;
    };
    let mut out = format!("zeron-preview://{kind}?ref=");
    for byte in reference.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

/// The chips a sent prompt's canonical links read as, like the desktop's:
/// files and folders (`zeron-file:`), skills and commands (`zeron-invoke:`),
/// and attachments (`zeron-image:` / `zeron-attachment:`), in text order.
/// `previews` pairs chip numbers with the preview links of their uploads.
fn user_chips(body: &str, previews: &[(u32, bool, String)], workspace: Option<&WorkspaceSnapshot>) -> Vec<UserChip> {
    let mut chips: Vec<UserChip> = zeron_proto::file_mentions::file_mention_links(body)
        .into_iter()
        .map(|link| UserChip {
            icon: if link.is_dir { "fileicon-folders-folder".to_owned() } else { file_icon_asset(&link.path) },
            range: link.range,
            says: format!("@{}", link.basename),
            label: link.basename,
            open: None,
            chat: None,
        })
        .collect();
    chips.extend(zeron_proto::chat_mentions::chat_links(body).into_iter().map(|link| UserChip {
        range: link.range,
        icon: super::mentions::chat_mark(workspace, &link.chat_id),
        open: Some(super::strip::chat_link(&link.chat_id)),
        says: format!("{}, thread", link.title),
        label: link.title,
        chat: Some(link.chat_id),
    }));
    chips.extend(zeron_proto::invocation::invocation_links(body).into_iter().map(|(range, invocation)| UserChip {
        range,
        says: format!("{}{}", invocation.prefix(), invocation.name()),
        label: invocation.name().to_owned(),
        icon: if invocation.prefix() == '/' { "command" } else { "wand.and.stars" }.to_owned(),
        open: None,
        chat: None,
    }));
    chips.extend(zeron_proto::attachment_mentions::attachment_mentions(body).into_iter().map(|mention| UserChip {
        range: mention.range,
        chat: None,
        says: mention.label.clone(),
        icon: if mention.is_image || zeron_proto::attachment_mentions::is_image_path(&mention.label) {
            "photo".to_owned()
        } else {
            file_icon_asset(&mention.label)
        },
        open: previews
            .iter()
            .find(|(index, is_image, _)| *is_image == mention.is_image && *index == mention.index)
            .map(|(_, _, link)| link.clone()),
        label: match zeron_proto::attachment_mentions::pasted_text_index_from_name(&mention.label) {
            Some(index) if !mention.is_image => zeron_proto::attachment_mentions::pasted_text_pill_label(index, None),
            _ => mention.label,
        },
    }));
    chips.sort_by_key(|chip| chip.range.start);
    let mut end = 0;
    chips.retain(|chip| {
        let keep = chip.range.start >= end;
        if keep {
            end = chip.range.end;
        }
        keep
    });
    chips
}

pub(crate) struct DraftChip {
    pub range: std::ops::Range<usize>,
    pub label: String,
    pub icon: String,
    pub says: String,
}

pub(crate) fn draft_chips(text: &str, workspace: &WorkspaceSnapshot) -> Vec<DraftChip> {
    user_chips(text, &[], Some(workspace))
        .into_iter()
        .map(|chip| DraftChip { range: chip.range, label: chip.label, icon: chip.icon, says: chip.says })
        .collect()
}

/// User prompt text with its canonical links shown as atomic chips: the
/// desktop's soft pill with an icon well, the label in the body font.
fn prepare_user_text(ctx: &mut Ctx, body: &str, style: super::style::Resolved, lh: f32, previews: &[(u32, bool, String)]) -> PText {
    let chips = user_chips(body, previews, ctx.workspace.as_deref());
    if chips.is_empty() {
        return prepare_plain(ctx, body, style, lh, ColorRole::Text, WhiteSpace::PreWrap);
    }
    let chip_h = lh - ctx.typo.px(4.0);
    let chip_pad = (1.0 + (chip_h - 2.0) + ctx.typo.px(5.0), ctx.typo.px(6.0));
    let mut text = String::with_capacity(body.len());
    let mut spans = Vec::new();
    let mut paints = Vec::new();
    let mut badges = Vec::new();
    let mut links = Vec::new();
    let mut at = 0;
    let mut push = |text: &mut String, piece: &str, pad: (f32, f32), atomic: bool, link: Option<u16>| {
        if piece.is_empty() {
            return None;
        }
        let start = text.len();
        text.push_str(piece);
        spans.push(zeron_text::Span {
            range: start..text.len(),
            style: style.id,
            pad_start: pad.0,
            pad_end: pad.1,
            atomic,
            inline_box: None,
        });
        paints.push(super::markdown::SpanPaint {
            color: ColorRole::Text,
            decoration: super::display::Decoration::None,
            link,
            chip: false,
        });
        Some(spans.len() - 1)
    };
    for chip in chips {
        push(&mut text, &body[at..chip.range.start], (0.0, 0.0), false, None);
        let link = chip.open.map(|url| {
            links.push(url);
            (links.len() - 1) as u16
        });
        if let Some(id) = chip.chat {
            ctx.drawn.marks.push((id, chip.icon.clone()));
        }
        let label = super::markdown::chip_label(ctx, &chip.label, style, chip_pad.0 + chip_pad.1);
        if let Some(span) = push(&mut text, &label, chip_pad, true, link) {
            badges.push((span, chip.icon, None));
        }
        at = chip.range.end;
    }
    push(&mut text, &body[at..], (0.0, 0.0), false, None);
    let p = zeron_text::prepare(
        &ctx.typo.book,
        ctx.cache,
        &text,
        &spans,
        &zeron_text::PrepareOptions {
            white_space: WhiteSpace::PreWrap,
            overflow_wrap: zeron_text::OverflowWrap::Anywhere,
            ..Default::default()
        },
    );
    PText {
        p,
        lh,
        base: super::style::baseline(lh, style),
        paints,
        links,
        chip: ((lh - chip_h) / 2.0, chip_h),
        badges,
        marks: Vec::new(),
        math: Vec::new(),
    }
}

fn is_agent_call(call: &zeron_proto::ToolCall) -> bool {
    call.is_subagent_spawn() || call.is_delegate_task()
}

pub(super) fn controls(part: &MessagePart) -> bool {
    matches!(part, MessagePart::Tool { call, .. } if computer_call(call).is_some())
}

fn first_denials(parts: &[MessagePart]) -> Vec<&str> {
    let mut tools = HashSet::new();
    parts
        .iter()
        .filter_map(|part| match part {
            MessagePart::Tool { id, call, is_error, output, .. } => computer_call(call)
                .filter(|computer| is_control_denied(*is_error, output.as_deref()) && tools.insert(computer.tool))
                .map(|_| id.as_str()),
            _ => None,
        })
        .collect()
}

/// Desktop `ToolGenus`: agents and device calls never share a group with
/// ordinary tools.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Genus {
    Agent,
    Browser,
    Computer,
    Device,
    Other,
}

impl Genus {
    fn of(call: &zeron_proto::ToolCall) -> Self {
        if is_agent_call(call) {
            Genus::Agent
        } else if let Some(computer) = computer_call(call) {
            if computer.tool == BROWSER_TOOL { Genus::Browser } else { Genus::Computer }
        } else if zeron_proto::device_tools::device_call(call).is_some() {
            Genus::Device
        } else {
            Genus::Other
        }
    }
}

pub(crate) fn chip_row(ctx: &mut Ctx, entry_id: &str, part_id: &str, icon: &'static str, color: ColorRole, text: &str, white_space: WhiteSpace) -> RowCore {
    let (size, lh) = TYPE.small;
    let style = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let lh = ctx.typo.px(lh);
    RowCore {
        key: row_key(&format!("{entry_id}#{part_id}")),
        version: next_version(),
        kind: RowKind::Chip,
        entry_id: Arc::from(entry_id),
        content: Content::Chip(Chip {
            icon,
            color,
            text: prepare_plain(ctx, text, style, lh, if color == ColorRole::Danger { ColorRole::Danger } else { ColorRole::TextSecondary }, white_space),
        }),
        copy_text: text.to_owned(),
    }
}

/// An approval's line while it waits: its command in the box code has in prose, one of several lines in `asked_code_row`.
fn asked_row(ctx: &mut Ctx, entry_id: &str, part_id: &str, words: &str, command: &str) -> RowCore {
    let lead = words.split('`').next().unwrap_or_default();
    let mut runs = vec![InlineRun { text: lead.to_owned(), style: InlineStyle::default() }];
    if !command.contains('\n') {
        runs.push(InlineRun { text: command.to_owned(), style: InlineStyle { code: true, ..InlineStyle::default() } });
    }
    RowCore {
        key: row_key(&format!("{entry_id}#{part_id}")),
        version: next_version(),
        kind: RowKind::Chip,
        entry_id: Arc::from(entry_id),
        content: Content::Chip(Chip {
            icon: "questionmark.bubble",
            color: ColorRole::Accent,
            text: prepare_runs(ctx, &runs, TextKind::Asked, true),
        }),
        copy_text: words.to_owned(),
    }
}

fn asked_code_row(ctx: &mut Ctx, entry_id: &str, part_id: &str, command: &str) -> RowCore {
    let block = Block::CodeBlock { language: None, code: command.to_owned() };
    RowCore {
        key: row_key(&format!("{entry_id}#{part_id}.command")),
        version: next_version(),
        kind: RowKind::Markdown,
        entry_id: Arc::from(entry_id),
        content: Content::Block(prepare_block(ctx, &block, 0, false)),
        copy_text: command.to_owned(),
    }
}

fn error_notice_row(ctx: &mut Ctx, entry_id: &str, part_id: &str, message: &str) -> RowCore {
    let (size, lh) = TYPE.small;
    let style = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let lh = ctx.typo.px(lh);
    let action = zeron_proto::run_errors::provider_problem(message).map(|problem| ("sign-in", problem.action_label()));
    RowCore {
        key: row_key(&format!("{entry_id}#{part_id}")),
        version: next_version(),
        kind: RowKind::Notice,
        entry_id: Arc::from(entry_id),
        content: Content::Notice(Notice {
            text: prepare_plain(ctx, message, style, lh, ColorRole::DangerSoft, WhiteSpace::Normal),
            action,
        }),
        copy_text: message.to_owned(),
    }
}

fn delegated_lead(kind: zeron_proto::delegation::DelegatingKind, failed: bool) -> &'static str {
    use zeron_proto::delegation::DelegatingKind;
    match (kind, failed) {
        (DelegatingKind::Subagents, false) => "Delegated to",
        (DelegatingKind::Subagents, true) => "Couldn't delegate to",
        (DelegatingKind::Chats, false) => "Started",
        (DelegatingKind::Chats, true) => "Couldn't start",
        (DelegatingKind::Message, false) => "Message to",
        (DelegatingKind::Message, true) => "Couldn't message",
    }
}

#[allow(clippy::too_many_arguments)]
fn delegated_row_core(
    ctx: &mut Ctx,
    entry_id: &str,
    part: &str,
    lead: &str,
    chat: Option<&String>,
    one: &zeron_proto::delegation::Delegating,
    pending: bool,
    workspace: Option<&WorkspaceSnapshot>,
) -> RowCore {
    let listed = chat.map(|chat| recipient_chat(chat, workspace));
    let opens = listed.as_ref().and_then(|(_, _, id)| id.clone());
    let called = one.title.clone();
    let (title, harness) = match listed {
        Some((title, harness, Some(_))) => (title, harness),
        _ => (called.unwrap_or_else(|| "a subagent".into()), one.harness.clone()),
    };
    let note = opens.as_deref().and_then(|id| delegated_state(id, workspace));
    let copy = match note {
        Some((word, _)) => format!("{lead} {title} · {word}"),
        None => format!("{lead} {title}"),
    };
    RowCore {
        key: row_key(&format!("{entry_id}#{part}")),
        version: next_version(),
        kind: RowKind::Markdown,
        entry_id: Arc::from(entry_id),
        content: Content::Caption {
            text: chat_caption_with(ctx, lead, &title, harness.as_deref(), opens.as_deref(), note),
            pending,
        },
        copy_text: copy,
    }
}

fn picked_codes(from: &zeron_proto::html_render::PageFrom) -> String {
    from.sent.iter().map(|pick| pick.code.as_str()).collect::<Vec<_>>().join(", ")
}

/// `From [mark] Thread`: the thread a page belongs to, which a tap opens at that page.
fn page_caption(
    ctx: &mut Ctx,
    entry_id: &str,
    part: &str,
    lead: &str,
    from: &zeron_proto::html_render::PageFrom,
    note: &str,
    workspace: Option<&WorkspaceSnapshot>,
) -> RowCore {
    let (title, harness, listed) = recipient_chat(&from.chat, workspace);
    let title = if listed.is_some() { title } else { from.name.clone() };
    let open = listed.map(|id| format!("{id}&entry={}&page={}", from.entry, from.part));
    let copy = if note.is_empty() { format!("{lead} {title}") } else { format!("{lead} {title} · {note}") };
    RowCore {
        key: row_key(&format!("{entry_id}#{part}")),
        version: next_version(),
        kind: RowKind::Markdown,
        entry_id: Arc::from(entry_id),
        content: Content::Caption {
            text: chat_caption_with(ctx, lead, &title, harness.as_deref(), open.as_deref(), (!note.is_empty()).then_some((note, ColorRole::TextTertiary))),
            pending: false,
        },
        copy_text: copy,
    }
}

pub(super) fn delegated_state(chat: &str, workspace: Option<&WorkspaceSnapshot>) -> Option<(&'static str, ColorRole)> {
    let row = workspace?.session(chat)?;
    match row.indicator {
        zeron_proto::ChatIndicator::Working | zeron_proto::ChatIndicator::Waiting => Some(("Working", ColorRole::TextTertiary)),
        zeron_proto::ChatIndicator::AwaitingInput => Some(("Needs you", ColorRole::Warning)),
        zeron_proto::ChatIndicator::Errored => Some(("Failed", ColorRole::Danger)),
        zeron_proto::ChatIndicator::Completed | zeron_proto::ChatIndicator::Idle => None,
    }
}

pub(super) fn sender_chat(sender: &zeron_proto::agent_messages::AgentSender, workspace: Option<&WorkspaceSnapshot>) -> (String, Option<String>, bool) {
    let row = workspace.and_then(|ws| ws.session(&sender.chat_id));
    let title = row
        .filter(|row| row.has_title)
        .map(|row| row.title.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| sender.title.clone());
    (title, row.and_then(|row| row.harness.clone()).filter(|h| !h.is_empty()), row.is_some())
}

pub(super) fn recipient_chat(key: &str, workspace: Option<&WorkspaceSnapshot>) -> (String, Option<String>, Option<String>) {
    let row = workspace.and_then(|ws| {
        if let Some(row) = ws.session(key.trim()) {
            return Some(row);
        }
        let chats: Vec<(&str, Option<&str>)> = ws
            .sessions
            .values()
            .map(|row| (row.id.as_str(), row.has_title.then_some(row.title.as_str())))
            .collect();
        ws.session(zeron_proto::agent_messages::resolve_chat_key(key, &chats)?)
    });
    let Some(row) = row else {
        return (key.split_whitespace().collect::<Vec<_>>().join(" "), None, None);
    };
    let title = Some(row.title.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|title| row.has_title && !title.is_empty())
        .unwrap_or_else(|| row.id.chars().take(8).collect());
    (title, row.harness.clone().filter(|h| !h.is_empty()), Some(row.id.clone()))
}

/// `Message from [mark] Chat`, the desktop's caption over an agent-sent
/// bubble: the sending chat's provider mark (a chat glyph when unknown) and
/// title, which opens that chat when the workspace lists it.
fn sender_caption(ctx: &mut Ctx, lead: &str, sender: &zeron_proto::agent_messages::AgentSender, workspace: Option<&WorkspaceSnapshot>) -> PText {
    let (title, harness, known) = sender_chat(sender, workspace);
    chat_caption(ctx, lead, &title, harness.as_deref(), known.then_some(sender.chat_id.as_str()))
}

fn visual_caption(ctx: &mut Ctx, title: &str) -> PText {
    let (size, lh) = TYPE.small;
    let style = ctx.typo.style(Family::Sans, Weight::Regular, false, size);
    let lh = ctx.typo.px(lh);
    let pad = ctx.typo.px(14.0) + 4.0;
    let text = format!("\u{2060}From {}", seams::single_line(title));
    let span = zeron_text::Span { range: 0..text.len(), style: style.id, pad_start: pad, pad_end: 0.0, atomic: false, inline_box: None };
    let options = zeron_text::PrepareOptions { white_space: WhiteSpace::Pre, ..Default::default() };
    PText {
        p: zeron_text::prepare(&ctx.typo.book, ctx.cache, &text, &[span], &options),
        lh,
        base: super::style::baseline(lh, style),
        paints: vec![super::markdown::SpanPaint { color: ColorRole::TextTertiary, decoration: super::display::Decoration::None, link: None, chip: false }],
        links: Vec::new(),
        chip: (0.0, 0.0),
        badges: Vec::new(),
        marks: vec![(0, "arrow.uturn.backward".to_owned())],
        math: Vec::new(),
    }
}

fn chat_caption(ctx: &mut Ctx, lead: &str, title: &str, harness: Option<&str>, open: Option<&str>) -> PText {
    chat_caption_with(ctx, lead, title, harness, open, None)
}

fn chat_caption_with(
    ctx: &mut Ctx,
    lead: &str,
    title: &str,
    harness: Option<&str>,
    open: Option<&str>,
    note: Option<(&str, ColorRole)>,
) -> PText {
    let (size, lh) = TYPE.small;
    let regular = ctx.typo.style(Family::Sans, Weight::Regular, false, size);
    let medium = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let lh = ctx.typo.px(lh);
    let mark = ctx.typo.px(14.0);
    let mut text = format!("{lead} \u{2060} {title}");
    let split = lead.len() + 1;
    let named = text.len();
    if let Some((word, _)) = note {
        text.push_str(" · ");
        text.push_str(word);
    }
    let mut spans = vec![
        zeron_text::Span { range: 0..split, style: regular.id, pad_start: 0.0, pad_end: 0.0, atomic: false, inline_box: None },
        zeron_text::Span { range: split..named, style: medium.id, pad_start: mark + 4.0, pad_end: 0.0, atomic: false, inline_box: None },
    ];
    if note.is_some() {
        spans.push(zeron_text::Span { range: named..text.len(), style: regular.id, pad_start: 0.0, pad_end: 0.0, atomic: false, inline_box: None });
    }
    let icon = harness.map_or_else(|| "bubble.left".to_owned(), |h| format!("brand:{h}"));
    let paint_in = |color, link| super::markdown::SpanPaint { color, decoration: super::display::Decoration::None, link, chip: false };
    let paint = |link| paint_in(ColorRole::TextSecondary, link);
    let mut paints = vec![paint(None), paint(open.map(|_| 0))];
    if let Some((_, ink)) = note {
        paints.push(paint_in(ink, None));
    }
    let p = zeron_text::prepare(
        &ctx.typo.book,
        ctx.cache,
        &text,
        &spans,
        &zeron_text::PrepareOptions { white_space: WhiteSpace::Pre, ..Default::default() },
    );
    PText {
        p,
        lh,
        base: super::style::baseline(lh, regular),
        paints,
        links: open.map(|id| format!("{OPEN_CHAT_SCHEME}://open?id={id}")).into_iter().collect(),
        chip: (0.0, 0.0),
        badges: Vec::new(),
        marks: vec![(1, icon)],
        math: Vec::new(),
    }
}

fn switch_row(ctx: &mut Ctx, entry_id: &str, part_id: &str, from: (&str, Option<&str>), to: (&str, Option<&str>)) -> RowCore {
    let (size, lh) = TYPE.small;
    let style = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let lh = ctx.typo.px(lh);
    let mark = ctx.typo.px(14.0);
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut marks = Vec::new();
    let mut push = |text: &mut String, piece: &str, harness: Option<&str>| {
        let start = text.len();
        text.push_str(if harness.is_some() { "\u{2060}" } else { piece });
        let pad = if harness.is_some() { mark + 4.0 } else { 0.0 };
        spans.push(zeron_text::Span { range: start..text.len(), style: style.id, pad_start: pad, pad_end: 0.0, atomic: harness.is_some(), inline_box: None });
        if let Some(harness) = harness {
            marks.push((spans.len() - 1, format!("brand:{harness}")));
        }
    };
    push(&mut text, "Switched from ", None);
    push(&mut text, from.0, from.1.filter(|h| !h.is_empty()));
    push(&mut text, " to ", None);
    push(&mut text, to.0, to.1.filter(|h| !h.is_empty()));
    let paints = spans
        .iter()
        .map(|_| super::markdown::SpanPaint { color: ColorRole::TextSecondary, decoration: super::display::Decoration::None, link: None, chip: false })
        .collect();
    let p = zeron_text::prepare(
        &ctx.typo.book,
        ctx.cache,
        &text,
        &spans,
        &zeron_text::PrepareOptions { white_space: WhiteSpace::Normal, overflow_wrap: zeron_text::OverflowWrap::Anywhere, ..Default::default() },
    );
    let copy_text = format!("Switched from {} to {}", from.0, to.0);
    RowCore {
        key: row_key(&format!("{entry_id}#{part_id}")),
        version: next_version(),
        kind: RowKind::Chip,
        entry_id: Arc::from(entry_id),
        content: Content::Chip(Chip {
            icon: "arrow.left.arrow.right",
            color: ColorRole::TextTertiary,
            text: PText { p, lh, base: super::style::baseline(lh, style), paints, links: Vec::new(), chip: (0.0, 0.0), badges: Vec::new(), marks, math: Vec::new() },
        }),
        copy_text,
    }
}

pub(crate) fn column_width(px: Px, width: f32) -> f32 {
    use geom::*;
    (width - px.v(MARGIN_X) * 2.0).clamp(40.0, px.v(READING_WIDTH))
}

/// Whether a fenced block's source ends with the line that closes it.
fn fence_closed(source: &str) -> bool {
    let mut lines = source.trim().lines();
    let (Some(open), Some(last)) = (lines.next(), lines.next_back()) else {
        return false;
    };
    let open = open.trim_start();
    let Some(mark) = open.chars().next() else {
        return false;
    };
    let width = open.chars().take_while(|c| *c == mark).count();
    let last = last.trim();
    last.chars().all(|c| c == mark) && last.chars().count() >= width
}

pub(crate) fn place_row(
    core: &RowCore,
    gap: Gap,
    px: Px,
    width: f32,
    visual: Option<f32>,
    mut out: Option<&mut DisplayBuilder>,
) -> f32 {
    use geom::*;
    let margin = px.v(MARGIN_X);
    let cw = column_width(px, width);
    let x = ((width - cw) / 2.0).max(margin).floor();
    let top = gap.px(px);
    let body = match &core.content {
        Content::Block(b) => place(b, px, x, top, cw, out),
        Content::User(u) => place_user(u, px, x, top, cw, out),
        Content::Tools(t) => place_tools(t, px, x, top, cw, out),
        Content::Chip(c) => {
            let h = px.v(CHIP_LINE);
            if let Some(out) = out.as_deref_mut() {
                let s = px.v(16.0);
                out.widget(
                    WidgetKind::Icon { name: c.icon.into(), color: c.color },
                    (x, top + (c.text.lh - s) / 2.0 + px.v(4.0), s, s),
                    None,
                );
            }
            let th = place_text(&c.text, x + px.v(24.0), top + px.v(4.0), cw - px.v(24.0), out);
            h.max(th + px.v(8.0))
        }
        Content::Caption { text, pending } => {
            if let Some(out) = out.as_deref_mut() {
                let w = text.p.max_content_width().ceil().min(cw);
                let first = out.runs.len();
                place_text_lines(text, x, top, w, 1, px, out);
                if *pending {
                    for r in &mut out.runs[first..] {
                        r.color = ColorRole::TextTertiary;
                    }
                }
            }
            text.lh
        }
        Content::Notice(n) => {
            let pad = px.v(NOTICE_PAD);
            let icon = px.v(16.0);
            let gap = px.v(10.0);
            let text_x = x + pad + icon + gap;
            let button = n.action.map(|_| (px.v(NOTICE_BUTTON_W), px.v(NOTICE_BUTTON)));
            let trailing = button.map_or(0.0, |(w, _)| w + gap);
            let text_w = (cw - (text_x - x) - pad - trailing).max(px.v(40.0));
            let th = place_text(&n.text, text_x, top + pad, text_w, None);
            let body = button.map_or(th, |(_, bh)| th.max(bh));
            let h = body + pad * 2.0;
            let text_y = top + pad + (body - th) / 2.0;
            if let Some(out) = out.as_deref_mut() {
                out.fill(x, top, cw, h, px.v(14.0), ColorRole::DangerWash);
                out.widget(
                    WidgetKind::Icon { name: "exclamationmark.triangle.fill".into(), color: ColorRole::DangerSoft },
                    (x + pad, text_y + (n.text.lh - icon) / 2.0, icon, icon),
                    None,
                );
            }
            place_text(&n.text, text_x, text_y, text_w, out.as_deref_mut());
            if let (Some((action, label)), Some((bw, bh)), Some(out)) = (n.action, button, out) {
                out.widget(
                    WidgetKind::Action { action: action.into(), label: label.into() },
                    (x + cw - pad - bw, top + pad + (body - bh) / 2.0, bw, bh),
                    None,
                );
            }
            h
        }
        Content::Image { reference } => {
            let side = px.v(IMAGE).min(cw);
            if let Some(out) = out {
                out.fill(x, top, side, side, px.v(14.0), ColorRole::ChipBackground);
                out.widget(WidgetKind::Image { reference: reference.clone() }, (x, top, side, side), None);
            }
            side
        }
        Content::Card(card) => place_card(card, px, x, top, cw, out),
        Content::Command(card) => super::command_cards::place_command_card(card, px, x, top, cw, out),
        Content::Strip(strip) => place_strip(strip, px, x, top, cw, out),
        Content::Mention(card) => super::mentions::place_card(card, px, x, top, cw, out),
        Content::Files(card) => super::files::place_card(card, px, x, top, cw, out),
        Content::Merged => 0.0,
        Content::Lines(l) => super::document::place_lines(l, px, x, top, cw, out),
        Content::Control(row) => super::control::place_control(row, px, x, top, cw, out),
        Content::Html(row) => super::html::place_html(row, visual.unwrap_or_else(|| row.slot.snapshot(cw).1), px, x, top, cw, out),
        Content::Visual(slot) => {
            let h = visual.unwrap_or(px.v(VISUAL_LOADING));
            if let Some(out) = out {
                out.widget(WidgetKind::Visual { id: slot.id.clone() }, (x, top, cw, h), None);
            }
            h
        }
        Content::Working {
            since_ms,
            word,
            rate,
            divider,
        } => {
            let h = px.v(WORKING);
            if let Some(out) = out {
                out.widget(
                    WidgetKind::Working {
                        since_ms: *since_ms,
                        word: word.clone(),
                        rate: rate.map(|rate| format!("· {rate} tok/s")),
                        divider: *divider,
                    },
                    (x, top, cw, h),
                    None,
                );
            }
            h
        }
    };
    top + body
}

fn command_payload(entry: &SessionMessageEntry) -> Option<&str> {
    entry
        .parts
        .iter()
        .filter_map(|p| match p {
            MessagePart::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .skip(1)
        .last()
}

/// Draw at most `max_lines` of `t`; returns the drawn height. Overflow
/// fades instead of cutting: a one-line slot keeps the line unwrapped and
/// fades it out at the slot's right edge; a multi-line slot fades its last
/// visible line downward.
pub(crate) fn place_text_lines(t: &PText, x: f32, y: f32, width: f32, max_lines: usize, px: Px, out: &mut DisplayBuilder) -> f32 {
    let runs_before = out.runs.len();
    if max_lines == 1 && t.p.max_content_width() > width {
        place_text(t, x, y, t.p.max_content_width() + 1.0, Some(out));
        let limit = x + width;
        let first_baseline = y + t.base;
        let mut i = runs_before;
        while i < out.runs.len() {
            let r = &out.runs[i];
            if r.x >= limit || r.baseline > first_baseline + 0.5 {
                out.runs.remove(i);
            } else {
                i += 1;
            }
        }
        out.links.retain(|l| l.x < limit && l.y < y + t.lh);
        let fw = px.v(geom::FADE).min(width);
        out.fade(limit - fw, y, fw, t.lh, FadeEdge::Trailing);
        return t.lh;
    }
    let h = place_text(t, x, y, width, Some(out));
    let limit = y + max_lines as f32 * t.lh;
    // The height is summed from `y`, so a text that just fits can come out a hair over.
    if h > max_lines as f32 * t.lh + 0.5 {
        out.runs.truncate(runs_before + out.runs[runs_before..].iter().take_while(|r: &&TextRun| r.baseline < limit).count());
        out.links.retain(|l| l.y < limit);
        out.fade(x, limit - t.lh, width, t.lh, FadeEdge::Bottom);
        return max_lines as f32 * t.lh;
    }
    h
}

fn place_user(u: &UserBubble, px: Px, x: f32, y: f32, cw: f32, out: Option<&mut DisplayBuilder>) -> f32 {
    use geom::*;
    let pad_x = px.v(BUBBLE_PAD_X);
    let pad_y = px.v(BUBBLE_PAD_Y);
    let max_w = (cw * 0.86).max(cw - px.v(56.0)).min(cw);
    let text_w = (max_w - pad_x * 2.0).max(20.0);
    let md_h = (!u.md.is_empty()).then(|| place_stack(&u.md, px, 0.0, 0.0, text_w, PARA_GAP, None));
    let stats = u.text.p.stats(text_w);
    let folds = md_h.is_none() && stats.line_count > BUBBLE_FOLD_LINES;
    let shown = if folds && !u.expanded { BUBBLE_FOLD_SHOW } else { stats.line_count };
    let text_h = md_h.unwrap_or(shown as f32 * u.text.lh);
    let more_h = if folds { u.more.lh + px.v(4.0) } else { 0.0 };
    let bubble_w = if folds || md_h.is_some() { max_w } else { stats.max_line_width.ceil() + pad_x * 2.0 };
    let bubble_h = if md_h.is_none() && stats.line_count == 0 { 0.0 } else { text_h + more_h + pad_y * 2.0 };
    let side = px.v(THUMB);
    let gap = px.v(6.0);
    let pill_h = px.v(FILE_PILL);
    let files_y = if u.images.is_empty() { 0.0 } else { side + gap };
    let attach_h = (files_y + u.files.len() as f32 * (pill_h + gap) - gap).max(0.0);
    let badge_h = px.v(BADGE);
    let badge_rows = badge_rows(u, px, max_w);
    let badges_h = (badge_rows.len() as f32 * (badge_h + gap) - gap).max(0.0);
    let above = attach_h + if attach_h > 0.0 && badges_h > 0.0 { gap } else { 0.0 } + badges_h;
    let thumbs_h = if above > 0.0 { above + if bubble_h > 0.0 { px.v(8.0) } else { 0.0 } } else { 0.0 };
    let caption_h = u.sender.as_ref().map_or(0.0, |c| c.lh + px.v(CAPTION_GAP));
    let h = caption_h + thumbs_h + bubble_h;
    let Some(out) = out else { return h };
    if let Some(caption) = &u.sender {
        let under = if bubble_h > 0.0 { bubble_w } else { max_w };
        let cw_caption = caption.p.max_content_width().ceil().min(under);
        place_text_lines(caption, x + cw - cw_caption, y, cw_caption, 1, px, out);
    }
    let y = y + caption_h;
    let mut tx = x + cw - side;
    for img in u.images.iter().rev() {
        out.fill(tx, y, side, side, px.v(12.0), ColorRole::ChipBackground);
        out.widget(WidgetKind::Image { reference: img.clone() }, (tx, y, side, side), None);
        tx -= side + gap;
    }
    let is = px.v(16.0);
    let inset = px.v(10.0) + is + px.v(8.0);
    let chrome = inset + px.v(12.0);
    let name_w = (max_w - chrome).max(1.0);
    let mut fy = y + files_y;
    for (icon, name, open) in &u.files {
        let pw = chrome + name.p.max_content_width().ceil().min(name_w);
        let fx = x + cw - pw;
        out.fill(fx, fy, pw, pill_h, px.v(12.0), ColorRole::ChipBackground);
        out.widget(WidgetKind::Icon { name: icon.clone(), color: ColorRole::TextSoft }, (fx + px.v(10.0), fy + (pill_h - is) / 2.0, is, is), None);
        place_text_lines(name, fx + inset, fy + (pill_h - name.lh) / 2.0, name_w, 1, px, out);
        if let Some(url) = open {
            out.links.push(super::display::LinkHit { x: fx, y: fy, w: pw, h: pill_h, url: url.clone(), scroller: out.scroller });
        }
        fy += pill_h + gap;
    }
    let mut by = y + attach_h + if attach_h > 0.0 && badges_h > 0.0 { gap } else { 0.0 };
    let bs = px.v(12.0);
    for row in &badge_rows {
        let mut bx = x + cw - row.iter().map(|(_, w)| w + gap).sum::<f32>() + gap;
        for &(i, w) in row {
            let badge = &u.badges[i];
            out.fill(bx, by, w, badge_h, px.v(8.0), ColorRole::ChipBackground);
            out.widget(WidgetKind::Icon { name: badge.icon.into(), color: ColorRole::TextTertiary }, (bx + px.v(8.0), by + (badge_h - bs) / 2.0, bs, bs), None);
            place_text_lines(&badge.label, bx + px.v(26.0), by + (badge_h - badge.label.lh) / 2.0, w - px.v(34.0), 1, px, out);
            if !badge.details.is_empty() {
                out.links.push(LinkHit { x: bx, y: by, w, h: badge_h, url: format!("zeron-badge://open?i={i}"), scroller: out.scroller });
            }
            bx += w + gap;
        }
        by += badge_h + gap;
    }
    if bubble_h > 0.0 {
        let bx = x + cw - bubble_w;
        let by = y + thumbs_h;
        out.fill(bx, by, bubble_w, bubble_h, px.v(BUBBLE_RADIUS).min(bubble_h / 2.0), ColorRole::UserBubble);
        if md_h.is_some() {
            place_stack(&u.md, px, bx + pad_x, by + pad_y, text_w, PARA_GAP, Some(&mut *out));
        } else {
            place_text_lines(&u.text, bx + pad_x, by + pad_y, text_w, shown, px, out);
        }
        if folds {
            let my = by + pad_y + text_h + px.v(4.0);
            let mw = u.more.p.max_content_width();
            place_text(&u.more, bx + pad_x, my, mw + 1.0, Some(out));
            out.widget(WidgetKind::Disclosure { expanded: u.expanded }, (bx, my - px.v(8.0), bubble_w, u.more.lh + px.v(16.0)), None);
        }
        if u.pending {
            for r in out.runs.iter_mut().rev().take_while(|r| r.baseline >= by) {
                r.color = ColorRole::TextSecondary;
            }
        }
    }
    h
}

fn badge_rows(u: &UserBubble, px: Px, max_w: f32) -> Vec<Vec<(usize, f32)>> {
    let gap = px.v(6.0);
    let mut rows: Vec<Vec<(usize, f32)>> = Vec::new();
    let mut used = 0.0;
    for (i, badge) in u.badges.iter().enumerate() {
        let w = (px.v(34.0) + badge.label.p.max_content_width().ceil()).min(max_w);
        match rows.last_mut() {
            Some(row) if used + gap + w <= max_w => {
                row.push((i, w));
                used += gap + w;
            }
            _ => {
                rows.push(vec![(i, w)]);
                used = w;
            }
        }
    }
    rows
}

fn formula_bytes(f: &zatex::Formula) -> usize {
    f.items.capacity() * std::mem::size_of::<zatex::Item>()
}

fn math_bytes(t: &PText) -> usize {
    t.math.capacity() * std::mem::size_of::<(usize, zatex::Formula)>() + t.math.iter().map(|(_, f)| formula_bytes(f)).sum::<usize>()
}

pub(crate) fn block_heap_bytes(b: &PBlock) -> usize {
    match b {
        PBlock::Text(t) | PBlock::Heading(t) => t.p.heap_bytes() + math_bytes(t),
        PBlock::Code(c) => c.body.p.heap_bytes() + c.source.len() + c.label.as_ref().map_or(0, |l| l.p.heap_bytes()),
        PBlock::Math(m) => formula_bytes(&m.formula),
        PBlock::Quote(children) => children.iter().map(block_heap_bytes).sum(),
        PBlock::List { items, .. } => items
            .iter()
            .map(|i| i.children.iter().map(block_heap_bytes).sum::<usize>() + i.marker.as_ref().map_or(0, |m| m.p.heap_bytes()))
            .sum(),
        PBlock::Table(t) => t.cells.iter().flatten().map(|c| c.p.heap_bytes() + math_bytes(c)).sum(),
        PBlock::Rule => 0,
        PBlock::Image { reference, .. } => reference.len(),
    }
}

/// Heap held by a row's prepared text (diagnostics; blocks recurse).
pub(crate) fn content_heap_bytes(content: &Content) -> usize {
    match content {
        Content::Block(b) => block_heap_bytes(b),
        Content::User(u) => {
            u.sender.as_ref().map_or(0, |c| c.p.heap_bytes())
                + u.text.p.heap_bytes()
                + u.md.iter().map(block_heap_bytes).sum::<usize>()
                + u.more.p.heap_bytes()
                + u.files.iter().map(|(_, n, _)| n.p.heap_bytes()).sum::<usize>()
                + u.badges.iter().map(|b| b.label.p.heap_bytes()).sum::<usize>()
        }
        Content::Tools(t) => super::tools::heap_bytes(t),
        Content::Chip(c) => c.text.p.heap_bytes(),
        Content::Caption { text, .. } => text.p.heap_bytes(),
        Content::Notice(n) => n.text.p.heap_bytes(),
        Content::Image { reference } => reference.len(),
        Content::Working { .. } | Content::Visual(_) => 0,
        Content::Card(card) => super::cards::heap_bytes(card),
        Content::Command(card) => super::command_cards::heap_bytes(card),
        Content::Strip(strip) => super::strip::heap_bytes(strip),
        Content::Mention(card) => super::mentions::heap_bytes(card),
        Content::Files(card) => super::files::heap_bytes(card),
        Content::Merged => 0,
        Content::Lines(l) => super::document::heap_bytes(l),
        Content::Html(row) => row.title.p.heap_bytes(),
        Content::Control(row) => super::control::heap_bytes(row),
    }
}

