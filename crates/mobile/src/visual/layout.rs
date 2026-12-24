use std::collections::HashMap;

use zeron_text::SegmentBreak;
use zeron_visual::{Align, Axis, HandlerId, Justify, Node, NodeKind, TextSize, Weight};

use super::chart;
use super::held::{Held, Sent, Step};
use super::paint::{Face, Mark, Paint, Para, TextCtx};
use super::palette::Palette;
use super::{ControlKind, SurfaceGesture, VisualControl, VisualReading};

pub(crate) mod metrics {
    pub const BUTTON_H: f32 = 32.0;
    pub const BUTTON_PAD: f32 = 14.0;
    pub const TAB_H: f32 = 30.0;
    pub const TAB_PAD: f32 = 12.0;
    pub const TAB_GAP: f32 = 2.0;
    pub const TOGGLE_W: f32 = 36.0;
    pub const TOGGLE_H: f32 = 22.0;
    pub const TOGGLE_GAP: f32 = 10.0;
    pub const SLIDER_TRACK: f32 = 4.0;
    pub const SLIDER_THUMB: f32 = 14.0;
    pub const TABLE_CELL_PAD: f32 = 12.0;
    pub const TABLE_CELL_PAD_Y: f32 = 8.0;
    /// Where a table's columns are pressed for room.
    pub const TABLE_CELL_PAD_TIGHT: f32 = 5.0;
    pub const QUIET_H: f32 = 32.0;
    pub const QUIET_PAD: f32 = 7.0;
    pub const FIELD_H: f32 = 40.0;
    pub const FIELD_PAD: f32 = 12.0;
    /// The least a child that fills a row's spare width gets of a crowded one.
    pub const FLEX_MIN: f32 = 96.0;
    /// The least a chart, a figure or prose reads in: side by side only where each gets as much.
    pub const CHART_MIN: f32 = 160.0;
    pub const FIGURE_MIN: f32 = 100.0;
    pub const PROSE_MIN: f32 = 110.0;
    pub const WORD_MAX: f32 = 150.0;
    pub const FRAME_X: f32 = 15.0;
    pub const FRAME_TOP: f32 = 12.0;
    pub const FRAME_BOTTOM: f32 = 13.0;
    /// A drawn table is one picture: past this many rows a chart's says how many are left.
    pub const DATA_ROWS: usize = 100;
}
use metrics::*;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SurfaceNode {
    Canvas(zeron_visual::Canvas),
    Scene(zeron_visual::SceneNode),
    Shader(zeron_visual::ShaderNode),
    Chart {
        chart: Box<zeron_visual::Chart>,
        legend: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SurfaceSpec {
    pub id: u64,
    pub rect: [f32; 4],
    pub node: SurfaceNode,
}

impl SurfaceSpec {
    pub fn size(&self) -> (f32, f32) {
        (self.rect[2], self.rect[3])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ActionArg {
    None,
    Bool(bool),
    Text(String),
    Slider { min: f64, max: f64, step: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Field {
    pub key: String,
    pub on_change: Option<HandlerId>,
    pub on_submit: Option<HandlerId>,
    /// The words before what is typed, and what sending it settles.
    pub send: Option<(String, Sent)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Call(HandlerId, ActionArg),
    Choose(HandlerId, Vec<String>),
    Fold {
        key: String,
        open: bool,
        on_toggle: Option<HandlerId>,
    },
    Data(String),
    Quiz(String, Step),
    Send {
        text: String,
        on_click: Option<HandlerId>,
        sent: Sent,
    },
    Field(Field),
    Submit(u64, Field),
    Reset,
    /// The app's own: a link, an error's menu.
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ControlSpec {
    pub control: VisualControl,
    pub action: Action,
    /// How many texts were said before it.
    pub after: usize,
}

#[derive(Default)]
pub(crate) struct Laid {
    pub height: f32,
    pub paint: Paint,
    pub surfaces: Vec<SurfaceSpec>,
    pub controls: Vec<ControlSpec>,
    pub reading: Vec<VisualReading>,
}

#[derive(Clone, Copy)]
struct LaidMark {
    paint: Mark,
    surfaces: usize,
    controls: usize,
}

impl Laid {
    fn mark(&self) -> LaidMark {
        LaidMark {
            paint: self.paint.mark(),
            surfaces: self.surfaces.len(),
            controls: self.controls.len(),
        }
    }

    /// The texts and controls in the order they read. A text on a control is that control's to
    /// say; a row that acts and has no name of its own is named by the texts in it.
    fn read(&mut self) {
        let said = std::mem::take(&mut self.paint.said);
        let holds = |c: &VisualControl, [x, y, w, h]: [f32; 4]| {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            cx >= c.x && cx <= c.x + c.w && cy >= c.y && cy <= c.y + c.h
        };
        let mut names: HashMap<usize, Vec<String>> = HashMap::new();
        let mut order: Vec<(usize, usize, VisualReading)> = Vec::new();
        for (ix, one) in said.into_iter().enumerate() {
            let mut on = self.controls.iter().enumerate();
            let holder = on.rfind(|(_, c)| holds(&c.control, one.rect));
            match holder {
                Some((at, c)) if c.control.label.is_empty() => {
                    names.entry(at).or_default().push(one.text)
                }
                Some(_) => {}
                None => {
                    let [x, y, w, h] = one.rect;
                    let text = one.text;
                    order.push((ix, 1, VisualReading::Text { text, x, y, w, h }));
                }
            }
        }
        for (at, name) in names {
            self.controls[at].control.label = name.join(", ");
        }
        for c in &self.controls {
            order.push((c.after, 0, VisualReading::Control { id: c.control.id }));
        }
        order.sort_by_key(|(at, text, _)| (*at, *text));
        self.reading = order.into_iter().map(|(_, _, item)| item).collect();
    }

    fn shift(&mut self, from: LaidMark, to: LaidMark, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.paint.shift_between(from.paint, to.paint, dx, dy);
        for s in &mut self.surfaces[from.surfaces..to.surfaces] {
            s.rect[0] += dx;
            s.rect[1] += dy;
        }
        for c in &mut self.controls[from.controls..to.controls] {
            c.control.x += dx;
            c.control.y += dy;
            if let ControlKind::Slider { track_x, .. } = &mut c.control.kind {
                *track_x += dx;
            }
        }
    }
}

pub(crate) fn stable_id(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn node_key(node: &Node, path: &str) -> String {
    match &node.key {
        Some(key) => format!("key:{key}"),
        None => path.to_owned(),
    }
}

#[cfg(test)]
pub(crate) fn lay_out(ctx: &mut TextCtx, palette: &Palette, tree: &Node, width: f32) -> Laid {
    let mut held = Held::default();
    let mut layouter = Layouter::new(ctx, palette, &mut held);
    let height = layouter.place(tree, "0", 0.0, 0.0, width);
    let mut out = layouter.out;
    out.height = height;
    out
}

pub(crate) enum Body<'a> {
    Tree(&'a Node),
    Loading,
    Failed(&'a str),
}

pub(crate) struct Sheet<'a> {
    /// A reply's own fence has none.
    pub title: Option<&'a str>,
    pub caption: Option<&'a str>,
    pub reset: bool,
    pub body: Body<'a>,
    /// It shows, and stopped answering.
    pub stopped: Option<&'a str>,
}

pub(crate) fn lay_out_line(ctx: &mut TextCtx, text: &str, color: super::Rgba, width: f32) -> Laid {
    let mut laid = Laid::default();
    let para = ctx.line(text, Face::new(TextSize::Sm, Weight::Regular), color);
    laid.height = laid
        .paint
        .para(ctx, &para, 0.0, 0.0, width, Align::Start, false);
    laid.read();
    laid
}

pub(crate) fn lay_out_sheet(
    ctx: &mut TextCtx,
    palette: &Palette,
    held: &mut Held,
    sheet: &Sheet,
    width: f32,
) -> Laid {
    let mut layouter = Layouter::new(ctx, palette, held);
    let height = layouter.sheet(sheet, width);
    let mut out = layouter.out;
    out.height = height;
    out.read();
    out
}

pub(super) struct Layouter<'a, 'b> {
    pub(super) ctx: &'a mut TextCtx<'b>,
    pub(super) palette: &'a Palette,
    pub(super) held: &'a mut Held,
    pub(super) out: Laid,
}

/// The widths `wants` get of `room`: the widest give way first.
fn fit(wants: &[f32], room: f32) -> Vec<f32> {
    if wants.iter().sum::<f32>() <= room {
        return wants.to_vec();
    }
    let mut sorted = wants.to_vec();
    sorted.sort_by(f32::total_cmp);
    let (mut left, mut cap) = (room.max(0.0), 0.0);
    for (ix, want) in sorted.iter().enumerate() {
        cap = left / (sorted.len() - ix) as f32;
        if *want > cap {
            break;
        }
        left -= want;
    }
    wants.iter().map(|w| w.min(cap)).collect()
}

fn column_widths(wants: &[f32], fixed: &[bool], width: f32) -> Vec<f32> {
    let sum = |pick: bool| {
        wants
            .iter()
            .zip(fixed)
            .filter(|(_, f)| **f == pick)
            .map(|(w, _)| w)
            .sum::<f32>()
    };
    let flexes = fixed.iter().filter(|f| !**f).count();
    let room = width - sum(true);
    if flexes == 0 && room >= 0.0 {
        return wants.to_vec();
    }
    let spare = room - sum(false);
    if spare < 0.0 {
        return fit(wants, width);
    }
    let share = room / flexes.max(1) as f32;
    let even = wants.iter().zip(fixed).all(|(w, f)| *f || *w <= share);
    wants
        .iter()
        .zip(fixed)
        .map(|(w, f)| match (*f, even) {
            (true, _) => *w,
            (false, true) => share,
            (false, false) => w + spare / flexes as f32,
        })
        .collect()
}

/// `fit` with no column under what it reads in, where there is room for that.
fn pressed(least: &[f32], wants: &[f32], width: f32) -> Vec<f32> {
    let at = |cap: f32| -> Vec<f32> {
        wants
            .iter()
            .zip(least)
            .map(|(want, least)| want.min(cap.max(*least)))
            .collect()
    };
    let fits = |cap: f32| at(cap).iter().sum::<f32>() <= width;
    if !fits(0.0) {
        return fit(wants, width);
    }
    let (mut low, mut high) = (0.0, width);
    for _ in 0..20 {
        let mid = (low + high) / 2.0;
        if fits(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    at(low)
}

/// Whether anything in it acts: only such a visual has a state to reset.
pub(crate) fn has_control(node: &Node) -> bool {
    let here = match &node.kind {
        NodeKind::Stack(stack) => stack.on_click.is_some(),
        NodeKind::Button { .. }
        | NodeKind::Tabs { .. }
        | NodeKind::Toggle { .. }
        | NodeKind::Slider { .. }
        | NodeKind::Input(_)
        | NodeKind::Select { .. }
        | NodeKind::Disclosure { .. }
        | NodeKind::Quiz(_) => true,
        _ => false,
    };
    here || zeron_visual::children(node).any(has_control)
}

#[derive(Clone, Copy, Debug)]
enum Basis {
    Fixed(f32),
    Flex,
    Shrink(f32),
}

impl<'a, 'b> Layouter<'a, 'b> {
    fn new(ctx: &'a mut TextCtx<'b>, palette: &'a Palette, held: &'a mut Held) -> Self {
        Self {
            ctx,
            palette,
            held,
            out: Laid::default(),
        }
    }

    fn text_para(&mut self, text: &zeron_visual::Text) -> Para {
        let base = text
            .color
            .map(|c| self.palette.color(c))
            .unwrap_or(self.palette.text);
        let parts: Vec<(&str, Face, super::Rgba)> = text
            .spans
            .iter()
            .map(|span| {
                let face = Face {
                    size: text.size,
                    weight: span.weight.unwrap_or(text.weight),
                    mono: text.mono || span.mono,
                    italic: text.italic || span.italic,
                };
                let color = span.color.map(|c| self.palette.color(c)).unwrap_or(base);
                (span.text.as_str(), face, color)
            })
            .collect();
        if parts.iter().all(|(s, _, _)| s.is_empty()) {
            let face = Face::new(text.size, text.weight);
            return self.ctx.para(&[("", face, base)]);
        }
        self.ctx.para(&parts)
    }

    pub(super) fn plain(
        &mut self,
        text: &str,
        size: TextSize,
        weight: Weight,
        color: super::Rgba,
    ) -> Para {
        self.ctx.line(text, Face::new(size, weight), color)
    }

    fn natural(&mut self, node: &Node) -> Option<f32> {
        if let Some(width) = node.width {
            return Some(width);
        }
        match &node.kind {
            NodeKind::Stack(stack) => {
                let gaps = stack.gap * stack.children.len().saturating_sub(1) as f32;
                let mut total: f32 = 0.0;
                for child in &stack.children {
                    let w = self.natural(child)?;
                    total = match stack.axis {
                        Axis::Horizontal => total + w,
                        Axis::Vertical => total.max(w),
                    };
                }
                Some(match stack.axis {
                    Axis::Horizontal => total + gaps,
                    Axis::Vertical => total,
                })
            }
            NodeKind::Text(text) => Some(self.text_para(text).natural()),
            NodeKind::Space(size) => Some(*size),
            NodeKind::Stat {
                value,
                label,
                delta,
                ..
            } => {
                let value_w = self
                    .plain(value, TextSize::Xxl, Weight::Semibold, self.palette.text)
                    .natural();
                let delta_w = delta.as_deref().filter(|d| !d.is_empty()).map_or(0.0, |d| {
                    6.0 + self
                        .plain(d, TextSize::Sm, Weight::Regular, self.palette.text)
                        .natural()
                });
                let label_w = self
                    .plain(label, TextSize::Sm, Weight::Regular, self.palette.text)
                    .natural();
                Some((value_w + delta_w).max(label_w))
            }
            NodeKind::Button { label, send, .. } => {
                let sent = send.as_ref().map_or(0.0, |_| self.button_width(SENT));
                Some(self.button_width(label).max(sent))
            }
            NodeKind::Tabs { options, .. } if self.held.menus && many(options) => {
                Some(self.select_width(options.iter().map(String::as_str)))
            }
            NodeKind::Tabs { options, .. } => Some(self.tabs_width(options)),
            NodeKind::Select { options, .. } => {
                Some(self.select_width(options.iter().map(|o| o.label.as_str())))
            }
            NodeKind::Toggle { label, .. } => Some(
                TOGGLE_W
                    + TOGGLE_GAP
                    + self
                        .plain(label, TextSize::Body, Weight::Regular, self.palette.text)
                        .natural(),
            ),
            NodeKind::Link { label, .. } => Some(
                self.plain(label, TextSize::Body, Weight::Regular, self.palette.accent)
                    .natural(),
            ),
            NodeKind::Grid { .. }
            | NodeKind::Input(_)
            | NodeKind::Disclosure { .. }
            | NodeKind::Quiz(_)
            | NodeKind::Table(_)
            | NodeKind::Rule
            | NodeKind::Chart(_)
            | NodeKind::Canvas(_)
            | NodeKind::Scene(_)
            | NodeKind::Shader(_)
            | NodeKind::Slider { .. } => None,
        }
    }

    /// The narrowest a text of this width reads in: no broken word, and four lines or lines of a few words.
    fn reads(&mut self, text: &str, natural: f32, face: Face) -> f32 {
        let color = super::Rgba::default();
        let whole = self.ctx.line(text, face, color);
        let text = whole.p.text();
        // (No line starts with a dot, so ".ts, .tsx" is one piece, though two segments.)
        let mut from = None;
        let segments = whole.p.segment_ranges().into_iter();
        let pieces = segments
            .zip(whole.p.segment_breaks())
            .filter_map(|((words, ..), after)| {
                let start = *from.get_or_insert(words.start);
                (after != SegmentBreak::WhitespaceOverflow).then(|| {
                    from = None;
                    &text[start..words.end]
                })
            });
        let word = text
            .split_whitespace()
            .chain(pieces.filter(|piece| piece.contains(char::is_whitespace)))
            .map(|w| self.ctx.line(w, face, color).natural())
            .fold(0.0, f32::max);
        word.min(self.ctx.typo.px(WORD_MAX))
            .max((natural / 4.0).min(self.ctx.typo.px(PROSE_MIN)))
    }

    /// The narrowest a node reads in. A row and a grid break into fewer columns by themselves.
    fn least(&mut self, node: &Node) -> f32 {
        let widest = |this: &mut Self, children: &[Node]| {
            children.iter().map(|c| this.least(c)).fold(0.0, f32::max)
        };
        let own = match &node.kind {
            NodeKind::Stack(stack) => widest(self, &stack.children),
            NodeKind::Grid { children, .. } | NodeKind::Disclosure { children, .. } => {
                widest(self, children)
            }
            NodeKind::Text(text) => {
                let natural = self.text_para(text).natural();
                let least = text
                    .spans
                    .iter()
                    .map(|span| {
                        let face = Face {
                            size: text.size,
                            weight: span.weight.unwrap_or(text.weight),
                            mono: text.mono || span.mono,
                            italic: text.italic || span.italic,
                        };
                        self.reads(&span.text, natural, face)
                    })
                    .fold(0.0, f32::max);
                if text.truncate {
                    least.min(FLEX_MIN)
                } else {
                    least
                }
            }
            NodeKind::Stat { value, label, .. } => {
                let figure = Face::new(TextSize::Xl, Weight::Semibold);
                let caption = Face::new(TextSize::Sm, Weight::Regular);
                let color = super::Rgba::default();
                let value = self.ctx.line(value, figure, color).natural();
                let natural = self.ctx.line(label, caption, color).natural();
                value.max(self.reads(label, natural, caption))
            }
            NodeKind::Table(table) => self.table_least(table).iter().sum(),
            NodeKind::Chart(chart) => {
                let base = self.ctx.typo.px(CHART_MIN);
                chart::least(self.ctx, chart, base)
            }
            NodeKind::Quiz(_) | NodeKind::Input(_) => self.ctx.typo.px(CHART_MIN),
            NodeKind::Canvas(canvas) => canvas.least.max(FIGURE_MIN),
            NodeKind::Scene(_) | NodeKind::Shader(_) => FIGURE_MIN,
            NodeKind::Tabs { .. } | NodeKind::Slider { .. } => FLEX_MIN,
            NodeKind::Toggle { .. }
            | NodeKind::Button { .. }
            | NodeKind::Select { .. }
            | NodeKind::Link { .. } => {
                let most = self.ctx.typo.px(WORD_MAX);
                self.natural(node).unwrap_or(FLEX_MIN).min(most)
            }
            NodeKind::Space(size) => *size,
            NodeKind::Rule => 0.0,
        };
        node.width.map_or(own, |w| w.min(own))
    }

    /// How many side by side read well, at most `most`: a last row of one is made fuller.
    fn columns(&mut self, children: &[Node], gap: f32, width: f32, most: usize) -> usize {
        let least = children.iter().map(|c| self.least(c)).fold(0.0, f32::max);
        let fits = |n: usize| (width - gap * (n - 1) as f32) / n as f32 + 0.5 >= least;
        if fits(most) {
            return most;
        }
        (2..most)
            .rev()
            .find(|n| fits(*n) && (*n == 2 || children.len() % n != 1))
            .unwrap_or(1)
    }

    fn cells(
        &mut self,
        children: &[Node],
        columns: usize,
        gap: f32,
        path: &str,
        [x, y, width]: [f32; 3],
    ) -> f32 {
        let cell = ((width - gap * (columns - 1) as f32) / columns as f32).max(0.0);
        let mut top = y;
        for (row, chunk) in children.chunks(columns).enumerate() {
            let mut tallest: f32 = 0.0;
            for (col, child) in chunk.iter().enumerate() {
                let ix = row * columns + col;
                let left = x + col as f32 * (cell + gap);
                tallest = tallest.max(self.place(child, &format!("{path}.{ix}"), left, top, cell));
            }
            top += tallest + gap;
        }
        (top - y - gap).max(0.0)
    }

    pub(super) fn button_width(&mut self, label: &str) -> f32 {
        self.plain(label, TextSize::Body, Weight::Medium, self.palette.text)
            .natural()
            + BUTTON_PAD * 2.0
    }

    pub(super) fn button_height(&mut self) -> f32 {
        BUTTON_H.max(self.ctx.line_height(TextSize::Body) + 8.0)
    }

    fn tab_width(&mut self, label: &str) -> f32 {
        self.plain(label, TextSize::Body, Weight::Medium, self.palette.text)
            .natural()
            + TAB_PAD * 2.0
    }

    fn tabs_width(&mut self, options: &[String]) -> f32 {
        options.iter().map(|o| self.tab_width(o)).sum::<f32>()
            + TAB_GAP * options.len().saturating_sub(1) as f32
    }

    pub(super) fn select_width<'o>(&mut self, options: impl Iterator<Item = &'o str>) -> f32 {
        let widest = options
            .map(|o| {
                self.plain(o, TextSize::Body, Weight::Regular, self.palette.text)
                    .natural()
            })
            .fold(48.0, f32::max);
        widest + FIELD_PAD * 2.0 + 20.0
    }

    pub(super) fn place(&mut self, node: &Node, path: &str, x: f32, y: f32, width: f32) -> f32 {
        let key = node_key(node, path);
        match &node.kind {
            NodeKind::Stack(stack) => self.stack(stack, &key, path, x, y, width),
            NodeKind::Grid {
                columns,
                gap,
                children,
            } => {
                let columns = self.columns(children, *gap, width, usize::from((*columns).max(1)));
                self.cells(children, columns, *gap, path, [x, y, width])
            }
            NodeKind::Text(text) => {
                let para = self.text_para(text);
                self.out
                    .paint
                    .para(self.ctx, &para, x, y, width, text.align, text.truncate)
            }
            NodeKind::Rule => {
                self.out
                    .paint
                    .rect(x, y, width, 1.0, 0.0, self.palette.border);
                1.0
            }
            NodeKind::Space(size) => *size,
            NodeKind::Stat {
                value,
                label,
                delta,
                tone,
            } => self.stat(value, label, delta.as_deref(), *tone, x, y, width),
            NodeKind::Table(table) => self.table(table, path, x, y, width),
            NodeKind::Chart(chart) => {
                let legend = chart::legend_height(self.ctx, self.palette, chart, width);
                let height = legend + chart::LEGEND_GAP + chart::height(self.ctx, chart, width);
                self.surface(
                    &key,
                    [x, y, width, height],
                    SurfaceNode::Chart {
                        chart: chart.clone(),
                        legend,
                    },
                );
                height + self.chart_data(chart, &key, path, x, y + height, width)
            }
            NodeKind::Canvas(canvas) => {
                self.surface(
                    &key,
                    [x, y, width, canvas.height],
                    SurfaceNode::Canvas(canvas.clone()),
                );
                canvas.height
            }
            NodeKind::Scene(scene) => {
                self.surface(
                    &key,
                    [x, y, width, scene.height],
                    SurfaceNode::Scene(scene.clone()),
                );
                scene.height
            }
            NodeKind::Shader(shader) => {
                self.surface(
                    &key,
                    [x, y, width, shader.height],
                    SurfaceNode::Shader(shader.clone()),
                );
                shader.height
            }
            NodeKind::Button {
                label,
                on_click,
                primary,
                send,
            } => {
                let (label, enabled, action) = match send {
                    Some(text) => {
                        let sent = format!("button:{text}");
                        let gone = self.held.sent.contains(&sent);
                        let action = Action::Send {
                            text: text.clone(),
                            on_click: *on_click,
                            sent: Sent::Key(sent),
                        };
                        (
                            if gone { SENT } else { label },
                            !gone && self.held.can_send,
                            action,
                        )
                    }
                    None => {
                        let action =
                            on_click.map_or(Action::None, |h| Action::Call(h, ActionArg::None));
                        (label.as_str(), true, action)
                    }
                };
                let w = self.button_width(label).min(width);
                self.button(&key, label, *primary, enabled, action, [x, y, w])
            }
            NodeKind::Disclosure {
                label,
                open,
                on_toggle,
                children,
            } => {
                let open = self.held.open(&key, *open);
                let action = Action::Fold {
                    key: key.clone(),
                    open: !open,
                    on_toggle: *on_toggle,
                };
                let mut height = self.fold(&key, label, open, action, x, y, width);
                for (ix, child) in children.iter().enumerate().filter(|_| open) {
                    height += if ix == 0 { 4.0 } else { 8.0 };
                    let w = self.child_width(child, width);
                    height += self.place(child, &format!("{path}.{ix}"), x, y + height, w);
                }
                height
            }
            NodeKind::Input(input) => {
                let held = format!("input:{}", node.key.as_deref().unwrap_or(path));
                let gone = self.held.sent.contains(&held);
                let field = Field {
                    key: held.clone(),
                    on_change: input.on_change,
                    on_submit: input.on_submit,
                    send: input.send.as_ref().map(|send| {
                        let before = if send.is_empty() {
                            String::new()
                        } else {
                            format!("{send}\n")
                        };
                        (before, Sent::Key(held.clone()))
                    }),
                };
                let mut top = y;
                if let Some(label) = &input.label {
                    top += self.caption(label, x, y, width) + 4.0;
                    self.out.paint.said.pop();
                }
                let name = input.label.as_deref().unwrap_or_default();
                let placeholder = input.placeholder.as_deref().unwrap_or_default();
                let button = input.send.as_ref().map(|_| if gone { SENT } else { SEND });
                top += self.field(
                    &key,
                    field,
                    (&input.value, placeholder, name),
                    button,
                    !gone,
                    x,
                    top,
                    width,
                );
                top - y
            }
            NodeKind::Select {
                options,
                value,
                label,
                on_change,
            } => {
                let mut top = y;
                if let Some(label) = label {
                    top += self.caption(label, x, y, width) + 4.0;
                    self.out.paint.said.pop();
                }
                let labels = options.iter().map(|o| o.label.clone()).collect();
                let values = options.iter().map(|o| o.value.clone()).collect();
                let name = label.as_deref().unwrap_or_default();
                top += self.select(&key, name, labels, values, value, *on_change, x, top, width);
                top - y
            }
            NodeKind::Quiz(quiz) => {
                let held = format!("quiz:{}", node.key.as_deref().unwrap_or(path));
                self.quiz(quiz, &held, x, y, width)
            }
            NodeKind::Tabs {
                options,
                value,
                on_change,
            } => {
                let long = many(options) || self.tabs_width(options) > width + 0.5;
                if long && self.held.menus {
                    self.select(
                        &key,
                        "",
                        options.clone(),
                        options.clone(),
                        value,
                        *on_change,
                        x,
                        y,
                        width,
                    )
                } else {
                    self.tabs(&key, options, value, *on_change, x, y, width)
                }
            }
            NodeKind::Toggle {
                label,
                value,
                on_change,
            } => self.toggle(&key, label, *value, *on_change, x, y, width),
            NodeKind::Slider {
                label,
                value,
                min,
                max,
                step,
                on_change,
                format,
            } => {
                let shown = format.format(*value);
                self.slider(
                    &key,
                    label.as_deref(),
                    *value,
                    (*min, *max, *step),
                    *on_change,
                    &shown,
                    x,
                    y,
                    width,
                )
            }
            NodeKind::Link { label, url } => {
                let para = self.plain(label, TextSize::Body, Weight::Regular, self.palette.accent);
                let w = para.natural().min(width);
                let h = self
                    .out
                    .paint
                    .para(self.ctx, &para, x, y, width, Align::Start, false);
                self.control(
                    &key,
                    ControlKind::Link { url: url.clone() },
                    label,
                    [x, y, w, h],
                    Action::None,
                );
                h
            }
        }
    }

    fn surface(&mut self, key: &str, rect: [f32; 4], node: SurfaceNode) {
        self.out.surfaces.push(SurfaceSpec {
            id: stable_id(key),
            rect,
            node,
        });
    }

    pub(super) fn control(
        &mut self,
        key: &str,
        kind: ControlKind,
        label: &str,
        rect: [f32; 4],
        action: Action,
    ) {
        self.control_when(true, key, kind, label, rect, action);
    }

    pub(super) fn control_when(
        &mut self,
        enabled: bool,
        key: &str,
        kind: ControlKind,
        label: &str,
        [x, y, w, h]: [f32; 4],
        action: Action,
    ) {
        self.out.controls.push(ControlSpec {
            control: VisualControl {
                id: stable_id(key),
                kind,
                x,
                y,
                w,
                h,
                label: label.to_owned(),
                enabled,
            },
            action,
            after: self.out.paint.said.len(),
        });
    }

    fn stack(
        &mut self,
        stack: &zeron_visual::Stack,
        key: &str,
        path: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let (slot, after) = (self.out.controls.len(), self.out.paint.said.len());
        let height = match stack.axis {
            Axis::Vertical => self.column(stack, path, x, y, width),
            Axis::Horizontal if stack.wrap => self.wrapped_row(stack, path, x, y, width),
            Axis::Horizontal => self.row(stack, path, x, y, width),
        };
        if let Some(handler) = stack.on_click {
            self.control(
                key,
                ControlKind::Tap,
                "",
                [x, y, width, height],
                Action::Call(handler, ActionArg::None),
            );
            let mut tap = self.out.controls.pop().expect("just pushed");
            tap.after = after;
            self.out.controls.insert(slot, tap);
        }
        height
    }

    fn column(
        &mut self,
        stack: &zeron_visual::Stack,
        path: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let mut top = y;
        for (ix, child) in stack.children.iter().enumerate() {
            if ix > 0 {
                top += stack.gap;
            }
            let w = if stack.align == Align::Start {
                self.child_width(child, width)
            } else {
                child
                    .width
                    .or_else(|| self.natural(child))
                    .map_or(width, |w| w.min(width))
            };
            let offset = match stack.align {
                Align::Start => 0.0,
                Align::Center => (width - w) / 2.0,
                Align::End => width - w,
            };
            top += self.place(child, &format!("{path}.{ix}"), x + offset, top, w);
        }
        top - y
    }

    fn child_width(&mut self, child: &Node, width: f32) -> f32 {
        let intrinsic = matches!(
            child.kind,
            NodeKind::Button { .. }
                | NodeKind::Toggle { .. }
                | NodeKind::Link { .. }
                | NodeKind::Space(_)
                | NodeKind::Stat { .. }
        );
        match child.width {
            Some(w) => w.min(width),
            None if !intrinsic => width,
            None => self.natural(child).map_or(width, |n| n.min(width)),
        }
    }

    fn bases(&mut self, stack: &zeron_visual::Stack) -> Vec<Basis> {
        stack
            .children
            .iter()
            .map(|child| match (child.width, child.grow) {
                (Some(w), _) => Basis::Fixed(w),
                (None, true) => Basis::Flex,
                (None, false) => match self.natural(child) {
                    None => Basis::Flex,
                    Some(w) => Basis::Shrink(w),
                },
            })
            .collect()
    }

    fn line(
        &mut self,
        stack: &zeron_visual::Stack,
        path: &str,
        items: &[(usize, f32, f32)],
        y: f32,
    ) -> f32 {
        let mut placed = Vec::with_capacity(items.len());
        for (ix, left, w) in items {
            let start = self.out.mark();
            let h = self.place(&stack.children[*ix], &format!("{path}.{ix}"), *left, y, *w);
            placed.push((start, self.out.mark(), h));
        }
        let tallest = placed.iter().map(|(_, _, h)| *h).fold(0.0, f32::max);
        for (from, to, h) in placed {
            let dy = match stack.align {
                Align::Start => 0.0,
                Align::Center => (tallest - h) / 2.0,
                Align::End => tallest - h,
            };
            self.out.shift(from, to, 0.0, dy);
        }
        tallest
    }

    fn justify(stack: &zeron_visual::Stack, x: f32, widths: &[f32], leftover: f32) -> Vec<f32> {
        let n = widths.len();
        let (mut at, between) = match stack.justify {
            Justify::Start => (x, 0.0),
            Justify::Center => (x + leftover / 2.0, 0.0),
            Justify::End => (x + leftover, 0.0),
            Justify::Between if n > 1 => (x, leftover / (n - 1) as f32),
            Justify::Between => (x, 0.0),
        };
        widths
            .iter()
            .map(|w| {
                let left = at;
                at += w + stack.gap + between;
                left
            })
            .collect()
    }

    fn row(&mut self, stack: &zeron_visual::Stack, path: &str, x: f32, y: f32, width: f32) -> f32 {
        let n = stack.children.len();
        if n == 0 {
            return 0.0;
        }
        let bases = self.bases(stack);
        let gaps = stack.gap * (n - 1) as f32;
        let used: f32 = bases
            .iter()
            .map(|b| match b {
                Basis::Fixed(w) | Basis::Shrink(w) => *w,
                Basis::Flex => 0.0,
            })
            .sum();
        let free = width - gaps - used;
        let flexes = bases.iter().filter(|b| matches!(b, Basis::Flex)).count();
        let least: Vec<f32> = bases
            .iter()
            .zip(&stack.children)
            .map(|(basis, child)| match basis {
                Basis::Fixed(w) | Basis::Shrink(w) => *w,
                Basis::Flex => self.natural(child).map_or(FLEX_MIN, |n| n.min(FLEX_MIN)),
            })
            .collect();
        let widths: Vec<f32> = if least.iter().sum::<f32>() > width - gaps {
            fit(&least, width - gaps)
        } else {
            bases
                .iter()
                .map(|b| match *b {
                    Basis::Fixed(w) | Basis::Shrink(w) => w,
                    Basis::Flex => free / flexes as f32,
                })
                .collect()
        };
        let crowded = stack
            .children
            .iter()
            .zip(&widths)
            .any(|(child, w)| *w + 0.5 < self.least(child));
        if n > 1 && crowded {
            let columns = self.columns(&stack.children, stack.gap, width, n);
            return self.cells(&stack.children, columns, stack.gap, path, [x, y, width]);
        }
        let leftover = if flexes == 0 { free.max(0.0) } else { 0.0 };
        let lefts = Self::justify(stack, x, &widths, leftover);
        let items: Vec<(usize, f32, f32)> = (0..n).map(|i| (i, lefts[i], widths[i])).collect();
        self.line(stack, path, &items, y)
    }

    fn wrapped_row(
        &mut self,
        stack: &zeron_visual::Stack,
        path: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let bases = self.bases(stack);
        let mut lines: Vec<Vec<(usize, f32, bool)>> = vec![Vec::new()];
        let mut cursor = 0.0;
        for (ix, basis) in bases.iter().enumerate() {
            let (w, flex) = match *basis {
                Basis::Fixed(w) => (w.min(width), false),
                Basis::Shrink(w) => (w.min(width), false),
                Basis::Flex => (
                    self.natural(&stack.children[ix])
                        .unwrap_or(width)
                        .min(width),
                    true,
                ),
            };
            let line = lines.last_mut().expect("one line");
            let next = if line.is_empty() {
                w
            } else {
                cursor + stack.gap + w
            };
            if !line.is_empty() && next > width + 0.5 {
                lines.push(vec![(ix, w, flex)]);
                cursor = w;
            } else {
                line.push((ix, w, flex));
                cursor = next;
            }
        }
        let mut top = y;
        for (n, line) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            if n > 0 {
                top += stack.gap;
            }
            let used: f32 =
                line.iter().map(|(_, w, _)| w).sum::<f32>() + stack.gap * (line.len() - 1) as f32;
            let free = (width - used).max(0.0);
            let flexes = line.iter().filter(|(_, _, flex)| *flex).count();
            let widths: Vec<f32> = line
                .iter()
                .map(|(_, w, flex)| {
                    if *flex && flexes > 0 {
                        w + free / flexes as f32
                    } else {
                        *w
                    }
                })
                .collect();
            let leftover = if flexes == 0 { free } else { 0.0 };
            let lefts = Self::justify(stack, x, &widths, leftover);
            let items: Vec<(usize, f32, f32)> = line
                .iter()
                .enumerate()
                .map(|(i, (ix, _, _))| (*ix, lefts[i], widths[i]))
                .collect();
            top += self.line(stack, path, &items, top);
        }
        top - y
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn stat(
        &mut self,
        value: &str,
        label: &str,
        delta: Option<&str>,
        tone: Option<zeron_visual::Color>,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let said = self.out.paint.said.len();
        let tone = tone.map(|c| self.palette.color(c));
        let delta = delta.filter(|d| !d.is_empty());
        let value_color = tone
            .filter(|_| delta.is_none())
            .unwrap_or(self.palette.text);
        let mut figure = self.plain(value, TextSize::Xxl, Weight::Semibold, value_color);
        for size in [TextSize::Xl, TextSize::Body] {
            if figure.natural() > width + 0.5 {
                figure = self.plain(value, size, Weight::Semibold, value_color);
            }
        }
        let value_w = figure.natural().min(width);
        let mut height = self
            .out
            .paint
            .para(self.ctx, &figure, x, y, value_w, Align::Start, true);
        if let Some(delta) = delta {
            let ink = tone.unwrap_or(self.palette.muted);
            let change = self.plain(delta, TextSize::Sm, Weight::Regular, ink);
            let beside = value_w + 6.0 + change.natural() <= width + 0.5;
            let (left, top, room) = if beside {
                (
                    x + value_w + 6.0,
                    y + figure.base - change.base,
                    change.natural(),
                )
            } else {
                (x, y + height, width)
            };
            let h = self
                .out
                .paint
                .para(self.ctx, &change, left, top, room, Align::Start, beside);
            if !beside {
                height += h;
            }
        }
        if !label.is_empty() {
            let caption = self.plain(label, TextSize::Sm, Weight::Regular, self.palette.muted);
            height += 2.0;
            height += self.out.paint.para(
                self.ctx,
                &caption,
                x,
                y + height,
                width,
                Align::Start,
                false,
            );
        }
        self.out.paint.say_as_one(said);
        height
    }

    /// The narrowest each column reads in, its padding with it.
    fn table_least(&mut self, table: &zeron_visual::TableNode) -> Vec<f32> {
        let columns = table
            .columns
            .len()
            .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
        (0..columns)
            .map(|c| {
                let column = table.columns.get(c);
                let head = column.map_or(0.0, |col| {
                    let face = Face::new(TextSize::Body, Weight::Bold);
                    let color = super::Rgba::default();
                    let natural = self.ctx.line(&col.label, face, color).natural();
                    self.reads(&col.label, natural, face)
                });
                let cells = table.rows.iter().filter_map(|cells| cells.get(c));
                let least = cells.map(|cell| self.least(cell)).fold(head, f32::max);
                let least = least + TABLE_CELL_PAD_TIGHT * 2.0 + 0.5;
                column
                    .and_then(|col| col.width)
                    .map_or(least, |w| w.min(least))
            })
            .collect()
    }

    /// A table with no room for its columns: each row under its first cell, a value to a line.
    fn records(
        &mut self,
        table: &zeron_visual::TableNode,
        path: &str,
        [x, y, width]: [f32; 3],
    ) -> f32 {
        let labels: Vec<Para> = table
            .columns
            .iter()
            .map(|col| {
                let ink = self.palette.muted;
                self.plain(&col.label, TextSize::Sm, Weight::Regular, ink)
            })
            .collect();
        let label_w = labels.iter().skip(1).map(Para::natural).fold(0.0, f32::max);
        let label_w = label_w.min(width * 0.4);
        let value_x = if label_w > 0.0 {
            label_w + TABLE_CELL_PAD
        } else {
            0.0
        };
        let hairline = self.palette.text.alpha(0.10);
        let mut top = y;
        for (r, cells) in table.rows.iter().enumerate() {
            if r > 0 {
                self.out.paint.rect(x, top, width, 1.0, 0.0, hairline);
                top += 1.0;
            }
            top += TABLE_CELL_PAD_Y;
            for (c, cell) in cells.iter().enumerate() {
                let path = format!("{path}.{r}.{c}");
                if c == 0 {
                    let mut head = cell.clone();
                    if let NodeKind::Text(text) = &mut head.kind {
                        text.weight = Weight::Semibold;
                    }
                    top += self.place(&head, &path, x, top, width);
                    continue;
                }
                let mut tall = self.place(cell, &path, x + value_x, top, width - value_x);
                if let Some(label) = labels.get(c).filter(|_| label_w > 0.0) {
                    let line = self.ctx.line_height(TextSize::Body);
                    let down = ((line - label.lh) / 2.0).max(0.0);
                    let (at, room) = (top + down, label_w + 0.5);
                    let h = self
                        .out
                        .paint
                        .para(self.ctx, label, x, at, room, Align::Start, false);
                    tall = tall.max(h + down);
                }
                top += tall;
            }
            top += TABLE_CELL_PAD_Y;
        }
        top - y
    }

    pub(super) fn table(
        &mut self,
        table: &zeron_visual::TableNode,
        path: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let columns = table
            .columns
            .len()
            .max(table.rows.iter().map(Vec::len).max().unwrap_or(0));
        if columns == 0 {
            return 0.0;
        }
        let column = |c: usize| table.columns.get(c).cloned().unwrap_or_default();
        let fixed: Vec<bool> = (0..columns).map(|c| column(c).width.is_some()).collect();
        let natural: Vec<f32> = (0..columns)
            .map(|c| {
                let col = column(c);
                let head = self
                    .plain(&col.label, TextSize::Body, Weight::Bold, self.palette.text)
                    .natural();
                table
                    .rows
                    .iter()
                    .filter_map(|cells| cells.get(c))
                    .map(|cell| self.natural(cell).unwrap_or(FLEX_MIN))
                    .fold(head, f32::max)
            })
            .collect();
        let wants = |pad: f32| -> Vec<f32> {
            (0..columns)
                .map(|c| column(c).width.unwrap_or(natural[c] + pad * 2.0 + 0.5))
                .collect()
        };
        let roomy = wants(TABLE_CELL_PAD);
        let tight = wants(TABLE_CELL_PAD_TIGHT);
        let (pad, widths) = if roomy.iter().sum::<f32>() <= width {
            (TABLE_CELL_PAD, column_widths(&roomy, &fixed, width))
        } else if tight.iter().sum::<f32>() <= width {
            (TABLE_CELL_PAD_TIGHT, column_widths(&tight, &fixed, width))
        } else {
            let least = self.table_least(table);
            if columns > 2 && least.iter().sum::<f32>() > width {
                return self.records(table, path, [x, y, width]);
            }
            (TABLE_CELL_PAD_TIGHT, pressed(&least, &tight, width))
        };
        let lefts: Vec<f32> = widths
            .iter()
            .scan(x, |at, w| {
                let left = *at;
                *at += w;
                Some(left)
            })
            .collect();
        let hairline = self.palette.text.alpha(0.10);
        let mut top = y;
        let row = |this: &mut Self,
                   top: f32,
                   cells: &mut dyn FnMut(&mut Self, usize, f32, f32, f32) -> f32|
         -> f32 {
            let mut tallest: f32 = 0.0;
            for c in 0..columns {
                let inner = (widths[c] - pad * 2.0).max(0.0);
                tallest = tallest.max(cells(
                    this,
                    c,
                    lefts[c] + pad,
                    top + TABLE_CELL_PAD_Y,
                    inner,
                ));
            }
            tallest + TABLE_CELL_PAD_Y * 2.0
        };
        if table.columns.iter().any(|c| !c.label.is_empty()) {
            top += row(self, top, &mut |this, c, cx, cy, inner| {
                let col = column(c);
                let para = this.plain(&col.label, TextSize::Body, Weight::Bold, this.palette.text);
                let w = para.natural().min(inner);
                let offset = align_offset(col.align, inner, w);
                this.out.paint.para(
                    this.ctx,
                    &para,
                    cx + offset,
                    cy,
                    w.max(1.0),
                    Align::Start,
                    false,
                )
            });
        }
        for (r, cells) in table.rows.iter().enumerate() {
            if r > 0 || !table.columns.is_empty() {
                self.out.paint.rect(x, top, width, 1.0, 0.0, hairline);
                top += 1.0;
            }
            top += row(self, top, &mut |this, c, cx, cy, inner| {
                let Some(node) = cells.get(c) else {
                    return 0.0;
                };
                let w = this.natural(node).map_or(inner, |n| n.min(inner));
                let offset = align_offset(column(c).align, inner, w);
                this.place(node, &format!("{path}.{r}.{c}"), cx + offset, cy, w)
            });
        }
        top - y
    }

    pub(super) fn button(
        &mut self,
        key: &str,
        label: &str,
        primary: bool,
        enabled: bool,
        action: Action,
        [x, y, w]: [f32; 3],
    ) -> f32 {
        let (fill, ink) = if primary {
            (self.palette.accent, self.palette.on_accent)
        } else {
            (self.palette.wash, self.palette.text)
        };
        let shown = if enabled { 1.0 } else { DISABLED };
        let para = self.plain(label, TextSize::Body, Weight::Medium, ink.alpha(shown));
        let h = self.button_height();
        self.out.paint.rect(x, y, w, h, 8.0, fill.alpha(shown));
        let room = w - BUTTON_PAD * 2.0;
        self.out.paint.para(
            self.ctx,
            &para,
            x + BUTTON_PAD,
            y + (h - para.lh) / 2.0,
            room + 0.5,
            Align::Center,
            true,
        );
        self.control_when(
            enabled,
            key,
            ControlKind::Button { primary },
            label,
            [x, y, w, h],
            action,
        );
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn tabs(
        &mut self,
        key: &str,
        options: &[String],
        value: &str,
        handler: HandlerId,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let tab_h = TAB_H.max(self.ctx.line_height(TextSize::Body) + 8.0);
        let (mut cx, mut top) = (x, y);
        for (ix, option) in options.iter().enumerate() {
            let w = self.tab_width(option);
            if cx > x && cx + w > x + width + 0.5 {
                cx = x;
                top += tab_h + TAB_GAP;
            }
            let selected = option == value;
            if selected {
                self.out
                    .paint
                    .rect(cx, top, w, tab_h, 8.0, self.palette.accent.alpha(0.14));
            }
            let (weight, ink) = if selected {
                (Weight::Semibold, self.palette.accent)
            } else {
                (Weight::Medium, self.palette.muted)
            };
            let para = self.plain(option, TextSize::Body, weight, ink);
            self.out.paint.para(
                self.ctx,
                &para,
                cx + TAB_PAD,
                top + (tab_h - para.lh) / 2.0,
                w,
                Align::Start,
                true,
            );
            self.control(
                &format!("{key}#tab{ix}"),
                ControlKind::Tab { selected },
                option,
                [cx, top, w, tab_h],
                Action::Call(handler, ActionArg::Text(option.clone())),
            );
            cx += w + TAB_GAP;
        }
        if options.is_empty() {
            0.0
        } else {
            top + tab_h - y
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle(
        &mut self,
        key: &str,
        label: &str,
        on: bool,
        handler: HandlerId,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let para = self.plain(label, TextSize::Body, Weight::Regular, self.palette.text);
        let text_x = x + TOGGLE_W + TOGGLE_GAP;
        let text_w = para.natural().min((width - TOGGLE_W - TOGGLE_GAP).max(1.0));
        let text_h = para.p.lines(text_w + 0.5).len().max(1) as f32 * para.lh;
        let h = text_h.max(TOGGLE_H);
        let track_y = y + (h - TOGGLE_H) / 2.0;
        let track = if on {
            self.palette.accent
        } else {
            self.palette.text.alpha(0.16)
        };
        self.out
            .paint
            .rect(x, track_y, TOGGLE_W, TOGGLE_H, TOGGLE_H / 2.0, track);
        let knob = TOGGLE_H - 4.0;
        let knob_x = if on {
            x + TOGGLE_W - knob - 2.0
        } else {
            x + 2.0
        };
        self.out.paint.rect(
            knob_x,
            track_y + 2.0,
            knob,
            knob,
            knob / 2.0,
            self.palette.on_accent,
        );
        self.out.paint.para(
            self.ctx,
            &para,
            text_x,
            y + (h - text_h) / 2.0,
            text_w + 0.5,
            Align::Start,
            false,
        );
        self.control(
            key,
            ControlKind::Toggle { on },
            label,
            [x, y, TOGGLE_W + TOGGLE_GAP + text_w, h],
            Action::Call(handler, ActionArg::Bool(!on)),
        );
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn slider(
        &mut self,
        key: &str,
        label: Option<&str>,
        value: f64,
        (min, max, step): (f64, f64, f64),
        handler: HandlerId,
        shown: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let caption = self.plain(
            label.unwrap_or(""),
            TextSize::Sm,
            Weight::Regular,
            self.palette.muted,
        );
        let readout = self.plain(shown, TextSize::Sm, Weight::Regular, self.palette.text);
        let readout_w = readout.natural();
        // Its control says both.
        let said = self.out.paint.said.len();
        let caption_h = self.out.paint.para(
            self.ctx,
            &caption,
            x,
            y,
            (width - readout_w - 12.0).max(1.0),
            Align::Start,
            false,
        );
        self.out.paint.para(
            self.ctx,
            &readout,
            x + width - readout_w,
            y,
            readout_w.max(1.0),
            Align::Start,
            true,
        );
        self.out.paint.said.truncate(said);
        let row = caption_h.max(readout.lh);
        let track_top = y + row + 4.0;
        let track_h = SLIDER_THUMB + 4.0;
        let mid = track_top + track_h / 2.0;
        let left = x + SLIDER_THUMB / 2.0;
        let span = (width - SLIDER_THUMB).max(1.0);
        let fraction = if max > min {
            ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let at = left + span * fraction;
        let half = SLIDER_TRACK / 2.0;
        self.out.paint.rect(
            left,
            mid - half,
            span,
            SLIDER_TRACK,
            half,
            self.palette.border,
        );
        self.out.paint.rect(
            left,
            mid - half,
            at - left,
            SLIDER_TRACK,
            half,
            self.palette.accent,
        );
        self.out
            .paint
            .dot([at, mid], SLIDER_THUMB / 2.0, self.palette.text);
        self.control(
            key,
            ControlKind::Slider {
                value,
                min,
                max,
                step,
                fraction,
                track_x: left,
                track_w: span,
                shown: shown.to_owned(),
            },
            label.unwrap_or(""),
            [x, track_top, width, track_h],
            Action::Call(handler, ActionArg::Slider { min, max, step }),
        );
        track_top + track_h - y
    }
}

const SEND: &str = "Send to the agent";
const SENT: &str = "Sent";
pub(super) const DISABLED: f32 = 0.45;

/// More or longer choices than a row of tabs holds: a menu, as on the desktop.
fn many(options: &[String]) -> bool {
    options.len() > 4 || options.iter().any(|o| o.len() > 14)
}

fn align_offset(align: Align, room: f32, w: f32) -> f32 {
    match align {
        Align::Start => 0.0,
        Align::Center => ((room - w) / 2.0).max(0.0),
        Align::End => (room - w).max(0.0),
    }
}

pub(crate) fn gesture(node: &SurfaceNode, reads_pointer: bool) -> SurfaceGesture {
    match node {
        SurfaceNode::Scene(scene) if scene.orbit => SurfaceGesture::Drag,
        SurfaceNode::Scene(_) => SurfaceGesture::Tap,
        SurfaceNode::Shader(shader)
            if shader.orbit
                || shader.code.contains("iMouse")
                || shader.buffers.iter().any(|b| b.contains("iMouse")) =>
        {
            SurfaceGesture::Drag
        }
        SurfaceNode::Shader(_) => SurfaceGesture::None,
        SurfaceNode::Canvas(_) if reads_pointer => SurfaceGesture::Drag,
        SurfaceNode::Canvas(canvas) if canvas.on_click.is_some() => SurfaceGesture::Tap,
        SurfaceNode::Canvas(_) => SurfaceGesture::None,
        SurfaceNode::Chart { .. } => SurfaceGesture::HorizontalDrag,
    }
}
