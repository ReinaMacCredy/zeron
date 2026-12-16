//! A file opened on the phone, laid out as the desktop's file panel shows it:
//! Markdown as its preview, anything else as numbered, highlighted lines.

use std::ops::Range;
use std::sync::Arc;

use zeron_text::{OverflowWrap, PrepareOptions, Span, WhiteSpace};

use super::display::{ColorRole, Decoration, DisplayBuilder};
use super::markdown::{Ctx, PBlock, PText, Px, SpanPaint, highlight_cover, place_text, prepare_plain};
use super::rows::{Content, Gap, Placed, RowBuilder, RowCore, RowKind, next_version, quick_hash, row_key};
use super::style::{Family, TYPE, Weight, baseline};

#[derive(Debug, Clone)]
pub struct Document {
    pub path: String,
    pub text: String,
    /// A Markdown file as its source rather than its preview.
    pub source: bool,
}

pub(crate) struct Lines {
    pub numbers: Vec<PText>,
    pub code: Vec<PText>,
    pub gutter: f32,
}

/// A row is drawn into one layer, so it holds at most this many lines or
/// bytes, and a longer line (minified JSON) is cut into pieces.
const ROW_LINES: usize = 16;
const ROW_BYTES: usize = 1024;
const GUTTER_GAP: f32 = 14.0;

/// The extensions the desktop's file panel previews as Markdown.
pub fn is_markdown(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdx"))
}

impl RowBuilder {
    pub(crate) fn document_rows(&mut self, ctx: &mut Ctx, doc: &Document) -> Vec<Placed> {
        if is_markdown(&doc.path) && !doc.source {
            return self
                .text_blocks(ctx, "document", &doc.text, false)
                .into_iter()
                .enumerate()
                .map(|(i, (_, core))| {
                    let heading = matches!(core.content, Content::Block(PBlock::Heading(_)));
                    let gap = if i == 0 { Gap::First } else if heading { Gap::Heading } else { Gap::Block };
                    Placed { core, gap }
                })
                .collect();
        }
        let sig = quick_hash(&doc.path) ^ quick_hash(&doc.text).rotate_left(1);
        if let Some((s, rows)) = &self.document
            && *s == sig
        {
            return rows.clone();
        }
        let rows = code_rows(ctx, &doc.path, &doc.text);
        self.document = Some((sig, rows.clone()));
        rows
    }
}

fn code_rows(ctx: &mut Ctx, path: &str, text: &str) -> Vec<Placed> {
    let text = text.replace("\r\n", "\n");
    let source = text.strip_suffix('\n').unwrap_or(&text);
    let cover = highlight_cover(source, Some(path), None, zeron_syntax::DEFAULT_MAX_SOURCE_BYTES);
    let (size, lh) = TYPE.code;
    let style = ctx.typo.style(Family::Mono, Weight::Regular, false, size);
    let lh = ctx.typo.px(lh);
    let mut lines: Vec<Range<usize>> = Vec::new();
    let mut start = 0;
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            lines.push(start..i);
            start = i + 1;
        }
    }
    lines.push(start..source.len());
    let widest = prepare_plain(ctx, &lines.len().to_string(), style, lh, ColorRole::TextTertiary, WhiteSpace::Pre);
    let gutter = widest.p.max_content_width().ceil();
    let mut pieces_of_lines: Vec<(Option<usize>, Range<usize>)> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let mut s = line.start;
        loop {
            let mut e = (s + ROW_BYTES).min(line.end);
            while !source.is_char_boundary(e) {
                e -= 1;
            }
            if e < line.end
                && let Some(space) = source[s..e].rfind(' ').filter(|i| *i > ROW_BYTES / 2)
            {
                e = s + space + 1;
            }
            pieces_of_lines.push(((s == line.start).then_some(i + 1), s..e));
            if e >= line.end {
                break;
            }
            s = e;
        }
    }
    let mut chunks: Vec<&[(Option<usize>, Range<usize>)]> = Vec::new();
    let (mut from, mut bytes) = (0, 0);
    for (i, (_, r)) in pieces_of_lines.iter().enumerate() {
        if i > from && (i - from == ROW_LINES || bytes + r.len() > ROW_BYTES) {
            chunks.push(&pieces_of_lines[from..i]);
            (from, bytes) = (i, 0);
        }
        bytes += r.len();
    }
    chunks.push(&pieces_of_lines[from..]);
    let mut at = 0;
    let mut rows = Vec::with_capacity(chunks.len());
    for (ci, chunk) in chunks.into_iter().enumerate() {
        let mut numbers = Vec::with_capacity(chunk.len());
        let mut code = Vec::with_capacity(chunk.len());
        for (n, range) in chunk {
            let n = n.map(|n| n.to_string()).unwrap_or_default();
            numbers.push(prepare_plain(ctx, &n, style, lh, ColorRole::TextTertiary, WhiteSpace::Pre));
            while cover.get(at).is_some_and(|(r, _)| r.end <= range.start) {
                at += 1;
            }
            let mut pieces: Vec<(Range<usize>, ColorRole)> = Vec::new();
            let mut i = at;
            while let Some((r, color)) = cover.get(i).filter(|(r, _)| r.start < range.end) {
                let (s, e) = (r.start.max(range.start), r.end.min(range.end));
                if s < e {
                    pieces.push((s - range.start..e - range.start, *color));
                }
                i += 1;
            }
            let line = &source[range.clone()];
            let spans: Vec<Span> = pieces
                .iter()
                .map(|(r, _)| Span { range: r.clone(), style: style.id, pad_start: 0.0, pad_end: 0.0, atomic: false, inline_box: None })
                .collect();
            let p = zeron_text::prepare(
                &ctx.typo.book,
                ctx.cache,
                line,
                &spans,
                &PrepareOptions { white_space: WhiteSpace::PreWrap, overflow_wrap: OverflowWrap::Anywhere, tab_size: 4 },
            );
            code.push(PText {
                p,
                lh,
                base: baseline(lh, style),
                paints: pieces
                    .iter()
                    .map(|(_, color)| SpanPaint { color: *color, decoration: Decoration::None, link: None, chip: false })
                    .collect(),
                links: Vec::new(),
                chip: (0.0, 0.0),
                badges: Vec::new(),
                marks: Vec::new(),
                math: Vec::new(),
            });
        }
        let first = chunk.first().map_or(0, |(_, r)| r.start);
        let last = chunk.last().map_or(0, |(_, r)| r.end);
        rows.push(Placed {
            core: Arc::new(RowCore {
                key: row_key(&format!("document.lines.{ci}")),
                version: next_version(),
                kind: RowKind::Markdown,
                entry_id: Arc::from("document"),
                content: Content::Lines(Lines { numbers, code, gutter }),
                copy_text: source[first..last].to_owned(),
            }),
            gap: if ci == 0 { Gap::First } else { Gap::Flush },
        });
    }
    rows
}

pub(crate) fn place_lines(l: &Lines, px: Px, x: f32, y: f32, width: f32, mut out: Option<&mut DisplayBuilder>) -> f32 {
    let code_x = x + l.gutter + px.v(GUTTER_GAP);
    let code_w = (width - (code_x - x)).max(1.0);
    let mut h = 0.0;
    for (number, code) in l.numbers.iter().zip(&l.code) {
        let top = y + h;
        let line_h = place_text(code, code_x, top, code_w, out.as_deref_mut()).max(code.lh);
        if let Some(out) = out.as_deref_mut() {
            let w = number.p.max_content_width();
            place_text(number, x + l.gutter - w, top, w + 1.0, Some(out));
        }
        h += line_h;
    }
    h
}

pub(crate) fn heap_bytes(l: &Lines) -> usize {
    l.numbers.iter().chain(&l.code).map(|t| t.p.heap_bytes()).sum()
}
