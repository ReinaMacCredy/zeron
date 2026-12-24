//! Analytic transcript layout.
//!
//! A [`TranscriptView`] owns one worker thread holding fonts, width caches,
//! incremental parsers and row caches. Inputs (session snapshots, viewport
//! width, disclosure toggles) are coalesced; each pass publishes an immutable
//! [`LayoutFrame`] — exact row heights and prefix-sum offsets — then pings the
//! platform. Platforms query frames from any thread without locks: visible
//! ranges are a binary search, display lists are built on demand from the
//! frame's prepared rows (pure arithmetic, no measurement).

mod cards;
mod command_cards;
mod control;
pub mod display;
mod document;
mod markdown;
mod file_icons;
pub mod files;
mod html;
mod mcp;
mod mentions;
mod rows;
mod seams;
mod strip;
pub(crate) mod style;
mod tools;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Instant;

use zeron_doc::parts::MessagePart;
use zeron_doc::parts::MessageStatus;
use zeron_doc::schema::{MessageRole, SessionMessageEntry};
use zeron_text::WidthCache;

use display::{DisplayBuilder, MathFace, RowDisplay};
use markdown::{Ctx, MathFailures, MathSettings, Px};
pub(crate) use cards::sign_in_site;
pub(crate) use control::control_run;
pub use control::{ControlRun, ControlRunStep, ControlStage, ControlStill};
pub use html::html_render_document;
pub(crate) use rows::draft_chips;
pub use rows::{PendingUser, RowKind, TranscriptInput};
use rows::{Gap, Placed, RowBuilder, RowCore, place_row};
pub use style::{FaceRole, StyleDesc};
use style::Typography;

#[uniffi::export(with_foreign)]
pub trait PlatformMeasurer: Send + Sync {
    fn measure(&self, face: FaceRole, size: f32, ligatures: bool, text: String) -> f32;
    fn measure_run(&self, face: FaceRole, size: f32, ligatures: bool, text: String) -> Vec<f32>;
}

struct MeasurerBridge {
    platform: Arc<dyn PlatformMeasurer>,
    styles: Arc<Mutex<HashMap<u16, StyleDesc>>>,
}

impl zeron_text::FallbackMeasurer for MeasurerBridge {
    fn measure(&self, style: zeron_text::StyleId, text: &str) -> f32 {
        let Some(desc) = self.styles.lock().unwrap().get(&style.0).cloned() else {
            return 0.0;
        };
        self.platform.measure(desc.face, desc.size, desc.ligatures, text.to_owned())
    }

    fn measure_run(&self, style: zeron_text::StyleId, text: &str, advances: &mut Vec<f32>) -> bool {
        let Some(desc) = self.styles.lock().unwrap().get(&style.0).cloned() else {
            return false;
        };
        let run = self.platform.measure_run(desc.face, desc.size, desc.ligatures, text.to_owned());
        if run.len() != text.chars().count() {
            return false;
        }
        advances.extend(run);
        true
    }
}

pub(crate) fn typography(text: &TextSystem) -> Typography {
    let styles = Arc::new(Mutex::new(HashMap::new()));
    let fallback = text.measurer.clone().map(|platform| {
        Arc::new(MeasurerBridge {
            platform,
            styles: styles.clone(),
        }) as Arc<dyn zeron_text::FallbackMeasurer>
    });
    Typography::new(&text.faces, fallback, styles)
}

#[derive(uniffi::Record)]
pub struct FaceData {
    pub role: FaceRole,
    pub bytes: Vec<u8>,
}

#[derive(uniffi::Object)]
pub struct TextSystem {
    faces: Vec<(FaceRole, &'static [u8])>,
    measurer: Option<Arc<dyn PlatformMeasurer>>,
}

#[uniffi::export]
impl TextSystem {
    #[uniffi::constructor]
    pub fn new(faces: Vec<FaceData>, measurer: Option<Arc<dyn PlatformMeasurer>>) -> Arc<Self> {
        Arc::new(Self {
            faces: faces
                .into_iter()
                .map(|f| (f.role, &*Box::leak(f.bytes.into_boxed_slice())))
                .collect(),
            measurer,
        })
    }
}

#[uniffi::export(with_foreign)]
pub trait LayoutListener: Send + Sync {
    fn frame_ready(&self, revision: u64);
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RowPlacement {
    pub index: u32,
    pub key: u64,
    pub version: u64,
    pub y: f32,
    pub height: f32,
    pub kind: RowKind,
}

struct FrameRow {
    core: Arc<RowCore>,
    gap: Gap,
    y: f32,
    height: f32,
    epoch: u64,
    visual: Option<f32>,
}

impl FrameRow {
    fn version(&self) -> u64 {
        self.core.version ^ ((self.gap as u64 + 1) << 58) ^ self.epoch.wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct MessageBlock {
    pub key: u64,
    pub text: String,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct BranchOffer {
    pub entry_id: String,
    pub rewind: bool,
    pub title: String,
    pub context: String,
    pub option: String,
    pub detail: String,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct BadgeCard {
    pub title: String,
    pub details: Vec<BadgeCardRow>,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct BadgeCardRow {
    pub location: String,
    pub tag: Option<String>,
    pub body: String,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct LimitCard {
    pub chat_id: String,
    pub title: String,
    pub resets: String,
    pub switch: Option<LimitChoice>,
    pub wait: LimitChoice,
    pub preselect_switch: bool,
    pub act_at_ms: Option<i64>,
    pub countdown_verb: String,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct LimitChoice {
    pub title: String,
    pub detail: String,
    pub act: String,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct InfoSource {
    pub name: String,
    pub reference: String,
}

#[derive(uniffi::Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageLevel {
    Normal,
    Warn,
    Critical,
}

#[derive(uniffi::Record, Debug, Clone)]
pub struct UsageMeter {
    pub label: String,
    pub fraction: f32,
    pub level: UsageLevel,
}

impl UsageMeter {
    pub(crate) fn new(label: String, fraction: f32) -> Self {
        let level = match zeron_proto::account_usage::usage_level(fraction) {
            zeron_proto::account_usage::UsageLevel::Normal => UsageLevel::Normal,
            zeron_proto::account_usage::UsageLevel::Warn => UsageLevel::Warn,
            zeron_proto::account_usage::UsageLevel::Critical => UsageLevel::Critical,
        };
        Self { label, fraction, level }
    }
}

#[derive(uniffi::Record, Debug, Clone, PartialEq)]
pub struct LimitPill {
    pub text: String,
    pub action: Option<String>,
    pub auto: bool,
    pub switch_to: Option<String>,
}

pub(crate) fn limit_card(client: &zeron_client::Client, chat_id: &str) -> Option<LimitCard> {
    let limit = client.limit_resume(chat_id)?;
    let offer = limit.offer.as_ref()?;
    let name = client.chat(chat_id).and_then(|c| c.config).map_or("The agent", |c| c.harness.display_name());
    let reset = limit.resets_at.and_then(seams::clock);
    let now = chrono::Utc::now().timestamp_millis();
    let target = offer.to.as_ref().map(|t| seams::side_detail(t.harness, t.model.as_deref()));
    let copy = zeron_proto::transcript::limit_card_copy(name, reset.as_deref(), limit.resets_at.map(|ms| ms - now), target.as_deref(), limit.auto);
    let choice = |(title, detail): (String, String), act: zeron_proto::OfferChoice| LimitChoice { title, detail, act: act.act_label().into() };
    Some(LimitCard {
        chat_id: chat_id.to_owned(),
        title: copy.title,
        resets: copy.resets,
        switch: copy.switch.map(|(title, detail)| choice((format!("Switch to {title}"), detail), zeron_proto::OfferChoice::Switch)),
        wait: choice(copy.wait, zeron_proto::OfferChoice::Wait),
        preselect_switch: offer.preselect == zeron_proto::OfferChoice::Switch,
        act_at_ms: offer.act_at.filter(|at| *at > now),
        countdown_verb: offer.preselect.countdown_verb().into(),
    })
}

pub(crate) fn limit_pill(limit: &zeron_proto::LimitResume) -> LimitPill {
    let now = chrono::Utc::now().timestamp_millis();
    let when = limit.resets_at.and_then(seams::clock);
    let (text, action) = zeron_proto::transcript::limit_pill_label(when.as_deref(), limit.resets_at.is_some_and(|at| at > now), limit.auto);
    LimitPill {
        text,
        action: action.map(str::to_owned),
        auto: limit.auto,
        switch_to: limit.offer.as_ref().and_then(|o| o.to.as_ref()).map(|t| match &t.model {
            Some(model) => seams::model_label(Some(t.harness), model),
            None => t.harness.display_name().to_owned(),
        }),
    }
}

/// An immutable, fully measured transcript at one width.
#[derive(uniffi::Object)]
pub struct LayoutFrame {
    revision: u64,
    width: f32,
    scale: f32,
    rows: Vec<FrameRow>,
    total: f32,
    styles: Arc<Vec<StyleDesc>>,
    index: OnceLock<HashMap<u64, u32>>,
    build_micros: u64,
    entries: Vec<Arc<SessionMessageEntry>>,
}

#[uniffi::export]
impl LayoutFrame {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn width(&self) -> f32 {
        self.width
    }
    pub fn total_height(&self) -> f32 {
        self.total
    }
    pub fn row_count(&self) -> u32 {
        self.rows.len() as u32
    }
    pub fn build_micros(&self) -> u64 {
        self.build_micros
    }
    pub fn styles(&self) -> Vec<StyleDesc> {
        self.styles.as_ref().clone()
    }
    pub fn style_count(&self) -> u32 {
        self.styles.len() as u32
    }

    pub fn prepared_heap_bytes(&self) -> u64 {
        self.rows.iter().map(|r| rows::content_heap_bytes(&r.core.content) as u64).sum()
    }

    pub fn rows_in(&self, y0: f32, y1: f32) -> Vec<RowPlacement> {
        let start = self.rows.partition_point(|r| r.y + r.height <= y0);
        self.rows[start..]
            .iter()
            .take_while(|r| r.y < y1)
            .enumerate()
            .map(|(i, r)| self.placement_of(start + i, r))
            .collect()
    }

    pub fn placement(&self, index: u32) -> Option<RowPlacement> {
        self.rows.get(index as usize).map(|r| self.placement_of(index as usize, r))
    }

    pub fn index_of(&self, key: u64) -> Option<u32> {
        self.index
            .get_or_init(|| self.rows.iter().enumerate().map(|(i, r)| (r.core.key, i as u32)).collect())
            .get(&key)
            .copied()
    }

    pub fn index_at(&self, y: f32) -> Option<u32> {
        if self.rows.is_empty() {
            return None;
        }
        let i = self.rows.partition_point(|r| r.y + r.height <= y);
        Some(i.min(self.rows.len() - 1) as u32)
    }

    pub fn display(&self, index: u32) -> Option<RowDisplay> {
        let r = self.rows.get(index as usize)?;
        let mut out = DisplayBuilder::default();
        let height = place_row(&r.core, r.gap, Px(self.scale), self.width, r.visual, Some(&mut out));
        debug_assert!((height - r.height).abs() < 0.01, "paint/measure divergence");
        Some(RowDisplay {
            key: r.core.key,
            version: r.version(),
            width: self.width,
            height: r.height,
            text: out.text,
            runs: out.runs,
            glyphs: out.glyphs,
            boxes: out.boxes,
            links: out.links,
            scrollers: out.scrollers,
            fades: out.fades,
            widgets: out.widgets,
            copy_text: r.core.copy_text.clone(),
        })
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        let mut last: Option<&str> = None;
        for r in &self.rows {
            if r.core.copy_text.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push_str(if last == Some(&*r.core.entry_id) { "\n\n" } else { "\n\n---\n\n" });
            }
            out.push_str(&r.core.copy_text);
            last = Some(&r.core.entry_id);
        }
        out
    }

    pub fn badge(&self, key: u64, index: u32) -> Option<BadgeCard> {
        let row = &self.rows[self.index_of(key)? as usize];
        let rows::Content::User(user) = &row.core.content else { return None };
        let badge = user.badges.get(index as usize)?;
        Some(BadgeCard {
            title: badge.title.clone(),
            details: badge
                .details
                .iter()
                .map(|d| BadgeCardRow {
                    location: d.location.clone(),
                    tag: d.tag.clone(),
                    body: d.body.clone(),
                })
                .collect(),
        })
    }

    pub fn sources(&self) -> Vec<InfoSource> {
        self.entries
            .iter()
            .filter(|entry| entry.role == MessageRole::User)
            .flat_map(|entry| zeron_client::attachments::parse_user_message(&seams::user_text(entry)).images)
            .take(8)
            .map(|image| InfoSource { name: image.name, reference: image.path })
            .collect()
    }

    pub fn branch(&self, index: u32) -> Option<BranchOffer> {
        let entry_id = &self.rows.get(index as usize)?.core.entry_id;
        let entry = self.entries.iter().find(|e| *e.id == **entry_id)?;
        let rewind = match entry.role {
            MessageRole::User => true,
            MessageRole::Assistant if entry.status != Some(MessageStatus::Streaming) => false,
            _ => return None,
        };
        let excerpt = self
            .rows
            .iter()
            .rev()
            .find(|r| &r.core.entry_id == entry_id && !r.core.copy_text.is_empty())
            .map(|r| zeron_proto::view::single_line(&r.core.copy_text))
            .unwrap_or_default();
        let copy = zeron_proto::transcript::branch_copy(rewind, &excerpt);
        Some(BranchOffer {
            entry_id: entry.id.clone(),
            rewind,
            title: copy.title.into(),
            context: copy.context,
            option: copy.option.into(),
            detail: copy.detail.into(),
        })
    }

    /// Copyable text of the whole message owning `index` (context menus).
    pub fn message_text(&self, index: u32) -> Option<String> {
        self.rows.get(index as usize)?;
        let parts: Vec<&str> = self.message_rows(index).map(|r| r.core.copy_text.as_str()).collect();
        Some(parts.join("\n\n"))
    }

    /// The rows `message_text` joins, a blank line between them; none for a row no message owns.
    pub fn message_blocks(&self, index: u32) -> Vec<MessageBlock> {
        self.message_rows(index)
            .map(|r| MessageBlock { key: r.core.key, text: r.core.copy_text.clone() })
            .collect()
    }
}

impl LayoutFrame {
    fn message_rows(&self, index: u32) -> impl Iterator<Item = &FrameRow> {
        let entry = self.rows.get(index as usize).map(|r| &r.core.entry_id).filter(|id| !id.is_empty());
        self.rows
            .iter()
            .filter(move |r| entry == Some(&r.core.entry_id) && !r.core.copy_text.is_empty())
    }

    fn placement_of(&self, index: usize, r: &FrameRow) -> RowPlacement {
        RowPlacement {
            index: index as u32,
            key: r.core.key,
            version: r.version(),
            y: r.y,
            height: r.height,
            kind: r.core.kind,
        }
    }

    fn empty() -> Self {
        Self {
            revision: 0,
            width: 0.0,
            scale: 1.0,
            rows: Vec::new(),
            total: 0.0,
            styles: Arc::new(Vec::new()),
            index: OnceLock::new(),
            build_micros: 0,
            entries: Vec::new(),
        }
    }
}

/// Whether a file opens as a Markdown preview, as on the desktop.
#[uniffi::export]
pub fn file_is_markdown(path: String) -> bool {
    document::is_markdown(&path)
}

#[uniffi::export]
pub fn layout_fixture_markdown() -> String {
    FIXTURE.to_owned()
}

const WIDTH_CACHE_BUDGET: usize = 4 << 20;

pub(crate) const FIXTURE: &str = include_str!("fixture.md");

#[uniffi::export]
pub fn debug_line_starts(text_system: Arc<TextSystem>, face: FaceRole, size: f32, width: f32, text: String) -> Vec<u32> {
    let styles = Arc::new(Mutex::new(HashMap::new()));
    let fallback = text_system.measurer.clone().map(|platform| {
        Arc::new(MeasurerBridge { platform, styles: styles.clone() }) as Arc<dyn zeron_text::FallbackMeasurer>
    });
    let mut typo = Typography::new(&text_system.faces, fallback, styles);
    let (family, weight, italic) = style::decompose(face);
    let style = typo.style(family, weight, italic, size);
    let spans = [zeron_text::Span::new(0..text.len(), style.id)];
    let p = zeron_text::prepare(
        &typo.book,
        &mut WidthCache::new(),
        &text,
        if text.is_empty() { &[] } else { &spans },
        &zeron_text::PrepareOptions {
            white_space: zeron_text::WhiteSpace::PreWrap,
            overflow_wrap: zeron_text::OverflowWrap::Anywhere,
            ..Default::default()
        },
    );
    p.lines(width).iter().map(|l| p.utf16_offset(l.range.start) as u32).collect()
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct DebugEntry {
    pub id: String,
    pub user: bool,
    pub text: String,
    pub streaming: bool,
}

enum Msg {
    Input(TranscriptInput),
    Viewport { width: f32, scale: f32 },
    Math(MathSettings),
    Toggle(u64),
    ToggleDetail { row: u64, detail: u64, open: bool },
    Visual(Option<u64>),
    FetchBlob(String),
    Blob(String, rows::Blob),
    Folder(String, Option<(Vec<(String, Option<u64>)>, bool)>),
    Outside(String, Option<u64>),
    HtmlHeight { id: String, height: f32 },
    ControlHidden(bool),
    Shutdown,
}

struct Shared {
    frame: Mutex<Arc<LayoutFrame>>,
}

type Followed = Arc<Mutex<Option<(Arc<crate::client_ffi::CoreClient>, zeron_client::SessionHandle)>>>;

#[derive(uniffi::Object)]
pub struct TranscriptView {
    tx: Mutex<Sender<Msg>>,
    shared: Arc<Shared>,
    watch: Mutex<Option<zeron_client::SnapshotWatch>>,
    subagent: Mutex<Option<crate::client_ffi::companions::SubagentFollow>>,
    followed: Followed,
    visuals: Arc<crate::visual::VisualHub>,
    client: Arc<Mutex<Option<zeron_client::Client>>>,
}

/// A session snapshot as layout input, with the workspace as it stands (for
/// the chats its rows name: agent messages' senders, delegated chats' state).
fn file_scope(client: &crate::client_ffi::CoreClient, chat_id: &str, tx: &Sender<Msg>) -> Option<Arc<files::FileScope>> {
    let cwd = client.client.chat(chat_id)?.cwd?;
    let (client, chat, tx) = (client.client().clone(), chat_id.to_owned(), Mutex::new(tx.clone()));
    let ask = move |ask: files::Ask| {
        let (client, chat, tx) = (client.clone(), chat.clone(), tx.lock().unwrap().clone());
        zeron_client::runtime::handle().spawn(async move {
            let _ = tx.send(match ask {
                files::Ask::Folder(dir) => {
                    let listed = client.chat_folder(&chat, &dir).await.ok().map(|f| (f.files, f.whole));
                    Msg::Folder(dir, listed)
                }
                files::Ask::Outside(path) => {
                    let size = client.chat_file_size(&chat, &path).await.ok();
                    Msg::Outside(path, size)
                }
            });
        });
    };
    Some(Arc::new(files::FileScope { cwd, ask: Box::new(ask) }))
}

fn session_input(
    snap: &zeron_client::SessionSnapshot,
    client: &crate::client_ffi::CoreClient,
    chat_id: &str,
    tx: &Sender<Msg>,
) -> TranscriptInput {
    let harness = client.client.workspace().session(chat_id).and_then(|session| {
        let wire = session.harness.clone()?;
        serde_json::from_value(serde_json::Value::String(wire)).ok()
    });
    let entries = snap.transcript_messages();
    let chats: seams::Chats = std::iter::once(chat_id.to_owned())
        .chain(entries.iter().flat_map(|e| seams::entry_refs(e)))
        .filter_map(|id| {
            let chat = seams::ChatRef::of(&client.client.chat(&id)?);
            Some((id.clone(), seams::ChatRef { limit: client.client.limit_resume(&id), ..chat }))
        })
        .collect();
    let mentions = Arc::new(mentions::Mentions::of_session(client.client(), chat_id, harness, &entries));
    TranscriptInput {
        entries,
        pending: snap
            .pending
            .iter()
            .map(|p| PendingUser {
                id: p.message_id.clone(),
                text: p.text.clone(),
            })
            .collect(),
        working: snap.working,
        working_since_ms: snap.working_since_ms,
        token_rate: snap.token_rate,
        controls: snap.controls.clone(),
        compaction: snap.compaction.clone(),
        streaming: snap.streaming,
        input_answers: snap.input_answers.clone(),
        harness,
        chat_id: Some(chat_id.to_owned()),
        chats: Arc::new(chats),
        workspace: Some(client.client().workspace()),
        mentions,
        files: file_scope(client, chat_id, tx),
        document: None,
    }
}

fn fetch_blob(client: Option<zeron_client::Client>, tx: Sender<Msg>, key: String) {
    let Some(client) = client else { return };
    zeron_client::runtime::handle().spawn(async move {
        let blob = match mcp::parse_whole_ref(&key) {
            Some((doc, tool, execution_key)) => match client.read_tool_output(doc, tool, execution_key).await {
                Ok(output) => rows::Blob::Whole(Arc::new(output.into())),
                Err(err) => rows::Blob::Failed(mcp::Miss::of(&err, client.host_name_of(doc))),
            },
            None => match client.fetch_tool_blob(&key).await {
                Ok(text) => rows::Blob::Ready(text.into()),
                Err(_) => rows::Blob::Failed(mcp::Miss { why: mcp::Why::Failed, host: None }),
            },
        };
        let _ = tx.send(Msg::Blob(key, blob));
    });
}

struct SubagentInput(Mutex<Sender<Msg>>, String, std::sync::Weak<crate::client_ffi::CoreClient>);

impl zeron_client::SubagentSink for SubagentInput {
    fn transcript(&self, entries: Vec<Arc<SessionMessageEntry>>) {
        let live = entries.last().is_some_and(|e| e.status == Some(MessageStatus::Streaming));
        let input = TranscriptInput {
            entries,
            pending: Vec::new(),
            working: live,
            working_since_ms: None,
            streaming: live,
            chat_id: Some(self.1.clone()),
            workspace: self.2.upgrade().map(|client| client.client().workspace()),
            ..Default::default()
        };
        let _ = self.0.lock().unwrap().send(Msg::Input(input));
    }

    fn unavailable(&self, _message: String) {}
}

#[uniffi::export]
impl TranscriptView {
    #[uniffi::constructor]
    pub fn new(text: Arc<TextSystem>, listener: Arc<dyn LayoutListener>) -> Arc<Self> {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            frame: Mutex::new(Arc::new(LayoutFrame::empty())),
        });
        let remeasure = Mutex::new(tx.clone());
        let visuals = Arc::new(crate::visual::VisualHub::new(
            text.clone(),
            Arc::new(move |key| {
                let _ = remeasure.lock().unwrap().send(Msg::Visual(Some(key)));
            }),
        ));
        let client = Arc::new(Mutex::new(None));
        let (fetch_client, fetch_tx) = (client.clone(), tx.clone());
        let followed: Followed = Arc::default();
        let asked = followed.clone();
        let ask_run = move |turn: String| {
            if let Some((_, handle)) = &*asked.lock().unwrap() {
                handle.want_control(&turn);
            }
        };
        let fetch = move |key: String| fetch_blob(fetch_client.lock().unwrap().clone(), fetch_tx.clone(), key);
        let worker_shared = shared.clone();
        let worker_visuals = visuals.clone();
        thread::Builder::new()
            .name("zeron-layout".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let mut worker = Worker::new(&text, worker_shared, listener, Some(worker_visuals));
                worker.fetch = Some(Box::new(fetch));
                worker.ask_run = Some(Box::new(ask_run));
                worker.run(rx)
            })
            .expect("spawn layout thread");
        Arc::new(Self {
            tx: Mutex::new(tx),
            shared,
            watch: Mutex::new(None),
            subagent: Mutex::new(None),
            followed,
            visuals,
            client,
        })
    }

    pub fn set_visual_source(&self, client: Arc<crate::client_ffi::CoreClient>, device_id: String, pixel_scale: f32) {
        if device_id.is_empty() {
            return;
        }
        self.visuals.set_source(client.client().clone(), device_id, pixel_scale);
        self.send(Msg::Visual(None));
    }

    /// The app opens a native menu over a visual's select. Without one, long tabs stay a row of tabs.
    pub fn set_visual_menus(&self, menus: bool) {
        self.visuals.set_menus(menus);
    }

    pub fn set_html_height(&self, id: String, height: f32) {
        if height.is_finite() && height >= 0.0 {
            self.send(Msg::HtmlHeight { id, height });
        }
    }

    /// This chat's live runs show as one line until the person opens one.
    pub fn set_control_hidden(&self, hidden: bool) {
        self.send(Msg::ControlHidden(hidden));
    }

    /// The live visual behind a `WidgetKind::Visual` (by its visual id).
    pub fn visual(&self, id: String) -> Option<Arc<crate::visual::VisualSession>> {
        self.visuals.session(&id)
    }

    pub fn attach(&self, client: Arc<crate::client_ffi::CoreClient>, chat_id: String) -> bool {
        let Some(handle) = client.session_handle(&chat_id) else {
            return false;
        };
        let tx = Mutex::new(self.tx.lock().unwrap().clone());
        let weak = Arc::downgrade(&client);
        let guard = handle.watch(move |snap| {
            if let Some(client) = weak.upgrade() {
                let tx = tx.lock().unwrap();
                let _ = tx.send(Msg::Input(session_input(&snap, &client, &chat_id, &tx)));
            }
        });
        *self.watch.lock().unwrap() = Some(guard);
        *self.client.lock().unwrap() = Some(client.client().clone());
        *self.followed.lock().unwrap() = Some((client, handle));
        true
    }

    pub fn workspace_changed(&self) {
        let Some((client, handle)) = self.followed.lock().unwrap().clone() else {
            return;
        };
        let tx = self.tx.lock().unwrap().clone();
        self.send(Msg::Input(session_input(&handle.snapshot(), &client, handle.chat_id(), &tx)));
    }

    pub fn attach_subagent(
        &self,
        client: Arc<crate::client_ffi::CoreClient>,
        chat_id: String,
        doc_id: String,
        frozen: bool,
    ) -> bool {
        *self.client.lock().unwrap() = Some(client.client().clone());
        let sink = Arc::new(SubagentInput(Mutex::new(self.tx.lock().unwrap().clone()), doc_id.clone(), Arc::downgrade(&client)));
        let follow = crate::client_ffi::companions::follow_subagent(&client, &chat_id, &doc_id, frozen, sink);
        let attached = follow.is_some();
        *self.subagent.lock().unwrap() = follow;
        attached
    }

    pub fn set_viewport(&self, width: f32, text_scale: f32) {
        self.send(Msg::Viewport {
            width,
            scale: text_scale,
        });
    }

    pub fn set_math(&self, enabled: bool, face: MathFace, size_percent: u16) {
        self.send(Msg::Math(MathSettings::new(enabled, face.into(), size_percent)));
    }

    pub fn toggle(&self, key: u64) {
        self.send(Msg::Toggle(key));
    }

    pub fn toggle_detail(&self, row: u64, detail: u64, open: bool) {
        self.send(Msg::ToggleDetail { row, detail, open });
    }

    pub fn fetch_blob(&self, blob_ref: String) {
        self.send(Msg::FetchBlob(blob_ref));
    }

    /// The latest published frame.
    pub fn frame(&self) -> Arc<LayoutFrame> {
        self.shared.frame.lock().unwrap().clone()
    }

    /// Lays out a file instead of a chat: Markdown as its preview (`source`
    /// false), anything else as numbered lines highlighted by its path.
    pub fn set_document(&self, path: String, text: String, source: bool) {
        let document = Some(Arc::new(document::Document { path, text, source }));
        self.send(Msg::Input(TranscriptInput { document, ..Default::default() }));
    }

    pub fn set_debug_entries(&self, entries: Vec<DebugEntry>, working: bool) {
        self.send(Msg::Input(debug_input(entries, working)));
    }

    pub fn close(&self) {
        self.watch.lock().unwrap().take();
        self.followed.lock().unwrap().take();
        self.subagent.lock().unwrap().take();
        self.visuals.shutdown();
        self.send(Msg::Shutdown);
    }
}

impl TranscriptView {
    pub fn set_input(&self, input: TranscriptInput) {
        self.send(Msg::Input(input));
    }

    fn send(&self, msg: Msg) {
        let _ = self.tx.lock().unwrap().send(msg);
    }
}

impl Drop for TranscriptView {
    fn drop(&mut self) {
        self.visuals.shutdown();
        self.send(Msg::Shutdown);
    }
}

pub(crate) fn debug_input(entries: Vec<DebugEntry>, working: bool) -> TranscriptInput {
    TranscriptInput {
        entries: entries
            .into_iter()
            .map(|e| {
                Arc::new(SessionMessageEntry {
                    parts: vec![MessagePart::Text {
                        id: "t0".into(),
                        text: e.text,
                    }],
                    id: e.id,
                    role: if e.user {
                        MessageRole::User
                    } else {
                        MessageRole::Assistant
                    },
                    created_at: 0,
                    device_id: String::new(),
                    status: Some(if e.streaming { MessageStatus::Streaming } else { MessageStatus::Complete }),
                    continuation_of: None,
                    duration_ms: None, from_chat_id: None, fork_import: false, answers_request_id: None, 
                })
            })
            .collect(),
        pending: Vec::new(),
        working,
        working_since_ms: None,
        token_rate: None,
        controls: Default::default(),
        compaction: None,
        streaming: working,
        input_answers: Default::default(),
        harness: None,
        chat_id: None,
        chats: Default::default(),
        workspace: None,
        mentions: Default::default(),
        files: None,
        document: None,
    }
}

struct HeightMemo {
    core: Arc<RowCore>,
    gap: Gap,
    width: f32,
    height: f32,
}

pub(crate) struct Worker {
    typo: Typography,
    cache: WidthCache,
    builder: RowBuilder,
    heights: HashMap<u64, HeightMemo>,
    input: TranscriptInput,
    width: f32,
    math: MathSettings,
    math_failures: MathFailures,
    revision: u64,
    shared: Arc<Shared>,
    listener: Option<Arc<dyn LayoutListener>>,
    visuals: Option<Arc<crate::visual::VisualHub>>,
    fetch: Option<Box<dyn Fn(String) + Send>>,
    ask_run: Option<Box<dyn Fn(String) + Send>>,
}

impl Worker {
    fn new(
        text: &TextSystem,
        shared: Arc<Shared>,
        listener: Arc<dyn LayoutListener>,
        visuals: Option<Arc<crate::visual::VisualHub>>,
    ) -> Self {
        Self {
            typo: typography(text),
            cache: WidthCache::new(),
            builder: RowBuilder::default(),
            heights: HashMap::new(),
            input: TranscriptInput::default(),
            width: 0.0,
            math: MathSettings::default(),
            math_failures: MathFailures::default(),
            revision: 0,
            shared,
            listener: Some(listener),
            visuals,
            fetch: None,
            ask_run: None,
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            let first = match self.builder.runs.fold {
                Some((_, at)) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let mut dirty = matches!(first, Err(RecvTimeoutError::Timeout)) && self.fold_run();
            let first = match first {
                Err(RecvTimeoutError::Disconnected) => return,
                first => first.ok(),
            };
            for msg in first.into_iter().chain(rx.try_iter()) {
                match msg {
                    Msg::Shutdown => return,
                    Msg::Input(input) => {
                        self.input = input;
                        dirty = true;
                    }
                    Msg::Viewport { width, scale } => {
                        if (scale - self.typo.scale).abs() > f32::EPSILON {
                            self.typo.scale = scale;
                            self.rebuild();
                            self.cache = WidthCache::new();
                        }
                        self.width = width;
                        dirty = true;
                    }
                    Msg::Math(math) => dirty |= self.set_math(math),
                    Msg::ToggleDetail { row, detail, open } => {
                        self.builder.detail_open.insert(detail, !open);
                        self.builder.trim_blobs();
                        self.builder.invalidate(row);
                        dirty = true;
                    }
                    Msg::Visual(key) => {
                        if let Some(key) = key {
                            self.heights.remove(&key);
                        }
                        dirty = true;
                    }
                    Msg::FetchBlob(blob_ref) => {
                        let b = &mut self.builder;
                        b.blob_clock += 1;
                        match b.blobs.get_mut(&blob_ref) {
                            Some((rows::Blob::Loading, _)) => continue,
                            Some((rows::Blob::Ready(_) | rows::Blob::Whole(_), order)) => *order = b.blob_clock,
                            _ => {
                                b.blobs.insert(blob_ref.clone(), (rows::Blob::Loading, b.blob_clock));
                                b.wants.push(blob_ref);
                            }
                        }
                        dirty = true;
                    }
                    Msg::Blob(blob_ref, blob) => {
                        if let Some((state, _)) = self.builder.blobs.get_mut(&blob_ref) {
                            *state = blob;
                            self.builder.trim_blobs();
                            dirty = true;
                        }
                    }
                    Msg::Folder(dir, listed) => {
                        self.builder.known.folder(dir, listed);
                        dirty = true;
                    }
                    Msg::Outside(path, size) => {
                        self.builder.known.outside(path, size);
                        dirty = true;
                    }
                    Msg::HtmlHeight { id, height } => {
                        if let Some(slot) = self.builder.html_slots.get(&id)
                            && slot.set_content(height)
                        {
                            self.heights.remove(&slot.row_key);
                            dirty = true;
                        }
                    }
                    Msg::ControlHidden(hidden) => {
                        dirty |= std::mem::replace(&mut self.builder.runs.hidden, hidden) != hidden;
                    }
                    Msg::Toggle(key) => {
                        self.toggle(key);
                        dirty = true;
                    }
                }
            }
            if dirty && self.width > 0.0 && self.typo.has_faces() {
                self.pass();
                if self.cache.stats().bytes > WIDTH_CACHE_BUDGET {
                    self.cache = WidthCache::new();
                }
            }
        }
    }

    fn toggle(&mut self, key: u64) {
        let folded = self.builder.runs.fold.take_if(|(folds, _)| *folds == key).is_some();
        if !folded && !self.builder.expanded.remove(&key) && !self.builder.collapsed.remove(&key) {
            if self.is_open(key) {
                self.builder.collapsed.insert(key);
            } else {
                self.builder.expanded.insert(key);
            }
        }
        self.builder.invalidate(key);
    }

    fn fold_run(&mut self) -> bool {
        let Some((key, _)) = self.builder.runs.fold.take() else { return false };
        self.builder.invalidate(key);
        true
    }

    fn set_math(&mut self, math: MathSettings) -> bool {
        if math == self.math {
            return false;
        }
        self.math = math;
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        let old = std::mem::take(&mut self.builder);
        self.builder.expanded = old.expanded;
        self.builder.collapsed = old.collapsed;
        self.builder.detail_open = old.detail_open;
        self.builder.visual_slots = old.visual_slots;
        self.builder.html_slots = old.html_slots;
        self.builder.runs = old.runs;
        self.builder.runs.restyle();
        self.builder.known = old.known;
        self.heights.clear();
    }

    fn is_open(&self, key: u64) -> bool {
        let frame = self.shared.frame.lock().unwrap().clone();
        frame
            .index_of(key)
            .and_then(|i| frame.rows.get(i as usize))
            .is_some_and(|r| match &r.core.content {
                rows::Content::Tools(t) => t.expanded,
                rows::Content::User(u) => u.expanded,
                rows::Content::Strip(s) => s.open == Some(true),
                rows::Content::Control(c) => c.open == Some(true),
                _ => false,
            })
    }

    pub(crate) fn pass(&mut self) -> Arc<LayoutFrame> {
        let started = Instant::now();
        let chip_room = rows::column_width(Px(self.typo.scale), self.width) * 0.78;
        let placed: Vec<Placed> = {
            let mut ctx = Ctx {
                typo: &mut self.typo,
                cache: &mut self.cache,
                math: self.math,
                math_failures: &mut self.math_failures,
                in_table: false,
                math_area: 0.0,
                mentions: None,
                named: false,
                workspace: self.input.workspace.clone(),
                chip_room,
                drawn: Default::default(),
            };
            self.builder.build(&mut ctx, &self.input)
        };
        let wants = std::mem::take(&mut self.builder.wants);
        if let Some(fetch) = &self.fetch {
            wants.into_iter().for_each(fetch);
        }
        let turns = std::mem::take(&mut self.builder.runs.wanted);
        if let Some(ask) = &self.ask_run {
            turns.into_iter().for_each(ask);
        }
        let px = Px(self.typo.scale);
        let mut rows = Vec::with_capacity(placed.len());
        let mut y = 0.0f32;
        let mut live = HashMap::with_capacity(placed.len());
        for p in placed {
            let (epoch, visual) = match &p.core.content {
                rows::Content::Visual(slot) => {
                    if let Some(visuals) = &self.visuals {
                        visuals.ensure(slot, p.core.key, rows::column_width(px, self.width), self.typo.scale);
                    }
                    slot.snapshot()
                }
                rows::Content::Html(row) => {
                    let (epoch, frame) = row.slot.snapshot();
                    (epoch, Some(frame))
                }
                _ => (0, None),
            };
            let height = match self.heights.remove(&p.core.key) {
                Some(m)
                    if Arc::ptr_eq(&m.core, &p.core) && m.gap == p.gap && m.width == self.width && visual.is_none() =>
                {
                    m.height
                }
                _ => place_row(&p.core, p.gap, px, self.width, visual, None),
            };
            live.insert(
                p.core.key,
                HeightMemo {
                    core: p.core.clone(),
                    gap: p.gap,
                    width: self.width,
                    height,
                },
            );
            rows.push(FrameRow {
                core: p.core,
                gap: p.gap,
                y,
                height,
                epoch,
                visual,
            });
            y += height;
        }
        self.heights = live;
        let total = y + px.v(16.0);
        self.revision += 1;
        let frame = Arc::new(LayoutFrame {
            revision: self.revision,
            width: self.width,
            scale: self.typo.scale,
            rows,
            total,
            styles: Arc::new(self.typo.table().to_vec()),
            index: OnceLock::new(),
            build_micros: started.elapsed().as_micros() as u64,
            entries: self.input.entries.clone(),
        });
        *self.shared.frame.lock().unwrap() = frame.clone();
        if let Some(l) = &self.listener {
            l.frame_ready(self.revision);
        }
        frame
    }
}

#[cfg(test)]
pub(crate) mod tests;

