//! The frame round a visual, and the controls it draws beside the script's own.

use zeron_visual::{
    Align, Chart, ChartKind, Column, HandlerId, Node, NodeKind, Span, TextSize, Weight,
};

use super::glyph::Glyph;
use super::layout::metrics::*;
use super::layout::{Action, Body, DISABLED, Field, Layouter, Sheet};
use super::{ControlKind, Rgba};

impl Layouter<'_, '_> {
    pub(super) fn sheet(&mut self, sheet: &Sheet, width: f32) -> f32 {
        let (x, inner) = (FRAME_X, (width - FRAME_X * 2.0).max(1.0));
        let mut y = FRAME_TOP;
        if sheet.title.is_some() || sheet.reset {
            y += self.head(sheet, x, y, inner) + 8.0;
        }
        y += match &sheet.body {
            Body::Tree(tree) => self.place(tree, "0", x, y, inner),
            Body::Loading => {
                let title = sheet.title.unwrap_or("visual");
                let ink = self.palette.faint;
                let para = self.plain(
                    &format!("Loading {title}…"),
                    TextSize::Sm,
                    Weight::Regular,
                    ink,
                );
                self.out
                    .paint
                    .para(self.ctx, &para, x, y, inner, Align::Start, false)
            }
            Body::Failed(why) => self.problem("Couldn't show this visual", why, x, y, inner),
        };
        if let Some(why) = sheet.stopped {
            y += 12.0;
            y += self.problem("The visual stopped", why, x, y, inner);
        }
        if let Some(caption) = sheet.caption.filter(|c| !c.is_empty()) {
            y += 10.0;
            let ink = self.palette.faint;
            let para = self.plain(caption, TextSize::Xs, Weight::Regular, ink);
            y += self
                .out
                .paint
                .para(self.ctx, &para, x, y, inner, Align::Start, false);
        }
        let height = (y + FRAME_BOTTOM).ceil();
        let edge = self.palette.edge;
        self.out
            .paint
            .outline([0.5, 0.5, width - 1.0, height - 1.0], 12.0, 1.0, edge);
        height
    }

    fn head(&mut self, sheet: &Sheet, x: f32, y: f32, width: f32) -> f32 {
        let reset = if sheet.reset {
            self.quiet_width("Reset", true)
        } else {
            0.0
        };
        let ink = self.palette.text;
        let title = self.plain(
            sheet.title.unwrap_or_default(),
            TextSize::Sm,
            Weight::Medium,
            ink,
        );
        let h = title.lh.max(24.0);
        if sheet.title.is_some() {
            let room = if sheet.reset {
                width - reset - 4.0
            } else {
                width
            };
            let top = y + (h - title.lh) / 2.0;
            self.out
                .paint
                .para(self.ctx, &title, x, top, room, Align::Start, true);
        }
        if sheet.reset {
            let at = [x + width - reset + QUIET_PAD, y];
            self.quiet(
                "frame#reset",
                "Reset",
                Some(Glyph::Refresh),
                at,
                h,
                true,
                Action::Reset,
            );
        }
        h
    }

    pub(super) fn quiet_width(&mut self, label: &str, icon: bool) -> f32 {
        let text = self
            .plain(label, TextSize::Sm, Weight::Regular, Rgba::default())
            .natural();
        text + QUIET_PAD * 2.0 + if icon { 18.0 } else { 0.0 }
    }

    /// Words, an icon or both, with no box: the desktop's ghost buttons.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn quiet(
        &mut self,
        key: &str,
        label: &str,
        icon: Option<Glyph>,
        [x, y]: [f32; 2],
        h: f32,
        enabled: bool,
        action: Action,
    ) {
        let ink = self
            .palette
            .muted
            .alpha(if enabled { 1.0 } else { DISABLED });
        let w = self.quiet_width(label, icon.is_some());
        let mut left = x + QUIET_PAD;
        if let Some(icon) = icon {
            self.out
                .paint
                .glyph(icon, [left + 6.5, y + h / 2.0], 13.0, ink);
            left += 18.0;
        }
        let para = self.plain(label, TextSize::Sm, Weight::Regular, ink);
        let top = y + (h - para.lh) / 2.0;
        self.out
            .paint
            .para(self.ctx, &para, left, top, w, Align::Start, true);
        let kind = ControlKind::Button { primary: false };
        self.control_when(enabled, key, kind, label, [x, y, w, h], action);
    }

    pub(super) fn icon_button(
        &mut self,
        key: &str,
        label: &str,
        icon: Glyph,
        rect: [f32; 4],
        enabled: bool,
        action: Action,
    ) {
        let [x, y, w, h] = rect;
        let ink = self
            .palette
            .muted
            .alpha(if enabled { 1.0 } else { DISABLED });
        self.out
            .paint
            .glyph(icon, [x + w / 2.0, y + h / 2.0], 15.0, ink);
        let kind = ControlKind::Button { primary: false };
        self.control_when(enabled, key, kind, label, rect, action);
    }

    fn problem(&mut self, words: &str, why: &str, x: f32, y: f32, width: f32) -> f32 {
        let ink = self.palette.muted;
        let para = self.plain(words, TextSize::Sm, Weight::Regular, ink);
        let h = para.lh.max(24.0);
        self.out
            .paint
            .glyph(Glyph::Widget, [x + 8.0, y + h / 2.0], 16.0, ink);
        let room = (width - 24.0).max(1.0);
        let top = y + (h - para.lh) / 2.0;
        self.out
            .paint
            .para(self.ctx, &para, x + 24.0, top, room, Align::Start, true);
        let kind = ControlKind::Problem {
            message: why.to_owned(),
            reason: reason(why),
        };
        let w = 24.0 + para.natural().min(room);
        self.control(
            &format!("problem:{words}"),
            kind,
            words,
            [x, y, w, h],
            Action::None,
        );
        h
    }

    pub(super) fn caption(&mut self, label: &str, x: f32, y: f32, width: f32) -> f32 {
        let ink = self.palette.muted;
        let para = self.plain(label, TextSize::Sm, Weight::Regular, ink);
        self.out
            .paint
            .para(self.ctx, &para, x, y, width, Align::Start, false)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn fold(
        &mut self,
        key: &str,
        label: &str,
        open: bool,
        action: Action,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let ink = self.palette.muted;
        let para = self.plain(label, TextSize::Sm, Weight::Medium, ink);
        let room = (width - 18.0).max(1.0);
        let text_h = para.p.lines(room).len().max(1) as f32 * para.lh;
        let h = QUIET_H.max(text_h + 8.0);
        let glyph = if open { Glyph::Down } else { Glyph::Right };
        let top = y + (h - text_h) / 2.0;
        self.out
            .paint
            .glyph(glyph, [x + 6.0, top + para.lh / 2.0], 13.0, ink);
        self.out
            .paint
            .para(self.ctx, &para, x + 18.0, top, room, Align::Start, false);
        let w = 18.0 + para.natural().min(room);
        self.control(key, ControlKind::Fold { open }, label, [x, y, w, h], action);
        h
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn field(
        &mut self,
        key: &str,
        field: Field,
        (value, placeholder, name): (&str, &str, &str),
        button: Option<&str>,
        open: bool,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let line = self.ctx.line_height(TextSize::Body);
        let h = FIELD_H.max(line + 14.0);
        let button_w = button.map(|label| self.button_width(label).min(width));
        let beside = button_w.filter(|w| width - w - 8.0 >= 200.0);
        let field_w = beside.map_or(width, |w| width - w - 8.0);
        let sends = open && self.held.can_send;
        let open =
            open && (self.held.can_send || field.on_change.is_some() || field.on_submit.is_some());
        let shown = if open { 1.0 } else { DISABLED };
        self.field_box([x, y, field_w, h], shown);
        let typed = self.held.typed(&field.key, value).clone();
        let kind = ControlKind::Input {
            value: typed.text,
            placeholder: placeholder.to_owned(),
            text_size: self.ctx.typo.px(TextSize::Body.metrics().0),
            revision: typed.revision,
        };
        let name = [name, placeholder]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("Text");
        let id = super::layout::stable_id(key);
        self.control_when(
            open,
            key,
            kind,
            name,
            [x, y, field_w, h],
            Action::Field(field.clone()),
        );
        let (Some(label), Some(w)) = (button, button_w) else {
            return h;
        };
        let submit = Action::Submit(id, field);
        let at = if beside.is_some() {
            [x + width - w, y + (h - BUTTON_H) / 2.0, w]
        } else {
            [x + width - w, y + h + 8.0, w]
        };
        let button_h = self.button(&format!("{key}#send"), label, false, sends, submit, at);
        (at[1] + button_h - y).max(h)
    }

    fn field_box(&mut self, rect: [f32; 4], shown: f32) {
        let [x, y, w, h] = rect;
        let (fill, edge) = (self.palette.wash, self.palette.edge);
        self.out
            .paint
            .rect(x, y, w, h, 9.0, fill.alpha(0.6 * shown));
        self.out.paint.outline(
            [x + 0.5, y + 0.5, w - 1.0, h - 1.0],
            8.5,
            1.0,
            edge.alpha(shown),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn select(
        &mut self,
        key: &str,
        name: &str,
        labels: Vec<String>,
        values: Vec<String>,
        value: &str,
        handler: HandlerId,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let line = self.ctx.line_height(TextSize::Body);
        let h = FIELD_H.max(line + 14.0);
        let w = self
            .select_width(labels.iter().map(String::as_str))
            .min(width);
        let selected = values.iter().position(|v| v == value);
        let shown = selected.map_or(value, |ix| &labels[ix]);
        self.field_box([x, y, w, h], 1.0);
        let (ink, soft) = (self.palette.text, self.palette.muted);
        let para = self.plain(shown, TextSize::Body, Weight::Regular, ink);
        let room = w - FIELD_PAD * 2.0 - 18.0;
        let top = y + (h - para.lh) / 2.0;
        self.out.paint.para(
            self.ctx,
            &para,
            x + FIELD_PAD,
            top,
            room,
            Align::Start,
            true,
        );
        self.out.paint.glyph(
            Glyph::UpDown,
            [x + w - FIELD_PAD - 5.0, y + h / 2.0],
            14.0,
            soft,
        );
        let kind = ControlKind::Select {
            shown: shown.to_owned(),
            selected: selected.map(|ix| ix as u32),
            options: labels,
        };
        let name = if name.is_empty() { "Choose" } else { name };
        self.control(
            key,
            kind,
            name,
            [x, y, w, h],
            Action::Choose(handler, values),
        );
        h
    }

    pub(super) fn chart_data(
        &mut self,
        chart: &Chart,
        key: &str,
        path: &str,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let open = self.held.data.contains(key);
        let toggle = format!("{key}#data");
        let height = 4.0
            + self.fold(
                &toggle,
                "Data table",
                open,
                Action::Data(key.to_owned()),
                x,
                y + 4.0,
                width,
            );
        if !open {
            return height;
        }
        let (table, more) = data_table(chart);
        let mut height = height + self.table(&table, &format!("{path}.data"), x, y + height, width);
        if more > 0 {
            height += 4.0;
            height += self.caption(
                &format!("+{more} more"),
                x + TABLE_CELL_PAD,
                y + height,
                width,
            );
        }
        height
    }
}

/// A script's fault in words a reader can use, or none: the desktop's `ReplyPicture.plain`.
fn reason(why: &str) -> Option<String> {
    let mut line = why.trim().lines().next()?;
    while let Some((place, rest)) = line.split_once(": ")
        && (place.starts_with("visual:")
            || place.eq_ignore_ascii_case("error")
            || place == "runtime error")
    {
        line = rest;
    }
    let lower = line.to_lowercase();
    let raw = ["traceback", "attempt to", " nil", "stack", "panicked", "::"];
    if line.is_empty() || raw.iter().any(|said| lower.contains(said)) {
        return None;
    }
    let mut out: String = line.chars().take(140).collect();
    if out.len() < line.len() {
        out.push('…');
    }
    Some(out)
}

fn cell(text: String) -> Node {
    Node {
        kind: NodeKind::Text(zeron_visual::Text {
            spans: vec![Span {
                text,
                ..Default::default()
            }],
            size: TextSize::Sm,
            ..Default::default()
        }),
        width: None,
        grow: false,
        key: None,
    }
}

/// A chart's numbers, and how many rows are left out.
fn data_table(chart: &Chart) -> (zeron_visual::TableNode, usize) {
    let number = |v: Option<f64>| v.map_or_else(|| "–".to_owned(), |v| chart.format.format(v));
    let column = |label: &str, align| Column {
        label: label.to_owned(),
        align,
        width: None,
    };
    let mut columns = vec![column("", Align::Start)];
    let (rows, total): (Vec<Vec<Node>>, usize) = if chart.kind == ChartKind::Scatter {
        columns.extend([column("x", Align::End), column("y", Align::End)]);
        let points = chart.series.iter().flat_map(|s| {
            s.points.iter().map(|(x, y)| {
                vec![
                    cell(s.name.clone()),
                    cell(chart.x_format.format(*x)),
                    cell(number(Some(*y))),
                ]
            })
        });
        (
            points.take(DATA_ROWS).collect(),
            chart.series.iter().map(|s| s.points.len()).sum(),
        )
    } else {
        columns.extend(chart.series.iter().map(|s| column(&s.name, Align::End)));
        let total = super::chart::categories(chart);
        let rows = (0..total.min(DATA_ROWS))
            .map(|i| {
                let values = chart
                    .series
                    .iter()
                    .map(|s| cell(number(s.values.get(i).copied().flatten())));
                std::iter::once(cell(chart.x.get(i).cloned().unwrap_or_default()))
                    .chain(values)
                    .collect()
            })
            .collect();
        (rows, total)
    };
    let more = total - rows.len();
    let table = zeron_visual::TableNode {
        columns,
        rows,
        hover: false,
    };
    (table, more)
}
