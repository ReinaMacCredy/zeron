use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use zeron_markdown::parser::{Block, InlineRun};
use zeron_proto::device_paths::drive_path;
use zeron_text::WhiteSpace;

use super::display::{ColorRole, DisplayBuilder, LinkHit, WidgetKind};
use super::file_icons::{basename, file_icon_asset};
use super::markdown::{Ctx, PBlock, PText, Px, place, prepare_block, prepare_plain};
use super::rows::place_text_lines;
use super::style::{Family, TYPE, Weight};

pub const FILE_SCHEME: &str = "zeron-file-card";
pub(crate) const MOST: usize = 12;
const STALE: Duration = Duration::from_secs(5);

pub enum Ask {
    Folder(String),
    Outside(String),
}

pub struct FileScope {
    pub cwd: String,
    pub ask: Box<dyn Fn(Ask) + Send + Sync>,
}

impl std::fmt::Debug for FileScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileScope").field("cwd", &self.cwd).finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub path: String,
    pub outside: bool,
}

fn decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn clean(path: &str) -> bool {
    if path.chars().any(|c| c == '\\' || c == '?' || c.is_control()) {
        return false;
    }
    path.split('/')
        .enumerate()
        .all(|(i, part)| !((part.is_empty() && i != 0) || part == "." || part == ".."))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn without_fragment(target: &str) -> &str {
    match target.rsplit_once('#') {
        Some((path, frag)) if !frag.contains('/') => path,
        _ => target,
    }
}

fn without_line(target: &str) -> &str {
    let Some((before, last)) = target.rsplit_once(':') else {
        return target;
    };
    if let Some((a, b)) = last.split_once('-') {
        return if digits(a) && digits(b) { before } else { target };
    }
    if !digits(last) {
        return target;
    }
    match before.rsplit_once(':') {
        Some((before, mid)) if digits(mid) => before,
        _ => before,
    }
}

fn named(path: &str) -> bool {
    basename(path).contains('.')
}

// (A Windows device's chat, in `root` `C:\…`: its paths come with `\` or `/`, are read
// with `/`, and its folder is the same whatever the case. `~/…` is under its
// device's home, which the read asks that device for.)
pub(crate) fn resolve(target: &str, root: &str) -> Option<Place> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let windows = drive_path(root);
    if let Some(mention) = target.strip_prefix("zeron-file:") {
        let path = decode(mention)?;
        let path = if windows { path.replace('\\', "/") } else { path };
        let ok = !path.ends_with('/') && !path.contains(':') && !path.starts_with('/') && clean(&path);
        return ok.then_some(Place { path, outside: false });
    }
    let (raw, file_url) = match target.strip_prefix("file://") {
        Some(rest) if rest.starts_with('/') && !rest.contains('?') => (rest, true),
        Some(_) => return None,
        None if target.contains("://") || target.starts_with("mailto:") => return None,
        None => (target, false),
    };
    let raw = if windows { raw.replace('\\', "/") } else { raw.to_owned() };
    let bare = without_line(without_fragment(&raw));
    let mut path = if bare.contains('%') { decode(bare).unwrap_or_else(|| bare.to_owned()) } else { bare.to_owned() };
    // (`file:///C:/…`: a Windows device's file by its URL; by its whole path while the folder isn't known.)
    let drive_url = file_url && path.strip_prefix('/').is_some_and(drive_path);
    if drive_url {
        if !root.is_empty() && !windows {
            return None;
        }
        path.remove(0);
    }
    if path.is_empty() || !clean(&path) {
        return None;
    }
    if path.starts_with('/') || ((windows || drive_url) && drive_path(&path)) {
        if path.len() == 1 || path.starts_with("//") || path.ends_with('/') || (!file_url && !named(&path)) {
            return None;
        }
        let root = if windows { root.replace('\\', "/") } else { root.to_owned() };
        let root = root.trim_end_matches('/');
        let inside = (!root.is_empty())
            .then(|| {
                let head = path.get(..root.len())?;
                let same = if windows { head.eq_ignore_ascii_case(root) } else { head == root };
                path[root.len()..].strip_prefix('/').filter(|_| same)
            })
            .flatten()
            .filter(|rest| !rest.is_empty());
        return Some(match inside {
            Some(rest) => Place { path: rest.to_owned(), outside: false },
            None => Place { path, outside: true },
        });
    }
    if !file_url && path.starts_with("~/") && named(&path) {
        return Some(Place { path, outside: true });
    }
    let scheme = path
        .split_once(':')
        .is_some_and(|(s, _)| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    if file_url || path.starts_with('~') || scheme || !named(&path) {
        return None;
    }
    Some(Place { path, outside: false })
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    pub target: String,
    pub words: String,
}

fn whole_path(line: &str) -> bool {
    let spaced = line.chars().any(char::is_whitespace);
    let ext = line.rsplit_once('.').is_some_and(|(_, e)| !e.is_empty() && e.chars().all(|c| c.is_alphanumeric() || c == '_'));
    let second = line
        .char_indices()
        .any(|(i, c)| c.is_whitespace() && line[i + c.len_utf8()..].starts_with('/'));
    line.starts_with('/') && spaced && !second && ext
}

fn refs(runs: &[InlineRun], out: &mut Vec<Item>, seen: &mut HashSet<String>) -> bool {
    let mut add = |target: &str, words: &str, out: &mut Vec<Item>| {
        if seen.insert(target.to_owned()) {
            out.push(Item { target: target.to_owned(), words: words.to_owned() });
        }
        out.len() <= MOST
    };
    let mut prev: Option<&str> = None;
    for run in runs {
        if run.style.image.is_some() || run.style.math {
            return false;
        }
        let link = run.style.link.as_deref();
        if let Some(a) = link {
            let web = a.starts_with("http://") || a.starts_with("https://") || a.starts_with("mailto:");
            if web || (a.starts_with("zeron-") && !a.starts_with("zeron-file:")) {
                return false;
            }
            if prev != Some(a) && !add(a, &run.text, out) {
                return false;
            }
        } else {
            for line in run.text.split('\n') {
                let whole = line.trim();
                if whole_path(whole) {
                    if !add(whole, whole, out) {
                        return false;
                    }
                    continue;
                }
                for word in line.split_whitespace() {
                    if !word.contains(['.', '/']) || !add(word, word, out) {
                        return false;
                    }
                }
            }
        }
        prev = link;
    }
    true
}

pub(crate) fn items_of(block: &Block) -> Option<Vec<Item>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let ok = match block {
        Block::Paragraph { runs } => refs(runs, &mut out, &mut seen),
        Block::List { items, .. } => items.iter().all(|item| match item.as_slice() {
            [Block::Paragraph { runs }] => refs(runs, &mut out, &mut seen),
            _ => false,
        }),
        _ => false,
    };
    (ok && !out.is_empty()).then_some(out)
}

pub(crate) fn led(block: &Block) -> Option<(Block, Vec<Item>)> {
    let Block::Paragraph { runs } = block else {
        return None;
    };
    for (i, run) in runs.iter().enumerate() {
        if run.style.link.is_some() || run.style.code || run.style.image.is_some() {
            continue;
        }
        for (p, _) in run.text.match_indices(':') {
            let after = &run.text[p + 1..];
            if !after.is_empty() && !after.starts_with(char::is_whitespace) {
                continue;
            }
            let mut lead = runs[..i].to_vec();
            lead.push(InlineRun { text: run.text[..=p].to_owned(), style: run.style.clone() });
            let mut tail = Vec::new();
            if !after.trim().is_empty() {
                tail.push(InlineRun { text: after.to_owned(), style: run.style.clone() });
            }
            tail.extend_from_slice(&runs[i + 1..]);
            let mut items = Vec::new();
            let whole = !tail.is_empty()
                && refs(&tail, &mut items, &mut HashSet::new())
                && !items.is_empty()
                && items.iter().all(|it| it.target.starts_with('/') || it.target.starts_with("~/"));
            let words = lead.iter().any(|l| !l.text.trim().is_empty() && l.text != ":");
            if whole && words {
                return Some((Block::Paragraph { runs: lead }, items));
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Found {
    pub place: Place,
    pub size: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Known {
    pub cwd: String,
    found: HashMap<Place, Option<u64>>,
    asked: HashMap<(bool, String), Option<Instant>>,
    pub rev: u64,
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

impl Known {
    /// Whether the chat was in another folder until now: nothing found there counts here.
    pub fn enter(&mut self, cwd: &str) -> bool {
        let moved = self.cwd != cwd;
        if moved {
            *self = Self { cwd: cwd.to_owned(), rev: self.rev + 1, ..Default::default() };
        }
        moved
    }

    fn find(&mut self, place: &Place, scope: &FileScope) -> Option<Option<u64>> {
        if let Some(size) = self.found.get(place) {
            return Some(*size);
        }
        let key = if place.outside { (true, place.path.clone()) } else { (false, dir_of(&place.path).to_owned()) };
        let due = match self.asked.get(&key) {
            None => true,
            Some(None) => false,
            Some(Some(at)) => at.elapsed() > STALE,
        };
        if due {
            let ask = if key.0 { Ask::Outside(key.1.clone()) } else { Ask::Folder(key.1.clone()) };
            self.asked.insert(key, None);
            (scope.ask)(ask);
        }
        None
    }

    /// The answers of a view before may be old, and those on their way went to that view.
    pub fn ask_again(&mut self, scope: &FileScope) {
        for ((outside, path), answered) in &mut self.asked {
            *answered = None;
            (scope.ask)(if *outside { Ask::Outside(path.clone()) } else { Ask::Folder(path.clone()) });
        }
    }

    pub fn all(&mut self, items: &[Item], scope: &FileScope) -> Option<Vec<Found>> {
        let mut out = Vec::with_capacity(items.len());
        let mut every = true;
        for item in items {
            let found = resolve(&item.target, &scope.cwd).and_then(|place| {
                let size = self.find(&place, scope)?;
                Some(Found { place, size })
            });
            match found {
                Some(found) => out.push(found),
                None => every = false,
            }
        }
        every.then_some(out)
    }

    pub fn folder(&mut self, dir: String, listed: Option<(Vec<(String, Option<u64>)>, bool)>) {
        if let Some((files, whole)) = listed {
            if whole {
                self.found.retain(|place, _| place.outside || dir_of(&place.path) != dir);
            }
            for (path, size) in files {
                self.found.insert(Place { path, outside: false }, size);
            }
        }
        self.asked.insert((false, dir), Some(Instant::now()));
        self.rev += 1;
    }

    pub fn outside(&mut self, path: String, size: Option<u64>) {
        let place = Place { path: path.clone(), outside: true };
        match size {
            Some(size) => {
                self.found.insert(place, Some(size));
            }
            None => {
                self.found.remove(&place);
            }
        }
        self.asked.insert((true, path), Some(Instant::now()));
        self.rev += 1;
    }
}

struct Line {
    icon: String,
    name: PText,
    folder: Option<PText>,
    detail: PText,
    url: String,
}

pub(crate) struct Card {
    lead: Option<PBlock>,
    head: Option<(PText, PText)>,
    lines: Vec<Line>,
    pub sig: u64,
}

pub(crate) fn sig(lead: bool, files: &[Found], cwd: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (lead, cwd).hash(&mut h);
    for f in files {
        f.place.hash(&mut h);
        f.size.hash(&mut h);
    }
    h.finish()
}

fn kind_of(name: &str) -> String {
    match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()) {
        Some(ext) if ext == "md" || ext == "markdown" => "Markdown".into(),
        Some(ext) if ext == "txt" => "Text".into(),
        Some(ext) if !ext.is_empty() && !ext.contains('/') => ext.to_uppercase(),
        _ => "File".into(),
    }
}

fn bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    let n = n as f64;
    if n < KB {
        format!("{n} bytes")
    } else if n < KB * KB {
        format!("{:.0} KB", n / KB)
    } else if n < 10.0 * KB * KB {
        format!("{:.1} MB", n / (KB * KB))
    } else {
        format!("{:.0} MB", n / (KB * KB))
    }
}

fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn open_link(path: &str) -> String {
    format!("{FILE_SCHEME}://open?path={}&name={}&outside=0", escaped(path), escaped(basename(path)))
}

fn folder_of(f: &Found, root: &str) -> String {
    let dir = dir_of(&f.place.path);
    if f.place.outside || !dir.is_empty() {
        return dir.to_owned();
    }
    basename(root.trim_end_matches('/')).to_owned()
}

pub(crate) fn card(ctx: &mut Ctx, lead: Option<&Block>, files: &[Found], root: &str) -> Card {
    let (small, small_lh) = TYPE.small;
    let small_lh = ctx.typo.px(small_lh);
    let name_lh = ctx.typo.px(TYPE.body.1 - 3.0);
    let medium = ctx.typo.style(Family::Sans, Weight::Medium, false, TYPE.body.0 - 1.5);
    let head_face = ctx.typo.style(Family::Sans, Weight::Medium, false, small);
    let quiet = ctx.typo.style(Family::Sans, Weight::Regular, false, small);
    let plain = |ctx: &mut Ctx, text: &str, face, lh, color| prepare_plain(ctx, text, face, lh, color, WhiteSpace::Pre);
    let first = files.first().map(|f| folder_of(f, root)).unwrap_or_default();
    let head = (files.len() > 1).then(|| {
        (
            plain(ctx, basename(&first), head_face, small_lh, ColorRole::Text),
            plain(ctx, &format!("{} files", files.len()), quiet, small_lh, ColorRole::TextTertiary),
        )
    });
    let lines = files
        .iter()
        .map(|f| {
            let name = basename(&f.place.path);
            let kind = kind_of(name);
            let detail = f.size.map_or(kind.clone(), |size| format!("{kind} · {}", bytes(size)));
            let folder = Some(folder_of(f, root)).filter(|here| *here != first && !here.is_empty());
            Line {
                icon: file_icon_asset(name),
                name: plain(ctx, name, medium, name_lh, ColorRole::Text),
                folder: folder.map(|here| plain(ctx, &here, quiet, small_lh, ColorRole::TextTertiary)),
                detail: plain(ctx, &detail, quiet, small_lh, ColorRole::TextTertiary),
                url: format!(
                    "{FILE_SCHEME}://open?path={}&name={}&outside={}",
                    escaped(&f.place.path),
                    escaped(name),
                    f.place.outside as u8
                ),
            }
        })
        .collect();
    Card {
        lead: lead.map(|block| prepare_block(ctx, block, 0, false)),
        head,
        lines,
        sig: sig(lead.is_some(), files, root),
    }
}

const WIDEST: f32 = 560.0;
const HEAD_H: f32 = 34.0;
const LINE_H: f32 = 44.0;
const PAD: f32 = 12.0;

pub(crate) fn place_card(c: &Card, px: Px, x: f32, top: f32, cw: f32, mut out: Option<&mut DisplayBuilder>) -> f32 {
    let d = |v: f32| px.v(v);
    let mut y = top;
    if let Some(lead) = &c.lead {
        y += place(lead, px, x, y, cw, out.as_deref_mut()) + d(super::markdown::geom::PARA_GAP);
    }
    let w = cw.min(d(WIDEST));
    let (head_h, line_h, pad) = (d(HEAD_H), d(LINE_H), d(PAD));
    let h = c.head.as_ref().map_or(0.0, |_| head_h) + line_h * c.lines.len() as f32;
    let Some(o) = out else {
        return y + h - top;
    };
    o.hairline(x, y, w, h, d(12.0), ColorRole::CardBorder);
    let right = x + w - pad;
    let mut ly = y;
    if let Some((folder, count)) = &c.head {
        let icon = d(14.0);
        o.widget(
            WidgetKind::Icon { name: "tool-folder-with-files".into(), color: ColorRole::TextTertiary },
            (x + pad, ly + (head_h - icon) / 2.0, icon, icon),
            None,
        );
        let tx = x + pad + icon + d(8.0);
        let count_w = count.p.max_content_width().ceil();
        let name_w = folder.p.max_content_width().ceil().min((right - tx - count_w - d(8.0)).max(d(20.0)));
        place_text_lines(folder, tx, ly + (head_h - folder.lh) / 2.0, name_w, 1, px, o);
        place_text_lines(count, tx + name_w + d(8.0), ly + (head_h - count.lh) / 2.0, count_w + 1.0, 1, px, o);
        ly += head_h;
        o.fill(x, ly, w, 1.0, 0.0, ColorRole::CardBorder);
    }
    for (i, line) in c.lines.iter().enumerate() {
        let icon = d(16.0);
        let tx = x + pad + icon + d(8.0);
        if i > 0 {
            o.fill(tx, ly, x + w - tx, 1.0, 0.0, ColorRole::CardBorder);
        }
        o.widget(
            WidgetKind::Icon { name: line.icon.clone(), color: ColorRole::TextSecondary },
            (x + pad, ly + (line_h - icon) / 2.0, icon, icon),
            None,
        );
        let detail_w = line.detail.p.max_content_width().ceil();
        let room = (right - detail_w - d(10.0) - tx).max(d(40.0));
        let name_w = line.name.p.max_content_width().ceil().min(room);
        place_text_lines(&line.name, tx, ly + (line_h - line.name.lh) / 2.0, name_w, 1, px, o);
        if let Some(folder) = &line.folder {
            let fx = tx + name_w + d(8.0);
            let fw = (tx + room - fx).min(d(180.0));
            if fw >= d(40.0) {
                place_text_lines(folder, fx, ly + (line_h - folder.lh) / 2.0, fw, 1, px, o);
            }
        }
        place_text_lines(&line.detail, right - detail_w, ly + (line_h - line.detail.lh) / 2.0, detail_w + 1.0, 1, px, o);
        o.links.push(LinkHit { x, y: ly, w, h: line_h, url: line.url.clone(), scroller: o.scroller });
        ly += line_h;
    }
    y + h - top
}

pub(crate) fn heap_bytes(c: &Card) -> usize {
    let text = |t: &PText| t.p.heap_bytes();
    c.head.as_ref().map_or(0, |(a, b)| text(a) + text(b))
        + c.lines
            .iter()
            .map(|l| text(&l.name) + text(&l.detail) + l.folder.as_ref().map_or(0, text) + l.url.len() + l.icon.len())
            .sum::<usize>()
}
