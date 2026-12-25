//! What the agent does in the browser or in the Mac's apps: one line per turn at its first call, and
//! under it a card with the newest picture while it runs or is looked back on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use zeron_client::{MessagePart, SessionSnapshot};
use zeron_doc::schema::SessionMessageEntry;
use zeron_proto::control::{ControlPlace, ControlSession, ControlState, ControlStep, StepOutcome};
use zeron_text::WhiteSpace;

use super::display::{ColorRole, DisplayBuilder, WidgetKind};
use super::markdown::{Ctx, PText, Px, prepare_plain};
use super::rows::{Content, RowCore, RowKind, TranscriptInput, next_version, place_text_lines, quick_hash, row_key};
use super::style::{Family, TYPE, Weight};

const HEADER: f32 = 32.0;
const HEADER_GAP: f32 = 4.0;
const ICON: f32 = 15.0;
const CHEVRON: f32 = 12.0;
const GAP: f32 = 8.0;
const HIT: f32 = 36.0;
const STOP: f32 = 10.0;
const BAR: f32 = 44.0;
const BAR_PAD: f32 = 12.0;
const CARD_MAX: f32 = 470.0;
const CARD_RADIUS: f32 = 14.0;
const PICTURE_ASPECT: f32 = 0.62;
/// A finished card stays this long, then folds by itself.
const LINGER: Duration = Duration::from_millis(1800);

/// One picture of a run. A scroll that goes on is one step with a new picture each time it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ControlStill {
    pub seq: u32,
    pub ended_ms: Option<i64>,
}

/// The card's picture and what is drawn over it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ControlStage {
    pub turn: String,
    /// The newest one.
    pub picture: Option<ControlStill>,
    /// A Mac app's window rather than a page.
    pub app: bool,
    /// Steps that ended, a mark each; none once the run is over.
    pub marks: u32,
    pub running: bool,
    pub live: bool,
    /// The bar under the picture, painted by the row.
    pub bar: f32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ControlRunStep {
    pub seq: u32,
    pub label: String,
    /// Its own, else the last before it.
    pub picture: Option<ControlStill>,
    /// It was refused or did not work.
    pub failed: bool,
}

/// A turn's run for the full-screen view.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ControlRun {
    pub turn: String,
    pub title: String,
    pub status: String,
    pub app: bool,
    pub live: bool,
    pub steps: Vec<ControlRunStep>,
}

/// Its state over the relay is gone with the turn or the host, so a run without either is not live.
pub(crate) fn live(run: &ControlSession, working: bool) -> bool {
    !run.state.over() && (working || run.asks.is_some())
}

fn is_app(run: &ControlSession) -> bool {
    matches!(run.place, Some(ControlPlace::App { .. }))
}

fn kind(run: &ControlSession) -> &'static str {
    if is_app(run) { "Mac app" } else { "Browser" }
}

fn named(run: &ControlSession) -> Option<&str> {
    match run.place.as_ref()? {
        ControlPlace::Browser { origin: None, .. } => None,
        place => Some(place.name()),
    }
}

fn finished(run: &ControlSession) -> usize {
    run.dropped as usize + run.steps.iter().filter(|step| step.outcome != StepOutcome::Running).count()
}

fn steps(n: usize) -> String {
    if n == 1 { "1 step".to_owned() } else { format!("{n} steps") }
}

fn still(step: &ControlStep) -> Option<ControlStill> {
    step.picture.then_some(ControlStill { seq: step.seq, ended_ms: step.ended_ms })
}

fn seconds(run: &ControlSession) -> Option<i64> {
    let ended = run.steps.iter().filter_map(|step| step.ended_ms).max()?;
    Some(((ended - run.steps.first()?.started_ms) / 1000).max(1))
}

/// Refused at its question, nothing ran: the question's own line says so.
fn unused(run: &ControlSession) -> bool {
    run.dropped == 0 && run.steps.iter().all(|step| step.outcome == StepOutcome::Refused)
}

fn status(run: &ControlSession, live: bool, sign_in: bool) -> String {
    match run.state {
        ControlState::Asking if live && sign_in => "Waiting for you to sign in".into(),
        ControlState::Asking if live => "Waiting for your answer".into(),
        ControlState::Held if live => "You have control".into(),
        _ if live => run.steps.last().map(|step| step.label.clone()).unwrap_or_default(),
        ControlState::Stopped => "Stopped by you".into(),
        ControlState::Done => format!("Done, {}", steps(run.step_count())),
        _ => steps(run.step_count()),
    }
}

/// Whether the question a run waits on is a sign-in.
fn waits_on_sign_in(run: &ControlSession, entries: &[Arc<SessionMessageEntry>]) -> bool {
    let Some(asks) = &run.asks else { return false };
    entries.iter().rev().any(|entry| {
        entry.parts.iter().any(|part| {
            matches!(part, MessagePart::Input { request_id, questions, .. }
                if request_id == asks && questions.iter().any(|question| question.is_secret()))
        })
    })
}

pub(crate) fn control_run(snap: &SessionSnapshot, turn: &str) -> Option<ControlRun> {
    let run = snap.controls.get(turn)?;
    let live = live(run, snap.working);
    let mut last = None;
    Some(ControlRun {
        turn: run.turn.clone(),
        title: named(run).unwrap_or(kind(run)).to_owned(),
        status: status(run, live, waits_on_sign_in(run, &snap.transcript_messages())),
        app: is_app(run),
        live,
        steps: run
            .steps
            .iter()
            .map(|step| {
                last = still(step).or(last);
                ControlRunStep {
                    seq: step.seq,
                    label: step.label.clone(),
                    picture: last,
                    failed: matches!(step.outcome, StepOutcome::Refused | StepOutcome::Failed),
                }
            })
            .collect(),
    })
}

struct Turn {
    id: String,
    run: Option<Arc<ControlSession>>,
    placed: bool,
}

/// What the rows remember of runs between passes.
#[derive(Default)]
pub(crate) struct Runs {
    /// The person's choice for this chat: a live run is one line.
    pub hidden: bool,
    /// Live runs, and whether their card was open.
    live: HashMap<String, bool>,
    /// The newest picture each run has had.
    pictures: HashMap<String, ControlStill>,
    /// The finished card that folds next.
    pub fold: Option<(u64, Instant)>,
    /// Turns with calls whose run is not known.
    pub wanted: Vec<String>,
    turn: Option<Turn>,
    /// Kept while its run stands: an entry repaints with every word the agent writes.
    made: HashMap<String, (u64, Arc<RowCore>)>,
}

impl Runs {
    pub fn enter(&mut self, turn: Option<&str>, input: &TranscriptInput, placed: bool) {
        self.turn = turn.map(|id| Turn {
            id: id.to_owned(),
            run: input.controls.get(id).cloned(),
            placed,
        });
    }

    /// Whether this turn's calls are told by its run; if not, the host is asked for one.
    pub fn known(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.run.is_some())
    }

    pub fn want(&mut self) {
        if let Some(turn) = &self.turn
            && turn.run.is_none()
            && !self.wanted.contains(&turn.id)
        {
            self.wanted.push(turn.id.clone());
        }
    }

    pub fn sig(&self, input: &TranscriptInput) -> u64 {
        let Some(Turn { run: Some(run), placed, .. }) = &self.turn else { return 0 };
        self.run_sig(run, input) ^ *placed as u64
    }

    fn run_sig(&self, run: &ControlSession, input: &TranscriptInput) -> u64 {
        let live = live(run, input.working);
        quick_hash(&format!("{}{:?}{live}{}{}", run.version, run.state, live && self.hidden, waits_on_sign_in(run, &input.entries)))
    }

    /// The turn's row, once.
    pub fn row(&mut self, ctx: &mut Ctx, entry_id: &str, input: &TranscriptInput, expanded: &mut HashSet<u64>) -> Option<Arc<RowCore>> {
        let turn = self.turn.as_mut().filter(|turn| !turn.placed)?;
        let run = turn.run.clone()?;
        turn.placed = true;
        let sig = self.run_sig(&run, input);
        if let Some((seen, core)) = self.made.get(&run.turn)
            && *seen == sig
            && *core.entry_id == *entry_id
        {
            return Some(core.clone());
        }
        let live = live(&run, input.working);
        if !live && unused(&run) {
            return None;
        }
        let key = row_key(&format!("control:{}", run.turn));
        let picture = self.picture(&run);
        let open = (picture.is_some() || finished(&run) > 1).then(|| self.open(&run, key, live, expanded));
        let content = control_row(ctx, &run, live, open, picture, waits_on_sign_in(&run, &input.entries));
        let core = Arc::new(RowCore {
            key,
            version: next_version(),
            kind: RowKind::Control,
            entry_id: Arc::from(entry_id),
            content: Content::Control(content),
            copy_text: String::new(),
        });
        self.made.insert(run.turn.clone(), (sig, core.clone()));
        Some(core)
    }

    /// The newest turn's row when no call of its own shows one: an agent it started has the browser.
    pub fn tail(&mut self, ctx: &mut Ctx, input: &TranscriptInput, expanded: &mut HashSet<u64>) -> Option<Arc<RowCore>> {
        if self.turn.as_ref().is_none_or(|turn| turn.placed || turn.run.is_none()) {
            return None;
        }
        self.row(ctx, "", input, expanded)
    }

    /// A scroll that goes on has no picture until it ends again: its last one stays.
    fn picture(&mut self, run: &ControlSession) -> Option<ControlStill> {
        let kept = self.pictures.get(&run.turn).copied();
        let newest = run.steps.iter().rev().find_map(still);
        let picture = kept.into_iter().chain(newest).max_by_key(|still| (still.seq, still.ended_ms))?;
        self.pictures.insert(run.turn.clone(), picture);
        Some(picture)
    }

    fn open(&mut self, run: &ControlSession, key: u64, live: bool, expanded: &mut HashSet<u64>) -> bool {
        if live {
            self.live.insert(run.turn.clone(), !self.hidden);
            return !self.hidden;
        }
        if self.live.remove(&run.turn) == Some(true) {
            match run.state {
                ControlState::Stopped => {
                    expanded.insert(key);
                }
                _ => self.fold = Some((key, Instant::now() + LINGER)),
            }
        }
        expanded.contains(&key) || self.fold.is_some_and(|(folds, _)| folds == key)
    }

    pub fn invalidate(&mut self, key: u64) {
        self.made.retain(|_, (_, core)| core.key != key);
    }

    /// No finished card waits to fold, and a run that goes on was not seen before. Returns the rows that differ then.
    pub fn put_away(&mut self) -> Vec<u64> {
        self.pictures.clear();
        let live = self.live.drain().map(|(turn, _)| row_key(&format!("control:{turn}")));
        live.chain(self.fold.take().map(|(key, _)| key)).collect()
    }

    /// Other fonts or another text size.
    pub fn restyle(&mut self) {
        self.made.clear();
    }
}

pub(crate) struct ControlRow {
    icon: (&'static str, ColorRole),
    name: PText,
    detail: Option<PText>,
    count: Option<PText>,
    stops: bool,
    live: bool,
    /// None while there is nothing to look at.
    pub open: Option<bool>,
    card: Option<Card>,
}

struct Card {
    icon: (&'static str, ColorRole),
    status: PText,
    ticks: usize,
    stage: ControlStage,
}

fn control_row(ctx: &mut Ctx, run: &ControlSession, live: bool, open: Option<bool>, picture: Option<ControlStill>, sign_in: bool) -> ControlRow {
    let shows = open == Some(true);
    let (size, lh) = TYPE.small;
    let lh = ctx.typo.px(lh);
    let regular = ctx.typo.style(Family::Sans, Weight::Regular, false, size);
    let medium = ctx.typo.style(Family::Sans, Weight::Medium, false, size);
    let own = (if is_app(run) { "display" } else { "tool-global" }, ColorRole::TextSecondary);
    let done = finished(run);
    // Nothing has run yet, so there is nothing to stop.
    let first = run.state == ControlState::Asking && done == 0;
    let status = status(run, live, sign_in);
    let icon = match run.state {
        ControlState::Running if live => ("cursorarrow", ColorRole::Accent),
        ControlState::Held if live => ("person", ColorRole::Text),
        _ => own,
    };
    let name = match run.state {
        _ if live => kind(run).to_owned(),
        ControlState::Stopped => "Stopped".into(),
        _ => match named(run) {
            Some(name) => format!("Used {name}"),
            None => "Used the browser".into(),
        },
    };
    let detail = match (live, shows) {
        (true, true) => named(run).unwrap_or_default().to_owned(),
        (true, false) => status.clone(),
        _ => match seconds(run) {
            Some(secs) => format!("{} · {}", steps(run.step_count()), zeron_proto::transcript::format_elapsed(secs)),
            None => steps(run.step_count()),
        },
    };
    let count = (live && done > 0).then(|| steps(done));
    let mut plain = |text: &str, style, color| prepare_plain(ctx, text, style, lh, color, WhiteSpace::Pre);
    let card = shows.then(|| Card {
        icon: match run.state {
            ControlState::Stopped => ("stop.fill", ColorRole::Text),
            _ if !live => ("checkmark", ColorRole::Success),
            _ => icon,
        },
        status: plain(&status, regular, ColorRole::Text),
        ticks: if live || run.state == ControlState::Stopped { 0 } else { run.steps.len() },
        stage: ControlStage {
            turn: run.turn.clone(),
            picture,
            app: is_app(run),
            marks: if live { done as u32 } else { 0 },
            running: live && run.state == ControlState::Running,
            live,
            bar: 0.0,
            label: format!("{}, {status}", named(run).unwrap_or(kind(run))),
        },
    });
    ControlRow {
        icon,
        name: plain(&name, medium, ColorRole::Text),
        detail: (!detail.is_empty()).then(|| plain(&detail, regular, ColorRole::TextSecondary)),
        count: count.map(|count| plain(&count, regular, ColorRole::TextTertiary)),
        stops: live && !shows && !first,
        live,
        open,
        card,
    }
}

fn stop(px: Px, x: f32, top: f32, h: f32, out: &mut DisplayBuilder) {
    let (hit, side) = (px.v(HIT), px.v(STOP));
    out.fill(x + (hit - side) / 2.0, top + (h - side) / 2.0, side, side, px.v(2.5), ColorRole::TextSecondary);
    out.widget(WidgetKind::ControlStop, (x, top, hit, h), None);
}

pub(crate) fn place_control(row: &ControlRow, px: Px, x: f32, top: f32, cw: f32, out: Option<&mut DisplayBuilder>) -> f32 {
    let header = px.v(HEADER).max(row.name.lh);
    let card_w = cw.min(px.v(CARD_MAX));
    let picture_h = (card_w * PICTURE_ASPECT).round();
    let bar = px.v(BAR);
    let height = header + if row.card.is_some() { px.v(HEADER_GAP) + picture_h + bar } else { 0.0 };
    let Some(out) = out else { return height };
    let icon = px.v(ICON);
    let gap = px.v(GAP);
    let line = |text: &PText| top + (header - text.lh) / 2.0;
    let mut end = x + cw;
    if let Some(open) = row.open {
        let side = px.v(CHEVRON);
        out.widget(WidgetKind::ControlFold { open, live: row.live }, (x, top, cw, header), None);
        end -= px.v(HIT);
        let name = if open { "chevron.up" } else { "chevron.down" };
        let color = ColorRole::TextTertiary;
        out.widget(WidgetKind::Icon { name: name.into(), color }, (end + (px.v(HIT) - side) / 2.0, top + (header - side) / 2.0, side, side), None);
    }
    if row.stops {
        end -= px.v(HIT);
        stop(px, end, top, header, out);
    }
    let (name, color) = row.icon;
    out.widget(WidgetKind::Icon { name: name.into(), color }, (x, top + (header - icon) / 2.0, icon, icon), None);
    let count = row.count.as_ref().map(|count| {
        let w = count.p.max_content_width().ceil();
        end -= w;
        let at = (count, end, w);
        end -= gap;
        at
    });
    let name_x = x + icon + gap;
    let name_w = row.name.p.max_content_width().ceil().min((end - name_x).max(1.0));
    place_text_lines(&row.name, name_x, line(&row.name), name_w + 1.0, 1, px, out);
    let detail_x = name_x + name_w + gap;
    if let Some(detail) = row.detail.as_ref().filter(|_| end > detail_x) {
        place_text_lines(detail, detail_x, line(detail), end - detail_x, 1, px, out);
    }
    if let Some((count, x, w)) = count {
        place_text_lines(count, x, line(count), w + 1.0, 1, px, out);
    }
    let Some(card) = &row.card else { return height };
    let card_y = top + header + px.v(HEADER_GAP);
    out.fill(x, card_y, card_w, picture_h + bar, px.v(CARD_RADIUS), ColorRole::CardBackground);
    out.hairline(x, card_y, card_w, picture_h + bar, px.v(CARD_RADIUS), ColorRole::CardBorder);
    let stage = ControlStage { bar, ..card.stage.clone() };
    out.widget(WidgetKind::ControlPicture { stage }, (x, card_y, card_w, picture_h + bar), None);
    let bar_y = card_y + picture_h;
    let pad = px.v(BAR_PAD);
    let (name, color) = card.icon;
    out.widget(WidgetKind::Icon { name: name.into(), color }, (x + pad, bar_y + (bar - icon) / 2.0, icon, icon), None);
    let status_x = x + pad + icon + gap;
    let mut status_end = x + card_w - pad;
    if row.live {
        status_end = x + card_w - px.v(HIT) - px.v(4.0);
        stop(px, status_end, bar_y, bar, out);
    }
    if card.ticks > 0 {
        let (space, wide) = (px.v(3.0), card_w * 0.44);
        let each = (wide - space * (card.ticks - 1) as f32) / card.ticks as f32;
        status_end = x + card_w - pad - wide - gap;
        for i in 0..card.ticks {
            out.fill(status_end + gap + i as f32 * (each + space), bar_y + (bar - px.v(4.0)) / 2.0, each.max(1.0), px.v(4.0), px.v(2.0), ColorRole::ToolRail);
        }
    }
    place_text_lines(&card.status, status_x, bar_y + (bar - card.status.lh) / 2.0, (status_end - status_x).max(1.0), 1, px, out);
    height
}

pub(crate) fn heap_bytes(row: &ControlRow) -> usize {
    [Some(&row.name), row.detail.as_ref(), row.count.as_ref(), row.card.as_ref().map(|card| &card.status)]
        .into_iter()
        .flatten()
        .map(|text| text.p.heap_bytes())
        .sum()
}
