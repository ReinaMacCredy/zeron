//! An opened MCP call (the desktop's `ds/mcp_view.luau`): its input as a
//! key/value table, then its result as a JSON tree, Markdown or plain text.
//! The result stays on the chat's host; the row asks for it as it opens.

use std::collections::HashMap;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Number, Value};
use zeron_client::{ClientError, ToolOutput};
use zeron_proto::capability_errors::{TOOL_OUTPUT_NOT_FINISHED, TOOL_OUTPUT_UNAVAILABLE};
use zeron_text::WhiteSpace;

use super::display::{ColorRole, DisplayBuilder, LinkHit, WidgetKind};
use super::markdown::{Ctx, PBlock, PText, Px, place_stack, place_text, prepare_block, prepare_plain};
use super::rows::{Blob, place_text_lines, row_key};
use super::strip::blob_link;
use super::style::{Family, TYPE, Weight};

const T: f32 = 1.125;
const SIZE: f32 = 11.0 * T;
const LH: f32 = 18.0;
const ROW_PAD: f32 = 4.0;
const PAD: f32 = 10.0;
const RADIUS: f32 = 10.0;
const KEY_MAX: f32 = 0.38;
const KEY_GAP: f32 = 10.0;
const INDENT: f32 = 14.0;
/// The most of the panel's width a deep level is indented by.
const INDENT_MAX: f32 = 0.4;
const CHEVRON: f32 = 14.0;
const RETRY_H: f32 = 34.0;
const PARA_GAP: f32 = 8.0;
const OPEN_DEPTH: usize = 2;
const STRING_CHARS: usize = 120;
const PAGE: usize = 50;
/// The desktop scrolls the tree in a box of 14 lines; a transcript row grows
/// with it, so levels stop opening on their own once it is this long.
const OPEN_ROWS: usize = 40;
const TEXT_LINES: usize = 40;
const TEXT_CHARS: usize = 4_000;

pub(crate) struct Whole {
    pub text: String,
    pub input: Option<Value>,
    /// The host's journal kept only part of it: an MCP result's start, a command's end.
    pub trimmed: bool,
    shape: Shape,
    bytes: usize,
}

enum Shape {
    Nothing,
    Tree(Json),
    Prose,
    Text,
}

impl From<ToolOutput> for Whole {
    fn from(output: ToolOutput) -> Self {
        let text = output.text;
        let json = || {
            text.trim_start()
                .starts_with(['{', '['])
                .then(|| serde_json::from_str(&text).ok())
                .flatten()
        };
        let shape = if text.trim().is_empty() {
            Shape::Nothing
        } else if let Some(root) = (!output.trimmed).then(json).flatten() {
            Shape::Tree(root)
        } else if reads_like_prose(&text) {
            Shape::Prose
        } else {
            Shape::Text
        };
        let tree = if let Shape::Tree(root) = &shape { root.bytes() } else { 0 };
        let input = output.input.as_ref().and_then(|input| Json::deserialize(input).ok()).map_or(0, |input| input.bytes());
        Self { bytes: text.len() + tree + input, text, input: output.input, trimmed: output.trimmed, shape }
    }
}

impl Whole {
    /// About what it holds in memory.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// A result's JSON with its objects in the order they were written. (serde_json's own `preserve_order`
/// would change every map of the phone's core: cargo turns a feature on for all of them.)
enum Json {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn bytes(&self) -> usize {
        // (The allocator hands out 16 at least.)
        let heap = |text: &str| text.len().next_multiple_of(16);
        std::mem::size_of::<Self>()
            + match self {
                Json::String(text) => heap(text),
                Json::Array(items) => items.iter().map(Json::bytes).sum(),
                Json::Object(fields) => fields.iter().map(|(key, value)| std::mem::size_of::<String>() + heap(key) + value.bytes()).sum(),
                _ => 0,
            }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ReadJson)
    }
}

struct ReadJson;

impl<'de> Visitor<'de> for ReadJson {
    type Value = Json;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("JSON")
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
        Ok(Json::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
        Ok(Json::Number(v.into()))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
        Ok(Json::Number(v.into()))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
        Ok(Number::from_f64(v).map_or(Json::Null, Json::Number))
    }

    fn visit_str<E>(self, v: &str) -> Result<Json, E> {
        Ok(Json::String(v.to_owned()))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        items.shrink_to_fit();
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut fields: Vec<(String, Json)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        while let Some((key, value)) = map.next_entry::<String, Json>()? {
            // A key written twice keeps its first place and its last value, as on the desktop.
            if let Some(&i) = at.get(&key) {
                fields[i].1 = value;
            } else {
                at.insert(key.clone(), fields.len());
                fields.push((key, value));
            }
        }
        fields.shrink_to_fit();
        Ok(Json::Object(fields))
    }
}

fn reads_like_prose(text: &str) -> bool {
    if text.trim_start().starts_with(['{', '[', '<']) {
        return false;
    }
    let code = text.bytes().filter(|b| b"{};=<>\\$".contains(b)).count();
    code * 25 < text.len()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Miss {
    pub why: Why,
    pub host: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    Offline,
    Outdated,
    Unavailable,
    Running,
    Failed,
}

impl Miss {
    pub fn of(err: &ClientError, host: Option<String>) -> Self {
        let why = match err {
            ClientError::HostUnavailable(_) => Why::Offline,
            ClientError::Unsupported(_) => Why::Outdated,
            ClientError::NotFound(_) => Why::Unavailable,
            other => {
                let words = other.to_string();
                if words.contains(TOOL_OUTPUT_UNAVAILABLE) || words.contains("chat not found") {
                    Why::Unavailable
                } else if words.contains(TOOL_OUTPUT_NOT_FINISHED) {
                    Why::Running
                } else {
                    Why::Failed
                }
            }
        };
        Self { why, host }
    }

    pub fn words(&self, what: &str) -> String {
        let host = self.host.as_deref();
        match self.why {
            Why::Offline => format!("{} is offline. Try again when it's back.", host.unwrap_or("The device that ran this")),
            Why::Outdated => format!("Update Zeron on {} to see this {what}.", host.unwrap_or("the device that ran this")),
            Why::Unavailable => format!("This {what} wasn't kept."),
            Why::Running => "This call hasn't finished yet.".into(),
            Why::Failed => format!("Couldn't load this {what}."),
        }
    }

    pub fn retries(&self) -> bool {
        self.why != Why::Unavailable
    }
}

/// The blob a call's whole result is held under.
pub(crate) fn whole_ref(doc_id: &str, tool_id: &str, execution_key: Option<&str>) -> String {
    format!("whole\n{doc_id}\n{tool_id}\n{}", execution_key.unwrap_or_default())
}

pub(crate) fn parse_whole_ref(blob_ref: &str) -> Option<(&str, &str, Option<&str>)> {
    let mut parts = blob_ref.strip_prefix("whole\n")?.splitn(3, '\n');
    Some((parts.next()?, parts.next()?, parts.next().filter(|key| !key.is_empty())))
}

pub(crate) struct Panel(Vec<Item>);

enum Item {
    Field { key: PText, value: PText, toggle: Option<(u64, bool)> },
    Node { depth: usize, key: PText, count: Option<PText>, toggle: u64, open: bool },
    Leaf { depth: usize, key: PText, value: PText, toggle: Option<(u64, bool)> },
    More { depth: usize, label: PText, toggle: u64 },
    Rule,
    Prose(Vec<PBlock>),
    Mono { lines: Vec<PText>, wraps: bool },
    Loading(PText),
    Note(PText),
    Retry { label: PText, url: String },
}

/// `toggles` is the transcript's memory of pressed details; every press in
/// here is a flag of its own under the row's `id`.
pub(crate) struct Builder<'a, 'c, 'm> {
    ctx: &'a mut Ctx<'c>,
    toggles: &'m HashMap<u64, bool>,
    id: String,
    items: Vec<Item>,
    lh: f32,
}

impl<'a, 'c, 'm> Builder<'a, 'c, 'm> {
    pub fn new(ctx: &'a mut Ctx<'c>, toggles: &'m HashMap<u64, bool>, id: String) -> Self {
        let lh = ctx.typo.px(LH);
        Self { ctx, toggles, id, items: Vec::new(), lh }
    }

    /// `input` is what the transcript holds of it, shown until the host's comes.
    pub fn build(mut self, input: Option<&Value>, result: Option<(&Blob, &str)>) -> Option<Panel> {
        let whole = match result {
            Some((Blob::Whole(whole), _)) => Some(whole),
            _ => None,
        };
        self.table(whole.and_then(|w| w.input.as_ref()).or(input));
        let above = self.items.len();
        match (whole, result) {
            (Some(whole), _) => {
                self.result(whole);
                if whole.trimmed {
                    let words = self.sans("… output trimmed", ColorRole::TextTertiary);
                    self.items.push(Item::Note(words));
                }
            }
            (None, Some((Blob::Failed(miss), blob_ref))) => {
                let words = self.sans(&miss.words("result"), ColorRole::TextSecondary);
                self.items.push(Item::Note(words));
                if miss.retries() {
                    let label = self.sans("Try again", ColorRole::Link);
                    self.items.push(Item::Retry { label, url: blob_link(blob_ref) });
                }
            }
            (None, Some(_)) => {
                let words = self.sans("Loading the result…", ColorRole::TextSecondary);
                self.items.push(Item::Loading(words));
            }
            (None, None) => {}
        }
        if above > 0 && self.items.len() > above {
            self.items.insert(above, Item::Rule);
        }
        (!self.items.is_empty()).then_some(Panel(self.items))
    }

    fn sans(&mut self, text: &str, color: ColorRole) -> PText {
        let style = self.ctx.typo.style(Family::Sans, Weight::Regular, false, SIZE);
        prepare_plain(self.ctx, text, style, self.lh, color, WhiteSpace::PreWrap)
    }

    fn mono(&mut self, text: &str, color: ColorRole, white_space: WhiteSpace) -> PText {
        let style = self.ctx.typo.style(Family::Mono, Weight::Regular, false, SIZE);
        prepare_plain(self.ctx, text, style, self.lh, color, white_space)
    }

    fn flag(&self, path: &str) -> (u64, Option<bool>) {
        let key = row_key(&format!("{}{path}", self.id));
        (key, self.toggles.get(&key).copied())
    }

    /// How many of a list's pages show, and the flag that shows the next.
    fn pages(&self, path: &str) -> (usize, u64) {
        (1..)
            .map(|n| (n, self.flag(&format!("{path}\u{0}page{n}"))))
            .find(|(_, (_, open))| *open != Some(true))
            .map_or((1, 0), |(n, (key, _))| (n, key))
    }

    fn clipped(&mut self, path: &str, text: &str) -> (String, Option<(u64, bool)>) {
        let line = text.replace('\r', "\\r").replace('\n', "\\n").replace('\t', "\\t");
        let Some((cut, _)) = line.char_indices().nth(STRING_CHARS) else {
            return (line, None);
        };
        let (key, open) = self.flag(&format!("{path}\u{0}all"));
        match open == Some(true) {
            true => (line, Some((key, true))),
            false => (format!("{}…", &line[..cut]), Some((key, false))),
        }
    }

    fn table(&mut self, input: Option<&Value>) {
        let Some(Value::Object(fields)) = input else { return };
        let mut fields: Vec<_> = fields.iter().collect();
        fields.sort_by_key(|(key, _)| key.as_str());
        for (key, value) in fields {
            let text = match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let (text, toggle) = self.clipped(&format!("/input/{key}"), &text);
            let key = self.sans(key, ColorRole::TextSecondary);
            let value = self.mono(&text, ColorRole::Text, WhiteSpace::PreWrap);
            self.items.push(Item::Field { key, value, toggle });
        }
    }

    fn result(&mut self, whole: &Whole) {
        match &whole.shape {
            Shape::Nothing => {}
            Shape::Tree(root) => {
                let before = self.items.len();
                self.children(root, "$", 1, before);
                if self.items.len() == before {
                    let value = self.mono(if matches!(root, Json::Array(_)) { "[]" } else { "{}" }, ColorRole::SyntaxPunctuation, WhiteSpace::Pre);
                    let key = self.mono("", ColorRole::Text, WhiteSpace::Pre);
                    self.items.push(Item::Leaf { depth: 0, key, value, toggle: None });
                }
            }
            Shape::Prose => {
                let (shown, rest) = self.page_of(whole.text.trim());
                let blocks = zeron_markdown::parser::parse_message(shown).blocks;
                let (scale, area) = (self.ctx.typo.scale, self.ctx.math_area);
                self.ctx.typo.scale = scale * prose_ratio();
                self.ctx.math_area = 0.0;
                let blocks = blocks.iter().map(|top| prepare_block(self.ctx, &top.block, 0, false)).collect();
                self.ctx.typo.scale = scale;
                self.ctx.math_area = area;
                self.items.push(Item::Prose(blocks));
                self.items.extend(rest);
            }
            Shape::Text => {
                let (shown, rest) = self.page_of(whole.text.trim_end());
                let wraps = shown.lines().any(|line| line.chars().count() > STRING_CHARS);
                let white_space = if wraps { WhiteSpace::PreWrap } else { WhiteSpace::Pre };
                let lines = shown.lines().map(|line| self.mono(&line.replace('\t', "    "), ColorRole::Text, white_space)).collect();
                self.items.push(Item::Mono { lines, wraps });
                self.items.extend(rest);
            }
        }
    }

    /// The start of a long text, in pages of lines (and of characters, for
    /// one that hardly breaks).
    fn page_of<'t>(&mut self, text: &'t str) -> (&'t str, Option<Item>) {
        let (pages, next) = self.pages("/text");
        let by_line = text.match_indices('\n').nth(pages * TEXT_LINES - 1).map(|(at, _)| at);
        let by_char = text.char_indices().nth(pages * TEXT_CHARS).map(|(at, _)| at);
        let Some(cut) = by_line.into_iter().chain(by_char).min() else {
            return (text, None);
        };
        let rest = text[cut..].lines().filter(|line| !line.is_empty()).count();
        let words = if rest > 1 { format!("Show more ({rest} lines left)") } else { "Show more".to_owned() };
        let label = self.sans(&words, ColorRole::Link);
        (&text[..cut], Some(Item::More { depth: 0, label, toggle: next }))
    }

    fn children(&mut self, value: &Json, path: &str, depth: usize, first: usize) {
        let kids: Vec<(String, &Json)> = match value {
            Json::Object(fields) => fields.iter().map(|(key, value)| (key.clone(), value)).collect(),
            Json::Array(items) => items.iter().enumerate().map(|(i, value)| (i.to_string(), value)).collect(),
            _ => return,
        };
        let (pages, next) = self.pages(path);
        for (key, value) in kids.iter().take(pages * PAGE) {
            let at = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
            self.item(key, value, &at, depth, first);
        }
        let rest = kids.len().saturating_sub(pages * PAGE);
        if rest > 0 {
            let label = self.sans(&format!("Show {} more ({rest} left)", rest.min(PAGE)), ColorRole::Link);
            self.items.push(Item::More { depth, label, toggle: next });
        }
    }

    fn item(&mut self, key: &str, value: &Json, path: &str, depth: usize, first: usize) {
        let label = self.mono(&format!("{key}:"), ColorRole::SyntaxProperty, WhiteSpace::Pre);
        let count = match value {
            Json::Object(fields) => fields.len(),
            Json::Array(items) => items.len(),
            _ => 0,
        };
        if count > 0 {
            let (toggle, pressed) = self.flag(path);
            let short = self.items.len() - first + count <= OPEN_ROWS;
            let open = pressed.unwrap_or(depth <= OPEN_DEPTH && count <= PAGE && short);
            let words = if matches!(value, Json::Object(_)) { format!("{{{count}}}") } else { format!("[{count}]") };
            let count = (!open).then(|| self.mono(&words, ColorRole::TextTertiary, WhiteSpace::Pre));
            self.items.push(Item::Node { depth, key: label, count, toggle, open });
            if open {
                self.children(value, path, depth + 1, first);
            }
            return;
        }
        let (text, color, toggle) = match value {
            Json::String(text) => {
                let (text, toggle) = self.clipped(path, text);
                (format!("\"{text}\""), ColorRole::SyntaxString, toggle)
            }
            Json::Number(n) => (n.to_string(), ColorRole::SyntaxNumber, None),
            Json::Bool(b) => (b.to_string(), ColorRole::SyntaxKeyword, None),
            Json::Null => ("null".into(), ColorRole::SyntaxComment, None),
            Json::Array(_) => ("[]".into(), ColorRole::SyntaxPunctuation, None),
            Json::Object(_) => ("{}".into(), ColorRole::SyntaxPunctuation, None),
        };
        let value = self.mono(&text, color, WhiteSpace::PreWrap);
        self.items.push(Item::Leaf { depth, key: label, value, toggle });
    }
}

fn indent(px: Px, depth: usize, w: f32) -> f32 {
    (depth.saturating_sub(1) as f32 * px.v(INDENT)).min(w * INDENT_MAX)
}

fn prose_ratio() -> f32 {
    12.0 * T / TYPE.body.0
}

impl Panel {
    pub fn place(&self, px: Px, x: f32, y: f32, w: f32, out: Option<&mut DisplayBuilder>) -> f32 {
        let gap = px.v(6.0);
        let pad = px.v(PAD);
        let v_pad = px.v(PAD - ROW_PAD);
        let inner = (w - pad * 2.0).max(1.0);
        let key_w = self
            .0
            .iter()
            .filter_map(|item| match item {
                Item::Field { key, .. } => Some(key.p.max_content_width()),
                _ => None,
            })
            .fold(0.0f32, f32::max)
            .min(inner * KEY_MAX);
        let h = self.0.iter().map(|item| item.place(px, 0.0, 0.0, inner, key_w, None)).sum::<f32>() + v_pad * 2.0;
        if let Some(o) = out {
            o.fill(x, y + gap, w, h, px.v(RADIUS), ColorRole::CodeBackground);
            o.hairline(x, y + gap, w, h, px.v(RADIUS), ColorRole::CodeBorder);
            let mut iy = y + gap + v_pad;
            for item in &self.0 {
                iy += item.place(px, x + pad, iy, inner, key_w, Some(o));
            }
        }
        h + gap * 2.0
    }

    pub fn heap_bytes(&self) -> usize {
        self.0
            .iter()
            .map(|item| match item {
                Item::Field { key, value, .. } | Item::Leaf { key, value, .. } => key.p.heap_bytes() + value.p.heap_bytes(),
                Item::Node { key, .. } => key.p.heap_bytes(),
                Item::Mono { lines, .. } => lines.iter().map(|l| l.p.heap_bytes()).sum(),
                Item::Prose(blocks) => blocks.iter().map(super::rows::block_heap_bytes).sum(),
                Item::More { label: t, .. } | Item::Retry { label: t, .. } | Item::Loading(t) | Item::Note(t) => t.p.heap_bytes(),
                Item::Rule => 0,
            })
            .sum()
    }
}

impl Item {
    fn place(&self, px: Px, x: f32, y: f32, w: f32, key_w: f32, mut out: Option<&mut DisplayBuilder>) -> f32 {
        let pad = px.v(ROW_PAD);
        let toggled = |o: &mut DisplayBuilder, toggle: (u64, bool), h: f32, label: &str| {
            o.widget(WidgetKind::ToolToggle { detail: toggle.0, open: toggle.1 }, (x, y, w, h), Some(label.to_owned()));
        };
        match self {
            Item::Field { key, value, toggle } => {
                let vx = key_w + px.v(KEY_GAP);
                let vw = (w - vx).max(1.0);
                if let Some(o) = out.as_deref_mut() {
                    place_text_lines(key, x, y + pad, key_w + 1.0, 1, px, o);
                }
                let h = place_text(value, x + vx, y + pad, vw, out.as_deref_mut()).max(key.lh) + pad * 2.0;
                if let Some(o) = out {
                    if let Some(toggle) = toggle {
                        toggled(o, *toggle, h, key.p.text());
                    }
                }
                h
            }
            Item::Leaf { depth, key, value, toggle } => {
                let kx = indent(px, *depth, w) + px.v(CHEVRON);
                let kw = key.p.max_content_width().min((w - kx) * 0.5);
                let vx = kx + kw + px.v(6.0);
                let vw = (w - vx).max(1.0);
                if let Some(o) = out.as_deref_mut() {
                    place_text_lines(key, x + kx, y + pad, kw + 1.0, 1, px, o);
                }
                let h = place_text(value, x + vx, y + pad, vw, out.as_deref_mut()).max(key.lh) + pad * 2.0;
                if let Some(o) = out {
                    if let Some(toggle) = toggle {
                        toggled(o, *toggle, h, key.p.text());
                    }
                }
                h
            }
            Item::Node { depth, key, count, toggle, open } => {
                let h = key.lh + pad * 2.0;
                if let Some(o) = out {
                    let cs = px.v(CHEVRON - 3.0);
                    let cx = x + indent(px, *depth, w);
                    let kx = cx + px.v(CHEVRON);
                    let name = if *open { "tool-alt-arrow-down" } else { "tool-alt-arrow-right" };
                    o.widget(WidgetKind::Icon { name: name.into(), color: ColorRole::TextTertiary }, (cx, y + (h - cs) / 2.0, cs, cs), None);
                    let tail = count.as_ref().map_or(0.0, |c| c.p.max_content_width() + px.v(6.0));
                    let kw = key.p.max_content_width().min((x + w - kx - tail).max(1.0));
                    place_text_lines(key, kx, y + pad, kw + 1.0, 1, px, o);
                    if let Some(count) = count {
                        place_text(count, kx + kw + px.v(6.0), y + pad, count.p.max_content_width() + 1.0, Some(o));
                    }
                    toggled(o, (*toggle, *open), h, key.p.text());
                }
                h
            }
            Item::More { depth, label, toggle } => {
                let h = px.v(RETRY_H);
                if let Some(o) = out {
                    let lx = indent(px, *depth, w) + if *depth > 0 { px.v(CHEVRON) } else { 0.0 };
                    place_text_lines(label, x + lx, y + (h - label.lh) / 2.0, (w - lx).max(1.0), 1, px, o);
                    toggled(o, (*toggle, false), h, label.p.text());
                }
                h
            }
            Item::Rule => {
                let h = px.v(9.0);
                if let Some(o) = out {
                    let pad = px.v(PAD);
                    o.fill(x - pad, y + (h - 1.0) / 2.0, w + pad * 2.0, 1.0, 0.0, ColorRole::CodeBorder);
                }
                h
            }
            Item::Prose(blocks) => {
                let small = Px(px.0 * prose_ratio());
                place_stack(blocks, small, x, y + pad, w, PARA_GAP, out) + pad * 2.0
            }
            Item::Mono { lines, wraps: true } => {
                let mut h = pad;
                for line in lines {
                    h += place_text(line, x, y + h, w, out.as_deref_mut()).max(line.lh);
                }
                h + pad
            }
            Item::Mono { lines, wraps: false } => {
                let h: f32 = lines.iter().map(|line| line.lh).sum();
                if let Some(o) = out {
                    let widest = lines.iter().map(|line| line.p.max_content_width()).fold(0.0f32, f32::max);
                    o.begin_scroller(x, y + pad, w, h, (widest + px.v(8.0)).max(w));
                    let mut ly = 0.0;
                    for line in lines {
                        place_text(line, 0.0, ly, line.p.max_content_width() + 1.0, Some(o));
                        ly += line.lh;
                    }
                    o.end_scroller();
                }
                h + pad * 2.0
            }
            Item::Loading(words) => {
                let side = px.v(14.0);
                let tx = side + px.v(8.0);
                let h = words.lh + pad * 2.0;
                if let Some(o) = out {
                    o.widget(WidgetKind::Spinner, (x, y + (h - side) / 2.0, side, side), None);
                    place_text_lines(words, x + tx, y + pad, (w - tx).max(1.0), 1, px, o);
                }
                h
            }
            Item::Note(words) => place_text(words, x, y + pad, w, out) + pad * 2.0,
            Item::Retry { label, url } => {
                let h = px.v(RETRY_H);
                if let Some(o) = out {
                    let lw = label.p.max_content_width();
                    place_text(label, x, y + (h - label.lh) / 2.0, lw + 1.0, Some(&mut *o));
                    o.links.push(LinkHit { x, y, w: lw, h, url: url.clone(), scroller: o.scroller });
                }
                h
            }
        }
    }
}
