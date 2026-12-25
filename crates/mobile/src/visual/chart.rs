use zeron_visual::{Align, Chart, ChartKind, TextSize, Weight};

use super::Rgba;
use super::paint::{Face, Paint, TextCtx};
use super::palette::Palette;

const AXIS_GAP: f32 = 8.0;
pub(crate) const LEGEND_GAP: f32 = 8.0;
const LEGEND_GAP_X: f32 = 14.0;
const LEGEND_GAP_Y: f32 = 2.0;
const SWATCH: f32 = 8.0;
/// How much of the width the names of horizontal bars may take before they go over their bars.
const NAMES_SHARE: f32 = 0.35;
const TICK_GAP: f32 = 8.0;
const BAND_GAP: f32 = 6.0;
/// The least a group's bar gets of a crowded chart, which grows for it up to `GROWN`.
const BAR_LEAST: f32 = 8.0;
const GROWN: f32 = 900.0;
const NAME_LINES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Hover {
    pub category: Option<usize>,
    pub point: Option<(usize, usize)>,
}

fn domain(lo: f64, hi: f64, include_zero: bool) -> (f64, f64, Vec<f64>) {
    let (mut lo, mut hi) = (lo, hi);
    if include_zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0, vec![0.0, 1.0]);
    }
    if (hi - lo).abs() < f64::EPSILON {
        hi = lo + lo.abs().max(1.0);
    }
    let ticks = zeron_visual::nice_ticks(lo, hi, 4);
    let step = if ticks.len() > 1 {
        ticks[1] - ticks[0]
    } else {
        (hi - lo).max(1.0)
    };
    let lo = (lo / step).floor() * step;
    let hi = (hi / step).ceil() * step;
    (lo, hi, zeron_visual::nice_ticks(lo, hi, 4))
}

fn value_range(chart: &Chart) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    if chart.kind == ChartKind::Scatter {
        for (_, y) in chart.series.iter().flat_map(|s| &s.points) {
            lo = lo.min(*y);
            hi = hi.max(*y);
        }
    } else if chart.stacked {
        let n = chart
            .series
            .iter()
            .map(|s| s.values.len())
            .max()
            .unwrap_or(0);
        for i in 0..n {
            let (mut pos, mut neg) = (0.0, 0.0);
            for s in &chart.series {
                match s.values.get(i).copied().flatten() {
                    Some(v) if v >= 0.0 => pos += v,
                    Some(v) => neg += v,
                    None => {}
                }
            }
            lo = lo.min(neg);
            hi = hi.max(pos);
        }
    } else {
        for v in chart.series.iter().flat_map(|s| s.values.iter().flatten()) {
            lo = lo.min(*v);
            hi = hi.max(*v);
        }
    }
    (chart.y_min.unwrap_or(lo), chart.y_max.unwrap_or(hi))
}

pub(crate) fn categories(chart: &Chart) -> usize {
    chart
        .series
        .iter()
        .map(|s| s.values.len())
        .max()
        .unwrap_or(0)
        .max(chart.x.len())
}

fn x_extent(chart: &Chart) -> (f64, f64) {
    chart
        .series
        .iter()
        .flat_map(|s| &s.points)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (x, _)| {
            (lo.min(*x), hi.max(*x))
        })
}

fn xs() -> Face {
    Face::new(TextSize::Xs, Weight::Regular)
}

fn sm(weight: Weight) -> Face {
    Face::new(TextSize::Sm, weight)
}

fn measure(ctx: &mut TextCtx, text: &str, face: Face) -> f32 {
    ctx.line(text, face, Rgba::default()).natural()
}

fn widest<'t>(ctx: &mut TextCtx, texts: impl Iterator<Item = &'t str>) -> f32 {
    texts.map(|t| measure(ctx, t, xs())).fold(0.0, f32::max)
}

fn is_horizontal(chart: &Chart) -> bool {
    chart.kind == ChartKind::Bar && chart.horizontal
}

/// Every how many ticks one is labelled, so that no two labels touch. `ends` is the room past the
/// plot: a label wider than that leans inwards.
fn tick_stride(ctx: &mut TextCtx, labels: &[String], step: f32, ends: f32) -> usize {
    let label = widest(ctx, labels.iter().map(String::as_str));
    let need = label + (label / 2.0 - ends).max(0.0) + TICK_GAP;
    ((need / step.max(1.0)).ceil() as usize).max(1)
}

/// Whether the tick at `ix` is one of those labelled: counted from zero where there is one.
fn labelled(ticks: &[f64], ix: usize, stride: usize) -> bool {
    let from = ticks.iter().position(|t| *t == 0.0).unwrap_or(0);
    ix.abs_diff(from) % stride == 0
}

fn step(ticks: &[f64], lo: f64, hi: f64, width: f32) -> f32 {
    match ticks {
        [a, b, ..] => width * ((b - a) / (hi - lo)) as f32,
        _ => width,
    }
}

fn show_legend(chart: &Chart) -> bool {
    chart.legend && chart.series.len() > 1 && chart.series.iter().any(|s| !s.name.is_empty())
}

fn flow(widths: &[f32], width: f32) -> Vec<(f32, usize)> {
    let (mut x, mut row) = (0.0f32, 0usize);
    widths
        .iter()
        .map(|w| {
            if x > 0.0 && x + w > width + 0.5 {
                x = 0.0;
                row += 1;
            }
            let at = (x, row);
            x += w + LEGEND_GAP_X;
            at
        })
        .collect()
}

pub(crate) fn legend_height(
    ctx: &mut TextCtx,
    _palette: &Palette,
    chart: &Chart,
    width: f32,
) -> f32 {
    let line = ctx.line_height(TextSize::Sm);
    if !show_legend(chart) {
        return line;
    }
    let widths: Vec<f32> = chart
        .series
        .iter()
        .map(|s| (SWATCH + 6.0 + measure(ctx, &s.name, sm(Weight::Regular))).min(width))
        .collect();
    let rows = flow(&widths, width).last().map_or(0, |(_, row)| *row) + 1;
    rows as f32 * line + (rows - 1) as f32 * LEGEND_GAP_Y
}

struct Plan {
    plot: [f32; 4],
    lo: f64,
    hi: f64,
    ticks: Vec<f64>,
    x_lo: f64,
    x_hi: f64,
    x_ticks: Vec<f64>,
    tick_stride: usize,
    x_stride: usize,
    names: Names,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Names {
    /// One in every so many has its name, on one line.
    Every(usize),
    /// Under its own bar, on lines this wide.
    Wrapped(f32),
    /// Over its own bar.
    Above,
}

/// The names under upright bars or along a line, and how many lines they take.
fn names_below(ctx: &mut TextCtx, chart: &Chart, plot: f32) -> (Names, usize) {
    let n = categories(chart).max(1);
    let label = widest(ctx, chart.x.iter().map(String::as_str));
    if chart.kind != ChartKind::Bar {
        // The first and last lean inwards by half their width.
        let step = plot / n.saturating_sub(1).max(1) as f32;
        let need = if n > 1 { label * 1.5 + BAND_GAP } else { label };
        return (
            Names::Every(((need / step.max(1.0)).ceil() as usize).max(1)),
            1,
        );
    }
    let band = plot / n as f32;
    let stride = (((label + 12.0) / band.max(1.0)).ceil() as usize).max(1);
    let room = band - BAND_GAP;
    if stride > 1 && widest(ctx, chart.x.iter().flat_map(|x| x.split_whitespace())) <= room {
        let lines = chart
            .x
            .iter()
            .map(|x| ctx.line(x, xs(), Rgba::default()).p.line_count(room))
            .max()
            .unwrap_or(1);
        if lines <= NAME_LINES {
            return (Names::Wrapped(room), lines);
        }
    }
    (Names::Every(stride), 1)
}

fn value_axis(chart: &Chart) -> (f64, f64, Vec<f64>) {
    let (lo, hi) = value_range(chart);
    domain(lo, hi, chart.kind != ChartKind::Scatter)
}

fn left(ctx: &mut TextCtx, chart: &Chart, ticks: &[f64], width: f32) -> (f32, bool) {
    if !is_horizontal(chart) {
        let labels: Vec<String> = ticks.iter().map(|t| chart.format.format(*t)).collect();
        return (
            widest(ctx, labels.iter().map(String::as_str)) + AXIS_GAP,
            false,
        );
    }
    let names = widest(ctx, chart.x.iter().map(String::as_str));
    if names > width * NAMES_SHARE {
        (0.0, true)
    } else {
        (names + AXIS_GAP, false)
    }
}

const RIGHT: f32 = 4.0;
const RIGHT_TICKS: f32 = 12.0;

/// The narrowest it reads in beside others: `base`, or what its names need up to twice that.
pub(crate) fn least(ctx: &mut TextCtx, chart: &Chart, base: f32) -> f32 {
    let need = if is_horizontal(chart) {
        widest(ctx, chart.x.iter().map(String::as_str))
    } else if chart.kind == ChartKind::Bar {
        let word = widest(ctx, chart.x.iter().flat_map(|x| x.split_whitespace()));
        let (_, _, ticks) = value_axis(chart);
        let (left, _) = left(ctx, chart, &ticks, 0.0);
        left + categories(chart) as f32 * (word + BAND_GAP) + RIGHT
    } else {
        0.0
    };
    need.clamp(base, base * 2.0)
}

/// Its height without the legend: what the script asks for, or what its names need.
pub(crate) fn height(ctx: &mut TextCtx, chart: &Chart, width: f32) -> f32 {
    let line = ctx.line_height(TextSize::Xs);
    let n = categories(chart).max(1);
    if chart.kind == ChartKind::Scatter {
        return chart.height;
    }
    let (_, _, ticks) = value_axis(chart);
    let (left, above) = left(ctx, chart, &ticks, width);
    if !is_horizontal(chart) {
        let (_, lines) = names_below(ctx, chart, (width - left - RIGHT).max(0.0));
        return chart.height + (lines - 1) as f32 * line;
    }
    let groups = if chart.stacked {
        1
    } else {
        chart.series.len().max(1)
    };
    let bars = groups as f32 * BAR_LEAST;
    let band = if above { line + bars } else { line.max(bars) } + BAND_GAP;
    let need = n as f32 * band + line * 1.5 + AXIS_GAP / 2.0;
    chart.height.max(need.min(GROWN))
}

fn plan(ctx: &mut TextCtx, chart: &Chart, width: f32, legend: f32) -> Plan {
    let tick_line = ctx.line_height(TextSize::Xs);
    let scatter = chart.kind == ChartKind::Scatter;
    let horizontal = is_horizontal(chart);
    let (lo, hi, ticks) = value_axis(chart);
    let (x_lo, x_hi, x_ticks) = if scatter {
        let (a, b) = x_extent(chart);
        domain(a, b, false)
    } else {
        (0.0, 1.0, Vec::new())
    };
    let n = categories(chart).max(1);
    let (left, above) = left(ctx, chart, &ticks, width);
    let right = if horizontal || scatter {
        RIGHT_TICKS
    } else {
        RIGHT
    };
    let plot_width = (width - left - right).max(0.0);
    let (names, lines) = if above {
        (Names::Above, 1)
    } else if horizontal || scatter {
        (Names::Every(1), 1)
    } else {
        names_below(ctx, chart, plot_width)
    };
    let top = legend + LEGEND_GAP + tick_line / 2.0;
    let bottom = tick_line * lines as f32 + AXIS_GAP / 2.0;
    let total = legend + LEGEND_GAP + height(ctx, chart, width);
    let plot = [left, top, plot_width, (total - bottom - top).max(0.0)];
    let names = match names {
        Names::Every(_) if horizontal => {
            let band = plot[3] / n as f32;
            Names::Every(((tick_line / band.max(1.0)).ceil() as usize).max(1))
        }
        names => names,
    };
    let stride = |ctx: &mut TextCtx, ticks: &[f64], lo, hi, format: &zeron_visual::NumberFormat| {
        let labels: Vec<String> = ticks.iter().map(|t| format.format(*t)).collect();
        tick_stride(
            ctx,
            &labels,
            step(ticks, lo, hi, plot_width),
            left.min(right),
        )
    };
    let along = if horizontal {
        stride(ctx, &ticks, lo, hi, &chart.format)
    } else {
        ((tick_line / step(&ticks, lo, hi, plot[3]).max(1.0)).ceil() as usize).max(1)
    };
    let x_stride = if scatter {
        stride(ctx, &x_ticks, x_lo, x_hi, &chart.x_format)
    } else {
        1
    };
    Plan {
        plot,
        lo,
        hi,
        ticks,
        x_lo,
        x_hi,
        x_ticks,
        tick_stride: along,
        x_stride,
        names,
    }
}

pub(crate) fn hover_at(
    ctx: &mut TextCtx,
    chart: &Chart,
    width: f32,
    legend: f32,
    [x, y]: [f32; 2],
) -> Hover {
    let plan = plan(ctx, chart, width, legend);
    let [px, py, pw, ph] = plan.plot;
    if pw <= 0.0 || ph <= 0.0 {
        return Hover::default();
    }
    let n = categories(chart);
    if chart.kind == ChartKind::Scatter {
        let mut best: Option<(f32, usize, usize)> = None;
        for (s, series) in chart.series.iter().enumerate() {
            for (p, (vx, vy)) in series.points.iter().enumerate() {
                let sx = px + pw * ((vx - plan.x_lo) / (plan.x_hi - plan.x_lo)) as f32;
                let sy = py + ph * (1.0 - ((vy - plan.lo) / (plan.hi - plan.lo)) as f32);
                let d = (sx - x).hypot(sy - y);
                if d < 24.0 && best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, s, p));
                }
            }
        }
        return Hover {
            category: None,
            point: best.map(|(_, s, p)| (s, p)),
        };
    }
    let along = if is_horizontal(chart) {
        (y - py) / ph
    } else {
        (x - px) / pw
    };
    let ix = if chart.kind == ChartKind::Bar || n <= 1 {
        (along * n as f32).floor()
    } else {
        (along * (n - 1) as f32).round()
    };
    Hover {
        category: (0.0..n as f32).contains(&ix).then_some(ix as usize),
        point: None,
    }
}

pub(crate) fn paint(
    ctx: &mut TextCtx,
    palette: &Palette,
    chart: &Chart,
    width: f32,
    legend: f32,
    hover: Hover,
) -> Paint {
    let mut out = Paint::default();
    paint_legend(&mut out, ctx, palette, chart, width, legend, hover);
    let plan = plan(ctx, chart, width, legend);
    paint_plot(&mut out, ctx, palette, chart, &plan, width, hover);
    out
}

struct LegendItem {
    swatch: Option<Rgba>,
    name: String,
    value: Option<String>,
    weight: Weight,
    color: Rgba,
}

impl LegendItem {
    fn text(name: String, weight: Weight, color: Rgba) -> Self {
        Self {
            swatch: None,
            name,
            value: None,
            weight,
            color,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_legend(
    out: &mut Paint,
    ctx: &mut TextCtx,
    palette: &Palette,
    chart: &Chart,
    width: f32,
    band: f32,
    hover: Hover,
) {
    let line = ctx.line_height(TextSize::Sm);
    let mut items: Vec<LegendItem> = Vec::new();
    if let Some(label) = hover.category.and_then(|i| chart.x.get(i)) {
        items.push(LegendItem::text(
            label.clone(),
            Weight::Medium,
            palette.text,
        ));
    }
    if let Some((s, p)) = hover.point {
        let (x, y) = chart.series[s].points[p];
        let text = format!("{} · {}", chart.x_format.format(x), chart.format.format(y));
        items.push(LegendItem::text(text, Weight::Regular, palette.text));
    }
    if show_legend(chart) || hover.category.is_some() {
        for series in &chart.series {
            items.push(LegendItem {
                swatch: Some(palette.color(series.color)),
                name: series.name.clone(),
                value: hover
                    .category
                    .and_then(|i| series.values.get(i).copied().flatten())
                    .map(|v| chart.format.format(v)),
                weight: Weight::Regular,
                color: palette.muted,
            });
        }
    }
    let widths: Vec<f32> = items
        .iter()
        .map(|item| {
            let name = item.swatch.map_or(0.0, |_| SWATCH + 6.0)
                + measure(ctx, &item.name, sm(item.weight));
            let value = item
                .value
                .as_ref()
                .map_or(0.0, |v| 6.0 + measure(ctx, v, sm(Weight::Regular)));
            (name + value).min(width)
        })
        .collect();
    let rows = ((band + LEGEND_GAP_Y) / (line + LEGEND_GAP_Y))
        .floor()
        .max(1.0) as usize;
    for (((x, row), item), room) in flow(&widths, width).into_iter().zip(&items).zip(&widths) {
        if row >= rows {
            break;
        }
        let top = row as f32 * (line + LEGEND_GAP_Y);
        let mut at = x;
        if let Some(swatch) = item.swatch {
            out.rect(at, top + (line - SWATCH) / 2.0, SWATCH, SWATCH, 2.0, swatch);
            at += SWATCH + 6.0;
        }
        let value = item
            .value
            .as_ref()
            .map_or(0.0, |v| 6.0 + measure(ctx, v, sm(Weight::Regular)));
        let name = ctx.line(&item.name, sm(item.weight), item.color);
        let room = (x + room - at - value + 0.5).max(1.0);
        out.draw_para(ctx, &name, at, top, room, Align::Start, true);
        at += name.natural().min(room);
        if let Some(value) = &item.value {
            out.label(
                ctx,
                value,
                sm(Weight::Regular),
                palette.text,
                [at + 6.0, top],
                Align::Start,
                Align::Start,
            );
        }
    }
}

fn paint_plot(
    out: &mut Paint,
    ctx: &mut TextCtx,
    palette: &Palette,
    chart: &Chart,
    plan: &Plan,
    width: f32,
    hover: Hover,
) {
    let [ox, oy, pw, ph] = plan.plot;
    if pw <= 4.0 || ph <= 4.0 {
        return;
    }
    let horizontal = is_horizontal(chart);
    let n = categories(chart).max(1);
    let value_t = |v: f64| ((v - plan.lo) / (plan.hi - plan.lo)) as f32;
    let vy = |v: f64| oy + ph * (1.0 - value_t(v));
    let vx = |v: f64| ox + pw * value_t(v);
    let (grid, muted) = (palette.border, palette.muted);

    let under = |out: &mut Paint, ctx: &mut TextCtx, label: &str, x: f32| {
        let half = measure(ctx, label, xs()) / 2.0;
        let x = x.min(width - half).max(half);
        let at = [x, oy + ph + AXIS_GAP / 2.0];
        out.label(ctx, label, xs(), muted, at, Align::Center, Align::Start);
    };
    for (ix, tick) in plan.ticks.iter().enumerate() {
        let label = chart.format.format(*tick);
        let shown = labelled(&plan.ticks, ix, plan.tick_stride);
        if horizontal {
            let x = vx(*tick);
            out.stroke([[x, oy], [x, oy + ph]], false, 1.0, None, grid);
            if shown {
                under(out, ctx, &label, x);
            }
        } else {
            let y = vy(*tick);
            out.stroke([[ox, y], [ox + pw, y]], false, 1.0, None, grid);
            if !shown {
                continue;
            }
            out.label(
                ctx,
                &label,
                xs(),
                muted,
                [ox - AXIS_GAP, y],
                Align::End,
                Align::Center,
            );
        }
    }

    match chart.kind {
        ChartKind::Bar => {
            let band = if horizontal { ph } else { pw } / n as f32;
            if let Some(i) = hover.category {
                let start = if horizontal { oy } else { ox } + band * i as f32;
                if horizontal {
                    out.rect(ox, start, pw, band, 4.0, palette.wash);
                } else {
                    out.rect(start, oy, band, ph, 4.0, palette.wash);
                }
            }
            let groups = if chart.stacked {
                1
            } else {
                chart.series.len().max(1)
            };
            let name = if plan.names == Names::Above {
                ctx.line_height(TextSize::Xs)
            } else {
                0.0
            };
            let inner = if name > 0.0 {
                (band - name - BAND_GAP).max(1.0)
            } else {
                band * 0.72
            };
            let bar = (inner / groups as f32).max(1.0);
            for i in 0..n {
                let start = band * i as f32 + name + (band - name - inner) / 2.0;
                let (mut pos, mut neg) = (0.0f64, 0.0f64);
                for (s, series) in chart.series.iter().enumerate() {
                    let Some(v) = series.values.get(i).copied().flatten() else {
                        continue;
                    };
                    let (from, to) = if chart.stacked {
                        if v >= 0.0 {
                            pos += v;
                            (pos - v, pos)
                        } else {
                            neg += v;
                            (neg - v, neg)
                        }
                    } else {
                        (0.0f64.clamp(plan.lo, plan.hi), v)
                    };
                    let offset = if chart.stacked { 0.0 } else { bar * s as f32 };
                    let gap = if groups > 1 && !chart.stacked {
                        1.0
                    } else {
                        0.0
                    };
                    let radius = if chart.stacked { 0.0 } else { 2.0 };
                    let color = palette.color(series.color);
                    if horizontal {
                        let y = oy + start + offset;
                        let (a, b) = (vx(from), vx(to));
                        out.rect(a.min(b), y, (a - b).abs(), bar - gap, radius, color);
                    } else {
                        let x = ox + start + offset;
                        let (a, b) = (vy(from), vy(to));
                        out.rect(x, a.min(b), bar - gap, (a - b).abs(), radius, color);
                    }
                }
            }
            for (i, label) in chart.x.iter().enumerate().take(n) {
                let center = band * (i as f32 + 0.5);
                match plan.names {
                    Names::Every(stride) if i % stride != 0 => {}
                    Names::Every(_) if horizontal => {
                        out.label(
                            ctx,
                            label,
                            xs(),
                            muted,
                            [ox - AXIS_GAP, oy + center],
                            Align::End,
                            Align::Center,
                        );
                    }
                    Names::Every(_) => under(out, ctx, label, ox + center),
                    Names::Wrapped(room) => {
                        let para = ctx.line(label, xs(), muted);
                        let (x, y) = (ox + center - room / 2.0, oy + ph + AXIS_GAP / 2.0);
                        out.draw_para(ctx, &para, x, y, room, Align::Center, false);
                    }
                    Names::Above => {
                        let para = ctx.line(label, xs(), muted);
                        let y = oy + band * i as f32 + BAND_GAP / 2.0;
                        out.draw_para(ctx, &para, ox, y, width - ox, Align::Start, true);
                    }
                }
            }
        }
        ChartKind::Line | ChartKind::Area => {
            let x_at = |i: usize| {
                if n <= 1 {
                    ox + pw / 2.0
                } else {
                    ox + pw * i as f32 / (n - 1) as f32
                }
            };
            if let Some(i) = hover.category {
                let x = x_at(i);
                out.stroke(
                    [[x, oy], [x, oy + ph]],
                    false,
                    1.0,
                    None,
                    palette.border_strong,
                );
            }
            let stacked = chart.stacked && chart.kind == ChartKind::Area;
            let mut under = vec![
                if stacked {
                    0.0
                } else {
                    0.0f64.clamp(plan.lo, plan.hi)
                };
                n
            ];
            for series in &chart.series {
                let color = palette.color(series.color);
                let tops: Vec<Option<f64>> = series
                    .values
                    .iter()
                    .zip(&under)
                    .map(|(v, under)| v.map(|v| if stacked { under + v } else { v }))
                    .collect();
                let mut runs: Vec<Vec<[f32; 2]>> = vec![Vec::new()];
                let mut floors: Vec<Vec<[f32; 2]>> = vec![Vec::new()];
                for (i, top) in tops.iter().enumerate() {
                    match top {
                        Some(top) => {
                            runs.last_mut().expect("a run").push([x_at(i), vy(*top)]);
                            floors
                                .last_mut()
                                .expect("a run")
                                .push([x_at(i), vy(under[i])]);
                        }
                        None => {
                            runs.push(Vec::new());
                            floors.push(Vec::new());
                        }
                    }
                }
                for (run, floor) in runs.iter().zip(&floors).filter(|(r, _)| !r.is_empty()) {
                    if chart.kind == ChartKind::Area && run.len() > 1 {
                        let area = run.iter().chain(floor.iter().rev()).copied();
                        out.fill(area, color.alpha(0.22));
                    }
                    if run.len() == 1 {
                        out.dot(run[0], 2.5, color);
                    } else {
                        out.stroke(run.iter().copied(), false, 1.75, None, color);
                    }
                }
                if let Some(i) = hover.category
                    && let Some(Some(top)) = tops.get(i)
                {
                    out.dot([x_at(i), vy(*top)], 3.5, color);
                }
                if stacked {
                    for (under, top) in under.iter_mut().zip(&tops) {
                        *under = top.unwrap_or(*under);
                    }
                }
            }
            for (i, label) in chart.x.iter().enumerate().take(n) {
                if matches!(plan.names, Names::Every(stride) if i % stride != 0) {
                    continue;
                }
                let align = if n > 1 && i == 0 {
                    Align::Start
                } else if n > 1 && i == n - 1 {
                    Align::End
                } else {
                    Align::Center
                };
                out.label(
                    ctx,
                    label,
                    xs(),
                    muted,
                    [x_at(i), oy + ph + AXIS_GAP / 2.0],
                    align,
                    Align::Start,
                );
            }
        }
        ChartKind::Scatter => {
            let sx = |x: f64| ox + pw * ((x - plan.x_lo) / (plan.x_hi - plan.x_lo)) as f32;
            for (ix, tick) in plan.x_ticks.iter().enumerate() {
                let x = sx(*tick);
                out.stroke([[x, oy], [x, oy + ph]], false, 1.0, None, grid);
                if labelled(&plan.x_ticks, ix, plan.x_stride) {
                    under(out, ctx, &chart.x_format.format(*tick), x);
                }
            }
            for (s, series) in chart.series.iter().enumerate() {
                let color = palette.color(series.color);
                for (ix, (x, y)) in series.points.iter().enumerate() {
                    let r = if hover.point == Some((s, ix)) {
                        5.0
                    } else {
                        3.0
                    };
                    out.dot([sx(*x), vy(*y)], r, color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_include_zero_for_bars_and_land_on_ticks() {
        let (lo, hi, ticks) = domain(12.0, 87.0, true);
        assert_eq!((lo, hi), (0.0, 100.0));
        assert_eq!(ticks.first(), Some(&0.0));
        assert_eq!(ticks.last(), Some(&100.0));
        let (lo, hi, _) = domain(-3.0, 7.0, false);
        assert!(lo <= -3.0 && hi >= 7.0);
    }

    #[test]
    fn legend_entries_flow_onto_new_rows() {
        let at = flow(&[40.0, 40.0, 40.0], 100.0);
        assert_eq!(at, vec![(0.0, 0), (54.0, 0), (0.0, 1)]);
    }
}
