use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use zeron_client::WorkspaceSnapshot;
use zeron_doc::parts::{MessagePart, MessageStatus, SubagentStatus};
use zeron_doc::schema::{MessageRole, SessionMessageEntry};
use zeron_markdown::parser::{Block, InlineRun};
use zeron_proto::{ChatIndicator, DelegationStatus, HarnessId, ToolCall};
use zeron_text::WhiteSpace;

use super::display::{ColorRole, DisplayBuilder, LinkHit, WidgetKind};
use super::facts::Spawn;
use super::markdown::{Ctx, PText, Px, place_text, prepare_plain};
use super::rows::{Content, RowCore, RowKind, next_version, place_text_lines, row_key};
use super::seams::{brand_icon, model_label};
use super::strip::{agent_link, chat_link};
use super::style::{Family, TYPE, Weight};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Thread,
    Child,
    Subagent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    Working,
    Waiting,
    Done,
    Failed,
    Stopped,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Working => "Running",
            State::Waiting => "Waiting for you",
            State::Done => "Done",
            State::Failed => "Failed",
            State::Stopped => "Stopped",
        }
    }

    fn tint(self) -> ColorRole {
        match self {
            State::Working => ColorRole::Accent,
            State::Waiting => ColorRole::Warning,
            State::Done => ColorRole::Success,
            State::Failed => ColorRole::Danger,
            State::Stopped => ColorRole::TextTertiary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Kid {
    pub kind: Kind,
    pub title: String,
    pub state: Option<State>,
    pub meta: Option<String>,
    pub last: Option<String>,
    pub mark: Option<String>,
    pub limited: bool,
}

impl Kid {
    fn icon(&self) -> String {
        match (&self.mark, self.kind) {
            (Some(mark), _) => mark.clone(),
            (None, Kind::Subagent) => "tool-bot".into(),
            (None, Kind::Thread) => "tool-chat-round-line".into(),
            (None, Kind::Child) => "bubble.left".into(),
        }
    }

    fn url(&self, reference: &str) -> String {
        match self.kind {
            Kind::Subagent => {
                agent_link(reference, &self.title, self.state == Some(State::Working))
            }
            _ => chat_link(reference),
        }
    }

    fn status(&self) -> Option<String> {
        joined(self.state.map(|s| s.word().to_owned()), self.meta.clone())
    }
}

#[derive(Debug, Default)]
pub struct Mentions {
    kids: HashMap<String, Kid>,
    names: Vec<(String, String)>,
    names_sig: u64,
}

fn target_of(reference: &str, kind: Kind) -> String {
    match kind {
        Kind::Subagent => format!("zeron-agent:{reference}"),
        _ => format!("zeron-chat:{reference}"),
    }
}

fn nameable(title: &str) -> bool {
    title.chars().count() >= 12 && title.split_whitespace().nth(1).is_some()
}

fn punctuation(cp: u32) -> bool {
    (0x00A0..=0x00BF).contains(&cp)
        || (0x2000..=0x206F).contains(&cp)
        || (0x3000..=0x303F).contains(&cp)
        || (0xFF00..=0xFF0F).contains(&cp)
}

fn wordy(c: Option<char>) -> bool {
    match c {
        None => false,
        Some(c) if c.is_ascii() => c.is_ascii_alphanumeric() || c == '_',
        Some(c) => !punctuation(c as u32),
    }
}

const QUOTES: [(char, char); 4] = [
    ('"', '"'),
    ('\'', '\''),
    ('\u{201C}', '\u{201D}'),
    ('\u{2018}', '\u{2019}'),
];

fn quoted(x: &str, s: usize, e: usize) -> (usize, usize) {
    for (open, close) in QUOTES {
        if x[..s].ends_with(open) && x[e..].starts_with(close) {
            return (s - open.len_utf8(), e + close.len_utf8());
        }
    }
    (s, e)
}

fn nameless(r: &InlineRun) -> bool {
    let s = &r.style;
    s.link.is_none()
        && !s.code
        && !s.math
        && s.image.is_none()
        && s.task.is_none()
        && !r.text.is_empty()
}

fn sole(runs: &[InlineRun], resolves: impl Fn(&str) -> bool) -> Option<String> {
    let mut found: Option<&str> = None;
    let mut after = String::new();
    for r in runs {
        if r.style.image.is_some() || r.style.code {
            return None;
        }
        if let Some(link) = &r.style.link {
            if found.is_some() || !resolves(link) {
                return None;
            }
            found = Some(link);
        } else if found.is_some() {
            after.push_str(&r.text);
        } else if !r.text.trim().is_empty() {
            return None;
        }
    }
    let rest = after.trim();
    (rest.is_empty() || rest == ":" || rest == ".").then_some(())?;
    found.map(str::to_owned)
}

fn joined(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} · {b}")),
        (a, b) => a.or(b),
    }
}

fn model_word(model: &str) -> String {
    model.rsplit('/').next().unwrap_or(model).to_owned()
}

fn said_model(harness: Option<HarnessId>, model: &str) -> String {
    match harness {
        Some(_) => model_label(harness, model),
        None => model_word(model),
    }
}

/// A chat a link names, whatever its place in the workspace.
pub(crate) fn linked_chat(url: &str) -> Option<&str> {
    url.strip_prefix("zeron-chat:")
        .filter(|id| zeron_proto::chat_mentions::valid_chat_id(id))
}

pub(crate) fn private_link(url: &str) -> bool {
    url.starts_with("zeron-chat:") || url.starts_with("zeron-agent:")
}

/// What a laid-out piece drew as chips: it is laid out again once a mark, a chat or agent it names, or their room changed.
#[derive(Default, Clone)]
pub(crate) struct Drawn {
    pub chips: bool,
    pub marks: Vec<(String, String)>,
    kids: Vec<(String, u64)>,
}

impl Drawn {
    pub fn current(
        &self,
        workspace: Option<&WorkspaceSnapshot>,
        mentions: Option<&Mentions>,
    ) -> bool {
        self.marks
            .iter()
            .all(|(id, mark)| chat_mark(workspace, id) == *mark)
            && self
                .kids
                .iter()
                .all(|(target, sig)| mentions.map_or(0, |m| m.kid_sig(target)) == *sig)
    }

    pub fn add(&mut self, other: &Drawn) {
        self.chips |= other.chips;
        self.marks.extend_from_slice(&other.marks);
        self.kids.extend_from_slice(&other.kids);
    }

    /// The piece shows `target` as `mentions` has it, or would once it has it.
    pub fn kid(&mut self, target: &str, mentions: &Mentions) {
        if private_link(target) {
            self.kids
                .push((target.to_owned(), mentions.kid_sig(target)));
        }
    }
}

/// The mark of the agent that runs a chat, or the plain thread mark for one the workspace does not list.
pub(crate) fn chat_mark(workspace: Option<&WorkspaceSnapshot>, id: &str) -> String {
    workspace
        .and_then(|w| w.session(id))
        .and_then(|row| {
            let harness = serde_json::from_value(row.harness.clone()?.into()).ok()?;
            Some(brand_icon(Some(harness), row.model.as_deref()))
        })
        .unwrap_or_else(|| "tool-chat-round-line".to_owned())
}

/// Runs that carry one link (a title with bold or code in it) as one run.
pub(crate) fn joined_links(runs: &[InlineRun]) -> Option<Vec<InlineRun>> {
    let same = |a: &InlineRun, b: &InlineRun| {
        a.style.image.is_none()
            && b.style.image.is_none()
            && a.style.link == b.style.link
            && a.style.link.as_deref().is_some_and(private_link)
    };
    if !runs.windows(2).any(|w| same(&w[0], &w[1])) {
        return None;
    }
    let mut out: Vec<InlineRun> = Vec::with_capacity(runs.len());
    for r in runs {
        match out.last_mut() {
            Some(last) if same(last, r) => last.text.push_str(&r.text),
            _ => out.push(r.clone()),
        }
    }
    Some(out)
}

pub(super) fn chat_state(delegation: Option<DelegationStatus>, indicator: ChatIndicator) -> State {
    if delegation == Some(DelegationStatus::Failed) {
        return State::Failed;
    }
    match indicator {
        ChatIndicator::AwaitingInput => State::Waiting,
        ChatIndicator::Working | ChatIndicator::Waiting => State::Working,
        _ if delegation == Some(DelegationStatus::Running) => State::Working,
        _ => State::Done,
    }
}

fn sub_state(status: Option<SubagentStatus>) -> Option<State> {
    match status? {
        SubagentStatus::Failed => Some(State::Failed),
        SubagentStatus::Running => Some(State::Working),
        SubagentStatus::Done => Some(State::Done),
        SubagentStatus::Stopped => Some(State::Stopped),
    }
}

pub(super) fn subagent_kind(call: &ToolCall) -> Option<String> {
    let (ToolCall::Unknown { input, .. } | ToolCall::Mcp { input, .. }) = call else {
        return None;
    };
    input
        .as_ref()?
        .get("subagent_type")?
        .as_str()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_owned)
}

impl Mentions {
    pub fn new(kids: Vec<(String, Kid)>) -> Self {
        let kids: HashMap<String, Kid> = kids.into_iter().collect();
        let mut named: HashMap<String, Option<String>> = HashMap::new();
        for (reference, kid) in &kids {
            let title = kid.title.trim();
            if nameable(title) {
                named
                    .entry(title.to_owned())
                    .and_modify(|t| *t = None)
                    .or_insert_with(|| Some(target_of(reference, kid.kind)));
            }
        }
        let mut names: Vec<(String, String)> = named
            .into_iter()
            .filter_map(|(title, target)| Some((title, target?)))
            .collect();
        names.sort();
        let mut nh = std::collections::hash_map::DefaultHasher::new();
        names.hash(&mut nh);
        Self {
            kids,
            names,
            names_sig: nh.finish() | 1,
        }
    }

    pub(crate) fn of_session(
        client: &zeron_client::Client,
        chat_id: &str,
        harness: Option<HarnessId>,
        spawns: &[Spawn],
    ) -> Self {
        let mut kids = Vec::new();
        for row in client.workspace().children(chat_id) {
            if row.archived {
                continue;
            }
            let Some(chat) = client.chat(&row.id) else {
                continue;
            };
            if chat.child_kind.is_some() || chat.sidechat_source_chat_id.is_some() {
                continue;
            }
            let delegation = chat.delegation.as_ref().map(|d| d.status);
            let kid_harness = chat.config.as_ref().map(|c| c.harness);
            let model = chat.config.as_ref().and_then(|c| c.model.as_deref());
            let kind = if chat.delegation.is_some() {
                Kind::Child
            } else {
                Kind::Thread
            };
            let title = chat.display_title();
            kids.push((
                row.id.clone(),
                Kid {
                    kind,
                    title,
                    state: Some(chat_state(delegation, row.indicator)),
                    meta: joined(
                        kid_harness.map(|h| h.display_name().to_owned()),
                        model.map(|m| said_model(kid_harness, m)),
                    ),
                    last: chat
                        .last_reply_preview
                        .as_deref()
                        .map(zeron_proto::view::single_line)
                        .filter(|p| !p.trim().is_empty()),
                    mark: (kind == Kind::Child)
                        .then(|| kid_harness.map(|h| brand_icon(Some(h), model)))
                        .flatten(),
                    limited: client.limit_resume(&row.id).is_some(),
                },
            ));
        }
        let mut seen = HashSet::new();
        for spawn in spawns {
            if !seen.insert(&spawn.doc) {
                continue;
            }
            let model = spawn.model.as_deref();
            kids.push((
                spawn.doc.clone(),
                Kid {
                    kind: Kind::Subagent,
                    title: spawn.title.clone(),
                    state: sub_state(spawn.status),
                    meta: joined(spawn.kind.clone(), model.map(|m| said_model(harness, m))),
                    last: None,
                    mark: Some(brand_icon(harness, model)),
                    limited: false,
                },
            ));
        }
        Self::new(kids)
    }

    pub fn is_empty(&self) -> bool {
        self.kids.is_empty()
    }

    fn kid_sig(&self, target: &str) -> u64 {
        let Some((_, kid)) = self.of(target) else {
            return 0;
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        kid.hash(&mut h);
        h.finish() | 1
    }

    pub fn names_sig(&self) -> u64 {
        self.names_sig
    }

    pub fn of(&self, target: &str) -> Option<(&str, &Kid)> {
        let (chat, reference) = match target.strip_prefix("zeron-chat:") {
            Some(r) => (true, r),
            None => (false, target.strip_prefix("zeron-agent:")?),
        };
        let (key, kid) = self.kids.get_key_value(reference)?;
        ((kid.kind == Kind::Subagent) != chat).then_some((key.as_str(), kid))
    }

    pub fn may_name(&self, text: &str) -> bool {
        !self.is_empty()
            && (text.contains("zeron-chat:")
                || text.contains("zeron-agent:")
                || self
                    .names
                    .iter()
                    .any(|(title, _)| text.contains(title.as_str())))
    }

    pub fn named(&self, runs: &[InlineRun]) -> Option<Vec<InlineRun>> {
        if self.names.is_empty() {
            return None;
        }
        let mut out: Option<Vec<InlineRun>> = None;
        for (i, r) in runs.iter().enumerate() {
            let pieces = nameless(r).then(|| self.split(r)).flatten();
            if pieces.is_some() && out.is_none() {
                out = Some(runs[..i].to_vec());
            }
            if let Some(out) = out.as_mut() {
                match pieces {
                    Some(pieces) => out.extend(pieces),
                    None => out.push(r.clone()),
                }
            }
        }
        out
    }

    fn split(&self, r: &InlineRun) -> Option<Vec<InlineRun>> {
        let x = r.text.as_str();
        let mut hits: Vec<(usize, usize, &str)> = Vec::new();
        for (title, target) in &self.names {
            let mut at = 0;
            while let Some(found) = x[at..].find(title.as_str()) {
                let (s, e) = (at + found, at + found + title.len());
                if !wordy(x[..s].chars().next_back()) && !wordy(x[e..].chars().next()) {
                    let (qs, qe) = quoted(x, s, e);
                    hits.push((qs, qe, target));
                }
                at = s + x[s..].chars().next().map_or(1, char::len_utf8);
            }
        }
        if hits.is_empty() {
            return None;
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let piece = |text: &str, link: Option<&str>| {
            let mut p = r.clone();
            p.text = text.to_owned();
            if let Some(link) = link {
                p.style.link = Some(link.to_owned());
            }
            p
        };
        let mut made = Vec::new();
        let mut copied = 0;
        for (s, e, target) in hits {
            if s >= copied {
                if s > copied {
                    made.push(piece(&x[copied..s], None));
                }
                made.push(piece(&x[s..e], Some(target)));
                copied = e;
            }
        }
        if copied < x.len() {
            made.push(piece(&x[copied..], None));
        }
        Some(made)
    }

    pub fn card_target(&self, runs: &[InlineRun]) -> Option<String> {
        let named = self.named(runs);
        sole(named.as_deref().unwrap_or(runs), |t| self.of(t).is_some())
    }

    fn mentioned(&self, text: &str, drawn: &mut Drawn) -> HashSet<String> {
        let mut out = HashSet::new();
        if text.is_empty() || !self.may_name(text) {
            return out;
        }
        let tree = zeron_markdown::parser::parse_full(text);
        for top in &tree.blocks {
            self.mentioned_in(&top.block, &mut out, drawn);
        }
        out
    }

    fn mentioned_in(&self, block: &Block, out: &mut HashSet<String>, drawn: &mut Drawn) {
        let mut links = |runs: &[InlineRun], out: &mut HashSet<String>| {
            for link in runs.iter().filter_map(|r| r.style.link.as_deref()) {
                drawn.kid(link, self);
                if let Some((reference, _)) = self.of(link) {
                    out.insert(reference.to_owned());
                }
            }
        };
        match block {
            Block::Paragraph { runs } => {
                let named = self.named(runs);
                links(named.as_deref().unwrap_or(runs), out);
            }
            Block::Heading { runs, .. } => links(runs, out),
            Block::List { items, .. } => {
                for b in items.iter().flatten() {
                    self.mentioned_in(b, out, drawn);
                }
            }
            Block::BlockQuote { children } => {
                for b in children {
                    self.mentioned_in(b, out, drawn);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn badge(
        &self,
        link: &str,
    ) -> Option<(String, String, Option<String>, Option<(ColorRole, bool)>)> {
        let (reference, kid) = self.of(link)?;
        let end = kid.state.map(|s| (s.tint(), s == State::Working));
        let icon = (kid.kind != Kind::Thread).then(|| kid.icon());
        Some((kid.title.clone(), kid.url(reference), icon, end))
    }

    pub(crate) fn folded(
        &self,
        entry: &SessionMessageEntry,
        drawn: &mut Drawn,
    ) -> Option<SessionMessageEntry> {
        if self.is_empty()
            || entry.role != MessageRole::Assistant
            || entry.status == Some(MessageStatus::Streaming)
        {
            return None;
        }
        let said: HashSet<String> = entry
            .parts
            .iter()
            .filter_map(|p| match p {
                MessagePart::Text { text, .. } => Some(self.mentioned(text, drawn)),
                _ => None,
            })
            .flatten()
            .collect();
        if said.is_empty() {
            return None;
        }
        let folds = |reference: &str| {
            said.contains(reference) && !self.kids.get(reference).is_some_and(|k| k.limited)
        };
        let mut gone = vec![false; entry.parts.len()];
        let mut group: Vec<usize> = Vec::new();
        let flush = |group: &mut Vec<usize>, gone: &mut Vec<bool>, all: bool| {
            if all && !group.is_empty() {
                for &i in group.iter() {
                    gone[i] = true;
                }
            }
            group.clear();
        };
        let mut all = true;
        for (i, part) in entry.parts.iter().enumerate() {
            let MessagePart::Tool {
                call,
                subagent_ref,
                delegate_route,
                ..
            } = part
            else {
                flush(&mut group, &mut gone, all);
                all = true;
                continue;
            };
            let agent = call.is_subagent_spawn() || call.is_delegate_task();
            if !agent || (subagent_ref.is_none() && delegate_route.is_some()) {
                flush(&mut group, &mut gone, all);
                all = true;
                if call.is_create_thread() && subagent_ref.as_deref().is_some_and(folds) {
                    gone[i] = true;
                }
                continue;
            }
            all &= subagent_ref.as_deref().is_some_and(folds);
            group.push(i);
        }
        flush(&mut group, &mut gone, all);
        gone.contains(&true).then(|| SessionMessageEntry {
            parts: entry
                .parts
                .iter()
                .zip(&gone)
                .filter(|(_, g)| !**g)
                .map(|(p, _)| p.clone())
                .collect(),
            ..entry.clone()
        })
    }
}

#[cfg(test)]
impl Mentions {
    pub fn with_state(&self, id: &str, state: State) -> Self {
        let one = |(k, kid): (&String, &Kid)| {
            (
                k.clone(),
                Kid {
                    state: if k == id { Some(state) } else { kid.state },
                    ..kid.clone()
                },
            )
        };
        Self::new(self.kids.iter().map(one).collect())
    }
}

pub(crate) struct Card {
    icon: String,
    mark: bool,
    title: PText,
    status: Option<PText>,
    end: Option<State>,
    last: Option<PText>,
    open: PText,
    url: String,
}

const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 10.0;
const TILE: f32 = 28.0;
const GAP: f32 = 10.0;
const DOT: f32 = 6.0;
const BUTTON_H: f32 = 26.0;
const BUTTON_PAD: f32 = 10.0;

pub(crate) fn card_row(
    ctx: &mut Ctx,
    key: &str,
    entry_id: &str,
    copy: &str,
    target: &str,
    m: &Mentions,
) -> Option<RowCore> {
    let (reference, kid) = m.of(target)?;
    let (size, lh) = TYPE.small;
    let lh = ctx.typo.px(lh);
    let status_lh = ctx.typo.px(16.0);
    let medium = ctx
        .typo
        .style(Family::Sans, Weight::Medium, false, TYPE.body.0 - 1.5);
    let regular = ctx.typo.style(Family::Sans, Weight::Regular, false, size);
    let status_face = ctx
        .typo
        .style(Family::Sans, Weight::Regular, false, size - 1.5);
    let button = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let title_lh = ctx.typo.px(TYPE.body.1 - 3.0);
    let card = Card {
        icon: kid.icon(),
        mark: kid.mark.is_some(),
        title: prepare_plain(
            ctx,
            &kid.title,
            medium,
            title_lh,
            ColorRole::Text,
            WhiteSpace::Pre,
        ),
        status: kid.status().map(|s| {
            prepare_plain(
                ctx,
                &s,
                status_face,
                status_lh,
                ColorRole::TextSecondary,
                WhiteSpace::Pre,
            )
        }),
        end: kid.state,
        last: kid.last.as_deref().map(|l| {
            prepare_plain(
                ctx,
                &super::seams::single_line(l),
                regular,
                lh,
                ColorRole::TextSecondary,
                WhiteSpace::Pre,
            )
        }),
        open: prepare_plain(
            ctx,
            "Open",
            button,
            lh,
            ColorRole::TextSoft,
            WhiteSpace::Pre,
        ),
        url: kid.url(reference),
    };
    Some(RowCore {
        key: row_key(key),
        version: next_version(),
        kind: RowKind::Markdown,
        entry_id: Arc::from(entry_id),
        content: Content::Mention(card),
        copy_text: copy.to_owned(),
    })
}

pub(crate) fn place_card(
    c: &Card,
    px: Px,
    x: f32,
    y: f32,
    cw: f32,
    out: Option<&mut DisplayBuilder>,
) -> f32 {
    let d = |v: f32| px.v(v);
    let (pad_x, pad_y, tile, gap) = (d(PAD_X), d(PAD_Y), d(TILE), d(GAP));
    let bw = c.open.p.max_content_width().ceil() + d(BUTTON_PAD) * 2.0;
    let tx = x + pad_x + tile + gap;
    let tw = (x + cw - pad_x - bw - d(8.0) - tx).max(d(40.0));
    let status_h = c.status.as_ref().map_or(0.0, |s| d(2.0) + s.lh);
    let head = tile.max(c.title.lh + status_h);
    let last_gap = d(8.0);
    let last_h = c.last.as_ref().map_or(0.0, |l| last_gap + l.lh);
    let h = pad_y * 2.0 + head + last_h;
    let Some(o) = out else {
        return h;
    };
    o.hairline(x, y, cw, h, d(10.0), ColorRole::CardBorder);
    let ty = y + pad_y;
    if !c.mark {
        o.fill(x + pad_x, ty, tile, tile, d(7.0), ColorRole::AgentTile);
    }
    let icon = d(16.0);
    o.widget(
        WidgetKind::Icon {
            name: c.icon.clone(),
            color: ColorRole::TextSecondary,
        },
        (
            x + pad_x + (tile - icon) / 2.0,
            ty + (tile - icon) / 2.0,
            icon,
            icon,
        ),
        None,
    );
    let text_top = ty + (head - c.title.lh - status_h) / 2.0;
    place_text_lines(&c.title, tx, text_top, tw, 1, px, o);
    if let Some(status) = &c.status {
        let sy = text_top + c.title.lh + d(2.0);
        let mut sx = tx;
        if let Some(state) = c.end {
            if state == State::Working {
                let s = d(DOT + 3.0);
                o.widget(
                    WidgetKind::Spinner,
                    (sx, sy + (status.lh - s) / 2.0, s, s),
                    None,
                );
                sx += s + d(6.0);
            } else {
                let s = d(DOT);
                o.fill(sx, sy + (status.lh - s) / 2.0, s, s, s / 2.0, state.tint());
                sx += s + d(6.0);
            }
        }
        place_text_lines(status, sx, sy, (tx + tw - sx).max(d(20.0)), 1, px, o);
    }
    if let Some(last) = &c.last {
        place_text_lines(
            last,
            tx,
            ty + head + last_gap,
            x + cw - pad_x - tx,
            1,
            px,
            o,
        );
    }
    let bh = d(BUTTON_H);
    let bx = x + cw - pad_x - bw;
    let by = ty + (tile - bh) / 2.0;
    o.fill(bx, by, bw, bh, d(7.0), ColorRole::ToolBadge);
    place_text(
        &c.open,
        bx + d(BUTTON_PAD),
        by + (bh - c.open.lh) / 2.0,
        bw,
        Some(o),
    );
    o.links.push(LinkHit {
        x,
        y,
        w: cw,
        h,
        url: c.url.clone(),
        scroller: o.scroller,
    });
    h
}

pub(crate) fn heap_bytes(c: &Card) -> usize {
    c.title.p.heap_bytes()
        + c.status.as_ref().map_or(0, |s| s.p.heap_bytes())
        + c.last.as_ref().map_or(0, |l| l.p.heap_bytes())
        + c.open.p.heap_bytes()
        + c.url.len()
        + c.icon.len()
}
