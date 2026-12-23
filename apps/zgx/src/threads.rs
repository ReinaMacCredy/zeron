use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
};

use serde_json::{Value as Json, json};
use zeron_proto::route_preview;
use zeron_proto::routing::Preview;
use zeron_proto::threads::{self, GoneThread, Origin, RowOf, ThreadChange, ThreadItem, ThreadRow, ThreadSection, WorksFor};
use zeron_proto::{Chat, ChatIndicator, RouteTarget, Session, TaskStep, ThreadState};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::auth::text;
use crate::engine;

pub(crate) const PLAN_REQUEST: &str = "plan";

#[derive(Default)]
struct Threads {
    steps: RefCell<Vec<TaskStep>>,
    steps_watch: RefCell<Option<engine::rpc::Watch>>,
    activity: RefCell<HashMap<String, Activity>>,
    activity_watch: RefCell<Option<engine::rpc::Watch>>,
    watching: Cell<bool>,
    shared: RefCell<Vec<(u64, Shared)>>,
    next_window: Cell<u64>,
    leads: RefCell<HashMap<String, Lead>>,
    values: RefCell<BTreeMap<String, Value>>,
    previews: RefCell<HashMap<String, (String, Option<Preview>)>>,
    followed: RefCell<HashMap<String, Option<String>>>,
    peers: RefCell<HashMap<String, Vec<String>>>,
    due: Cell<Option<i64>>,
}

thread_local! {
    static THREADS: Rc<Threads> = Rc::new(Threads::default());
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Lead {
    has_plan: bool,
    pending: bool,
    overview: String,
    agent: Option<RouteTarget>,
    steps: Vec<(String, String)>,
    states: Vec<ThreadState>,
    rows: Vec<Row>,
    yours: Vec<Row>,
    sections: Vec<(ThreadSection, Vec<ThreadItem>)>,
    unstarted: Option<(String, Vec<&'static str>)>,
    number: u32,
    closed: Vec<Closed>,
    archived_count: usize,
    archived: Vec<Archived>,
}

#[derive(Clone, Debug, PartialEq)]
struct Archived {
    chat: String,
    title: String,
    at: i64,
    created: i64,
    settled: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Closed {
    number: u32,
    overview: String,
    written: i64,
    closed: i64,
    ran: Option<i64>,
    until: Option<String>,
    order: Vec<String>,
    states: Vec<ThreadState>,
    rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    key: String,
    kind: &'static str,
    chat: Option<String>,
    step: Option<String>,
    number: Option<usize>,
    plan: Option<u32>,
    title: String,
    step_title: Option<String>,
    state: ThreadState,
    harness: Option<String>,
    model: Option<String>,
    line: Option<String>,
    role: Option<String>,
    target: Option<RouteTarget>,
    routed: Option<RouteTarget>,
    spec: Option<String>,
    locked: bool,
    updated: Option<i64>,
    background: Vec<String>,
    attempt: Option<usize>,
    earlier: Vec<(String, String)>,
    turn: Option<zeron_proto::TurnFacts>,
    activity: Option<Activity>,
    note: Option<(String, i64)>,
    turn_started_at: Option<i64>,
    created: Option<i64>,
    branch: Option<String>,
    kept: Option<String>,
    archived: bool,
    cut_off: bool,
    reading: bool,
    origin: Option<(Origin, bool)>,
    unseen: bool,
    changes: Vec<ThreadChange>,
}

impl Row {
    /// As the Luau list's `key_of`.
    fn list_key(&self) -> String {
        self.step.as_ref().map_or_else(|| self.key.clone(), |step| format!("step:{step}"))
    }

    fn listed(&self) -> ThreadRow {
        ThreadRow {
            key: self.list_key(),
            title: self.title.clone(),
            of: match self.kind {
                "yours" => RowOf::Person,
                "peer" => RowOf::Watched,
                _ => RowOf::Lead,
            },
            state: self.state,
            cut_off: self.cut_off,
            reading: self.reading,
            archived: self.archived,
            created: self.created,
            updated: self.updated,
        }
    }
}

const ARCHIVED_SHOWN: usize = 300;
const DAY: chrono::Duration = chrono::Duration::hours(24);

#[derive(Clone, Debug, Default, PartialEq)]
struct Activity {
    line: Option<String>,
    at: i64,
    quiet_since: Option<i64>,
}

fn activities(item: &Json) -> HashMap<String, Activity> {
    item["threads"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, a)| {
            let activity = Activity { line: a["activity"].as_str().map(str::to_owned), at: a["activityAt"].as_i64().unwrap_or_default(), quiet_since: a["quietSince"].as_i64() };
            (id.clone(), activity)
        })
        .collect()
}

/// What each working row's thread does now; whether any row says something else for it.
fn tell(rows: &mut [Row], said: &HashMap<String, Activity>) -> bool {
    let mut moved = false;
    for row in rows.iter_mut().filter(|r| r.state == ThreadState::Working) {
        let doing = row.chat.as_ref().and_then(|id| said.get(id));
        if row.activity.as_ref() != doing {
            row.activity = doing.cloned();
            moved = true;
        }
    }
    moved
}

struct Inputs<'a> {
    chats: &'a Json,
    parsed: &'a dyn Fn(&str, &Json) -> Option<Rc<Chat>>,
    live: &'a dyn Fn(&str) -> Option<Session>,
    now: chrono::DateTime<chrono::Utc>,
    steps: &'a [TaskStep],
    peers: &'a HashMap<String, Vec<String>>,
    followed: &'a HashSet<String>,
    previews: &'a HashMap<String, (String, Option<Preview>)>,
    activity: &'a HashMap<String, Activity>,
    /// When the rows next change by the clock alone, where no session going stale tells (Unix seconds).
    turns_at: Cell<Option<i64>>,
}

impl Inputs<'_> {
    fn turns(&self, at: chrono::DateTime<chrono::Utc>) {
        let at = at.timestamp() + 1;
        if at > self.now.timestamp() && self.turns_at.get().is_none_or(|was| at < was) {
            self.turns_at.set(Some(at));
        }
    }
}

/// crates/proto threads.rs `lead_reads`: how long after its lead's turn a finished thread still reads as being read.
fn read_until(chat: &Chat, lead: Option<&Session>) -> Option<chrono::DateTime<chrono::Utc>> {
    let done = chat.delegation.as_ref()?.completed_at?;
    Some(lead?.last_turn_outcome?.finished_at.max(done) + chrono::Duration::seconds(30))
}

fn word(state: ThreadState) -> String {
    serde_json::to_value(state).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn first_line(text: Option<&str>) -> Option<String> {
    text?.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned)
}

fn thread_row(chat: &Chat, kind: &'static str, state: ThreadState, step: Option<(&TaskStep, usize)>) -> Row {
    let config = chat.config.as_ref();
    Row {
        key: format!("{kind}:{}", chat.id),
        kind,
        chat: Some(chat.id.clone()),
        step: step.map(|(s, _)| s.id.clone()),
        number: step.map(|(_, n)| n),
        plan: step.map(|(s, _)| s.plan),
        title: threads::row_title(chat, step.map(|(s, _)| s)),
        step_title: step.map(|(s, _)| s.title.clone()),
        state,
        harness: config.map(|c| c.harness.as_str().to_owned()),
        model: config.and_then(|c| c.model.clone()),
        line: first_line(threads::said(chat, state)),
        role: step.and_then(|(s, _)| s.role.clone()),
        target: step.and_then(|(s, _)| s.target.clone()),
        routed: None,
        spec: step.map(|(s, _)| s.notes.clone()),
        locked: step.is_some(),
        updated: Some(chat.last_message_at.unwrap_or(chat.created_at).timestamp()),
        background: Vec::new(),
        attempt: None,
        earlier: Vec::new(),
        turn: None,
        activity: None,
        note: chat.delegation.as_ref().filter(|d| d.is_running()).and_then(|d| d.progress.as_ref()).map(|p| (p.note.clone(), p.at.timestamp())),
        turn_started_at: None,
        created: Some(chat.created_at.timestamp()),
        branch: None,
        kept: chat.delegation.as_ref().and_then(|d| d.kept.clone()),
        archived: chat.archived,
        cut_off: false,
        reading: false,
        origin: None,
        unseen: false,
        changes: Vec::new(),
    }
}

fn background(chat: &Chat, session: Option<&Session>, now: chrono::DateTime<chrono::Utc>) -> Vec<String> {
    let held = chat.delegation.as_ref().is_some_and(|d| d.is_running())
        && session.is_some_and(|s| s.status == zeron_proto::SessionStatus::Idle && zeron_proto::view::waiting(Some(s), now).is_none());
    if !held {
        return Vec::new();
    }
    zeron_proto::view::background_tasks(session, now).iter().map(|t| zeron_proto::background::task_label(t).lines().next().unwrap_or_default().to_owned()).collect()
}

#[cfg(test)]
thread_local! {
    static JOINS: Cell<usize> = const { Cell::new(0) };
}

fn join(i: &Inputs) -> HashMap<String, Lead> {
    #[cfg(test)]
    JOINS.with(|n| n.set(n.get() + 1));
    let steps: Vec<&TaskStep> = i.steps.iter().filter(|s| !s.deleted).collect();
    let mut leads: HashSet<&str> = steps.iter().map(|s| s.owner_chat_id.as_str()).collect();
    let mut wanted: HashSet<&str> = steps.iter().flat_map(|s| s.chat_id.iter().chain(&s.earlier)).map(String::as_str).collect();
    for (id, peers) in i.peers {
        if !peers.is_empty() {
            leads.insert(id);
            wanted.extend(peers.iter().map(String::as_str));
        }
    }
    let rows = i.chats.as_array().map(Vec::as_slice).unwrap_or_default();
    for c in rows {
        let Some(id) = c["id"].as_str() else { continue };
        if let Some(owner) = c["delegation"]["delegatedByChatId"].as_str() {
            leads.insert(owner);
            wanted.insert(id);
        }
        if c["archived"].as_bool() != Some(true) {
            for link in ["createdByChatId", "sidechatSourceChatId", "forkedFromChatId"] {
                if let Some(from) = c[link].as_str() {
                    leads.insert(from);
                    wanted.insert(id);
                }
            }
        }
        if c["plan"].is_object() || c["planPending"].as_bool() == Some(true) {
            leads.insert(id);
        }
    }
    wanted.extend(leads.iter().copied());
    let parsed: Vec<Rc<Chat>> = rows.iter().filter_map(|c| (i.parsed)(c["id"].as_str().filter(|id| wanted.contains(id))?, c)).collect();
    let chats: HashMap<&str, &Chat> = parsed.iter().map(|c| (c.id.as_str(), &**c)).collect();
    let indicator = |c: &Chat| indicator(c, (i.live)(&c.id).as_ref(), i.now);
    let mut children: HashMap<&str, Vec<&Chat>> = HashMap::new();
    let mut put_away: HashMap<&str, Vec<&Chat>> = HashMap::new();
    let mut yours: HashMap<&str, Vec<&Chat>> = HashMap::new();
    for c in chats.values().copied() {
        let Some(relation) = c.relation_in(i.steps) else { continue };
        let to = match relation.works_for {
            WorksFor::Lead if c.archived => &mut put_away,
            WorksFor::Lead => &mut children,
            WorksFor::Person if c.archived || c.is_old_aside(i.now) => continue,
            WorksFor::Person => {
                if c.is_old_aside(i.now + DAY) {
                    i.turns(c.last_message_at.unwrap_or(c.created_at) + DAY);
                }
                &mut yours
            }
        };
        to.entry(relation.from).or_default().push(c);
    }
    let mut out = HashMap::new();
    for lead_id in leads {
        let Some(lead) = chats.get(lead_id).copied() else { continue };
        let all: Vec<&TaskStep> = route_preview::plan_steps(lead_id, i.steps);
        let plan: Vec<&TaskStep> = all.iter().copied().filter(|s| lead.in_current_plan(s)).collect();
        let thread_of = |s: &TaskStep| s.chat_id.as_deref().and_then(|id| chats.get(id).copied()).filter(|c| !c.left_its_step());
        let states_of = |plan: &[&TaskStep]| -> Vec<ThreadState> { plan.iter().map(|s| zeron_proto::step_state(s, thread_of(s), thread_of(s).map(indicator))).collect() };
        let rows_of = |plan: &[&TaskStep], states: &[ThreadState], targets: &mut dyn Iterator<Item = Option<RouteTarget>>| -> Vec<Row> {
            let shows = threads::shown_at(plan);
            let mut rows = Vec::new();
            for (ix, s) in plan.iter().enumerate() {
                match thread_of(s) {
                    Some(t) if shows.get(t.id.as_str()) == Some(&ix) => rows.push(Row {
                        background: background(t, (i.live)(&t.id).as_ref(), i.now),
                        attempt: Some(s.earlier.len() + 1),
                        earlier: s.earlier.iter().filter_map(|id| chats.get(id.as_str())).map(|c| (c.id.clone(), c.display_title())).collect(),
                        turn: s.turn.as_ref().and_then(|t| t.facts),
                        ..thread_row(t, "owned", states[ix], Some((s, ix + 1)))
                    }),
                    Some(_) => {}
                    None => {
                        let routed = targets.next().flatten();
                        let target = s.target.clone().or_else(|| routed.clone());
                        let harness = target.as_ref().map(|t| t.harness.as_str().to_owned());
                        let model = target.and_then(|t| t.model);
                        rows.push(Row {
                            key: format!("step:{}", s.id),
                            kind: "step",
                            chat: None,
                            step: Some(s.id.clone()),
                            number: Some(ix + 1),
                            plan: Some(s.plan),
                            title: s.title.clone(),
                            step_title: None,
                            state: states[ix],
                            harness,
                            model,
                            line: first_line(Some(&s.notes)),
                            role: s.role.clone(),
                            target: s.target.clone(),
                            routed,
                            spec: Some(s.notes.clone()),
                            locked: s.outcome.is_some(),
                            updated: None,
                            background: Vec::new(),
                            attempt: None,
                            earlier: Vec::new(),
                            turn: None,
                            activity: None,
                            note: None,
                            turn_started_at: None,
                            created: None,
                            branch: None,
                            kept: None,
                            archived: false,
                            cut_off: false,
                            reading: false,
                            origin: None,
                            unseen: false,
                            changes: Vec::new(),
                        });
                    }
                }
            }
            rows
        };
        let states = states_of(&plan);
        let unstarted: Vec<&TaskStep> = plan.iter().copied().filter(|s| thread_of(s).is_none()).collect();
        let key = route_preview::preview_key(&unstarted);
        let preview = i.previews.get(lead_id).filter(|(k, _)| *k == key).and_then(|(_, p)| p.as_ref());
        let lead_target = lead.config.as_ref().map(route_preview::target_of);
        let same_agents = lead.plan.as_ref().is_some_and(|p| p.same_agents);
        let mut targets = match same_agents {
            true => vec![lead_target.clone(); unstarted.len()],
            false => route_preview::step_targets(&unstarted, lead_target.as_ref(), preview),
        }
        .into_iter();
        let mut rows = rows_of(&plan, &states, &mut targets);
        let closed: Vec<Closed> = lead
            .plan
            .iter()
            .flat_map(|p| &p.closed)
            .rev()
            .map(|c| {
                let steps: Vec<&TaskStep> = all.iter().copied().filter(|s| s.plan == c.number).collect();
                let states = states_of(&steps);
                let last = steps.iter().map(|s| s.updated_at).max().map(|at| at.min(c.closed_at));
                Closed {
                    number: c.number,
                    overview: c.overview.clone(),
                    written: c.written_at.timestamp(),
                    closed: c.closed_at.timestamp(),
                    ran: last.map(|at| (at - c.written_at).num_seconds()).filter(|secs| *secs > 0),
                    until: c.until.clone(),
                    order: steps.iter().map(|s| s.id.clone()).collect(),
                    rows: rows_of(&steps, &states, &mut std::iter::empty()),
                    states,
                }
            })
            .collect();
        let stepped = threads::stepped(&all);
        let mut own: Vec<&Chat> = children.get(lead_id).into_iter().flatten().copied().filter(|c| !stepped.contains(c.id.as_str())).collect();
        own.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        rows.extend(own.into_iter().map(|c| thread_row(c, "owned", zeron_proto::chat_state(c, indicator(c)), None)));
        for peer in i.peers.get(lead_id).into_iter().flatten().filter_map(|id| chats.get(id.as_str())).filter(|c| !c.archived) {
            rows.push(thread_row(peer, "peer", zeron_proto::chat_state(peer, indicator(peer)), None));
        }
        tell(&mut rows, i.activity);
        for row in rows.iter_mut().filter(|r| r.state == ThreadState::Working) {
            row.turn_started_at = row.chat.as_deref().and_then(i.live).and_then(|s| s.started_at).map(|at| at.timestamp());
        }
        let lead_session = (i.live)(lead_id);
        for row in rows.iter_mut() {
            let Some(c) = row.chat.as_deref().and_then(|id| chats.get(id)) else { continue };
            row.branch = c.live_work_tree().filter(|w| lead.live_work_tree().is_none_or(|own| own.path != w.path)).and_then(|w| w.branch.clone());
            (row.cut_off, row.reading) = threads::standing(c, row.state, indicator(c), lead_session.as_ref(), i.now);
            if let Some(until) = read_until(c, lead_session.as_ref()).filter(|_| row.reading) {
                i.turns(until);
            }
        }
        let mut gone: Vec<Archived> = Vec::new();
        let away = put_away.get(lead_id).map(Vec::as_slice).unwrap_or_default();
        if i.followed.contains(lead_id) {
            gone = away.iter().map(|c| Archived { chat: c.id.clone(), title: c.display_title(), at: c.last_message_at.unwrap_or(c.created_at).timestamp(), created: c.created_at.timestamp(), settled: c.live_settle().is_some_and(|s| s.settled) }).collect();
            gone.sort_by(|a, b| (b.at, &a.chat).cmp(&(a.at, &b.chat)));
            gone.truncate(ARCHIVED_SHOWN);
        }
        let own = yours.get(lead_id).into_iter().flatten().map(|c| Row {
            origin: c.relation().map(|r| (r.origin(), r.goes_with)),
            unseen: zeron_proto::view::has_unseen_activity(c, (i.live)(&c.id).as_ref()),
            ..thread_row(c, "yours", zeron_proto::chat_state(c, indicator(c)), None)
        });
        let mut own: Vec<Row> = own.collect();
        own.sort_by(|a, b| (b.updated, &a.key).cmp(&(a.updated, &b.key)));
        for row in rows.iter_mut().chain(&mut own) {
            let Some(c) = row.chat.as_deref().and_then(|id| chats.get(id)) else { continue };
            let relation = c.relation_in(i.steps).filter(|r| r.from == lead_id);
            row.changes = relation.map(|r| c.changes(r, Some(lead))).unwrap_or_default();
        }
        let listed: Vec<ThreadRow> = rows.iter().chain(&own).map(Row::listed).collect();
        let put_away: Vec<GoneThread> = gone.iter().map(|a| GoneThread { key: a.chat.clone(), title: a.title.clone(), created: a.created }).collect();
        let sections = threads::arrange(&listed, &put_away);
        let roles = route_preview::preview_roles(&unstarted);
        out.insert(
            lead_id.to_owned(),
            Lead {
                has_plan: lead.has_plan(),
                pending: lead.plan_pending,
                overview: lead.plan.as_ref().map(|p| p.overview.clone()).unwrap_or_default(),
                agent: lead_target,
                steps: plan.iter().map(|s| (s.id.clone(), s.title.clone())).collect(),
                states,
                rows,
                yours: own,
                sections,
                unstarted: (!roles.is_empty() && !same_agents).then_some((key, roles)),
                number: lead.plan_number(),
                closed,
                archived_count: away.len(),
                archived: gone,
            },
        );
    }
    out
}

fn row_value(r: &Row) -> Value {
    let opt = |v: &Option<String>| v.as_deref().map_or(Value::Nil, Value::from);
    let mark = crate::sessions::brand_mark(r.harness.as_deref(), r.model.as_deref());
    Value::record([
        ("key", Value::from(r.key.as_str())),
        ("kind", Value::from(r.kind)),
        ("read_only", Value::Bool(r.kind == "peer")),
        ("chat", opt(&r.chat)),
        ("step", opt(&r.step)),
        ("number", r.number.map_or(Value::Nil, |n| Value::from(n as f64))),
        ("plan", r.plan.map_or(Value::Nil, |n| Value::from(n as f64))),
        ("title", Value::from(r.title.as_str())),
        ("step_title", opt(&r.step_title)),
        ("state", Value::from(word(r.state).as_str())),
        ("harness", opt(&r.harness)),
        ("mark", opt(&mark)),
        ("model", opt(&r.model)),
        ("line", opt(&r.line)),
        ("role", opt(&r.role)),
        ("target", r.target.as_ref().map_or(Value::Nil, target_value)),
        ("routed", r.routed.as_ref().map_or(Value::Nil, target_value)),
        ("spec", opt(&r.spec)),
        ("locked", Value::Bool(r.locked)),
        ("updated", r.updated.map_or(Value::Nil, |at| Value::from(at as f64))),
        ("background", strings_value(&r.background)),
        ("attempt", r.attempt.map_or(Value::Nil, |n| Value::from(n as f64))),
        ("activity", r.activity.as_ref().and_then(|a| a.line.as_deref()).map_or(Value::Nil, Value::from)),
        ("activity_at", r.activity.as_ref().map_or(Value::Nil, |a| Value::from(a.at as f64))),
        ("quiet_since", r.activity.as_ref().and_then(|a| a.quiet_since).map_or(Value::Nil, |at| Value::from(at as f64))),
        ("note", r.note.as_ref().map_or(Value::Nil, |(note, _)| Value::from(note.as_str()))),
        ("note_at", r.note.as_ref().map_or(Value::Nil, |(_, at)| Value::from(*at as f64))),
        ("turn_started_at", r.turn_started_at.map_or(Value::Nil, |at| Value::from(at as f64))),
        ("created", r.created.map_or(Value::Nil, |at| Value::from(at as f64))),
        ("branch", opt(&r.branch)),
        ("kept", opt(&r.kept)),
        ("archived", Value::Bool(r.archived)),
        ("cut_off", Value::Bool(r.cut_off)),
        ("reading", Value::Bool(r.reading)),
        ("group", r.listed().section().map_or(Value::Nil, |s| Value::from(group(s)))),
        ("origin", r.origin.map_or(Value::Nil, |(origin, _)| Value::from(origin_word(origin)))),
        ("unseen", Value::Bool(r.unseen)),
        ("changes", strings_value(&r.changes.iter().map(|change| change_word(*change)).collect::<Vec<_>>())),
        ("in_sidebar", Value::Bool(r.origin.is_some_and(|(_, goes_with)| !goes_with))),
        ("turn", r.turn.map_or(Value::Nil, |t| {
            let mut facts = vec![("ms", Value::from(t.ms as f64)), ("tools", Value::from(t.tools as f64)), ("failed", Value::from(t.failed as f64))];
            if t.no_text {
                facts.push(("no_text", Value::Bool(true)));
            }
            Value::record(facts)
        })),
        ("earlier", if r.earlier.is_empty() { Value::Nil } else { Value::List(r.earlier.iter().map(|(id, title)| Value::record([("id", Value::from(id.as_str())), ("title", Value::from(title.as_str()))])).collect()) }),
    ])
}

fn group(section: ThreadSection) -> &'static str {
    match section {
        ThreadSection::WaitingOnYou => "waiting",
        ThreadSection::ReadyForReview => "review",
        ThreadSection::Stopped => "stopped",
        ThreadSection::Working => "working",
        ThreadSection::Planned => "planned",
        ThreadSection::Watching => "watching",
        ThreadSection::Yours => "yours",
    }
}

fn change_word(change: ThreadChange) -> String {
    serde_json::to_value(change).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn origin_word(origin: Origin) -> &'static str {
    match origin {
        Origin::ReadsThisChat => "reads",
        Origin::ForkOfThisChat => "fork",
        Origin::OpenedByTheAgent => "opened",
        Origin::StartedHere => "started",
        Origin::TakenOver => "taken",
    }
}

fn section_value((section, items): &(ThreadSection, Vec<ThreadItem>)) -> Value {
    let items = items.iter().map(|item| {
        Value::record([
            ("key", Value::from(item.key.as_str())),
            ("title", Value::from(item.title.as_str())),
            ("rows", Value::List(item.rows.iter().map(|k| Value::from(k.as_str())).collect())),
            ("gone", Value::List(item.gone.iter().map(|k| Value::from(k.as_str())).collect())),
            ("batch", Value::Bool(item.batch)),
            ("at", item.at.map_or(Value::Nil, |at| Value::from(at as f64))),
        ])
    });
    Value::record([("group", Value::from(group(*section))), ("items", Value::List(items.collect()))])
}

fn strings_value(list: &[String]) -> Value {
    if list.is_empty() {
        return Value::Nil;
    }
    Value::List(list.iter().map(|s| Value::from(s.as_str())).collect())
}

fn target_value(t: &RouteTarget) -> Value {
    let harness = t.harness.as_str();
    Value::record([
        ("harness", Value::from(harness)),
        ("model", t.model.as_deref().map_or(Value::Nil, |m| Value::from(format!("{harness}/{m}").as_str()))),
        ("effort", t.reasoning.and_then(|r| serde_json::to_value(r).ok()).and_then(|r| r.as_str().map(Value::from)).unwrap_or(Value::Nil)),
    ])
}

fn review_of(states: &[ThreadState]) -> usize {
    states.iter().filter(|s| **s == ThreadState::ReadyForReview).count()
}

fn closed_value(c: &Closed) -> Value {
    let progress = zeron_proto::plan_progress(&c.states);
    let opt = |v: Option<String>| v.map_or(Value::Nil, |v| Value::from(v.as_str()));
    Value::record([
        ("number", Value::from(c.number as f64)),
        ("done", Value::from(progress.done as f64)),
        ("total", Value::from(progress.total as f64)),
        ("review", Value::from(review_of(&c.states) as f64)),
        ("overview", opt(Some(c.overview.clone()).filter(|o| !o.is_empty()))),
        ("written", Value::from(c.written as f64)),
        ("closed", Value::from(c.closed as f64)),
        ("ran", c.ran.map_or(Value::Nil, |secs| Value::from(secs as f64))),
        ("until", opt(c.until.clone())),
        ("order", Value::List(c.order.iter().map(|id| Value::from(id.as_str())).collect())),
        ("rows", Value::List(c.rows.iter().map(row_value).collect())),
    ])
}

fn lead_value(lead: &Lead) -> Value {
    let plan = if lead.has_plan || !lead.steps.is_empty() {
        let progress = zeron_proto::plan_progress(&lead.states);
        let review: usize = lead.closed.iter().map(|c| review_of(&c.states)).sum();
        Value::record([
            ("overview", Value::from(lead.overview.as_str())),
            ("pending", Value::Bool(lead.pending)),
            ("agent", lead.agent.as_ref().map_or(Value::Nil, target_value)),
            ("order", Value::List(lead.steps.iter().map(|(id, _)| Value::from(id.as_str())).collect())),
            ("progress", Value::record([("done", Value::from(progress.done as f64)), ("total", Value::from(progress.total as f64))])),
            ("number", Value::from(lead.number as f64)),
            ("review", Value::from(review as f64)),
            ("closed", if lead.closed.is_empty() { Value::Nil } else { Value::List(lead.closed.iter().map(closed_value).collect()) }),
        ])
    } else {
        Value::Nil
    };
    Value::record([
        ("plan", plan),
        ("rows", Value::List(lead.rows.iter().map(row_value).collect())),
        ("yours", Value::List(lead.yours.iter().map(row_value).collect())),
        ("sections", Value::List(lead.sections.iter().map(section_value).collect())),
        ("archived_count", Value::from(lead.archived_count as f64)),
        ("archived", Value::List(lead.archived.iter().map(|a| {
            Value::record([
                ("chat", Value::from(a.chat.as_str())),
                ("title", Value::from(a.title.as_str())),
                ("at", Value::from(a.at as f64)),
                ("settled", Value::from(a.settled)),
                ("created", Value::from(a.created as f64)),
            ])
        }).collect())),
    ])
}

pub(crate) fn indicator(chat: &Chat, session: Option<&Session>, now: chrono::DateTime<chrono::Utc>) -> ChatIndicator {
    zeron_proto::view::task_thread_status(zeron_proto::view::display_status(chat, session, now), session, now)
}

pub(crate) fn changed() {
    THREADS.with(|t| t.recompute());
}

pub(crate) fn steps() -> Vec<TaskStep> {
    THREADS.with(|t| t.steps.borrow().clone())
}

pub(crate) fn waiting_plans() -> Vec<(String, Vec<(String, String)>)> {
    THREADS.with(|t| {
        let mut out: Vec<(String, Vec<(String, String)>)> = t
            .leads
            .borrow()
            .iter()
            .filter(|(_, lead)| lead.pending && !lead.steps.is_empty())
            .map(|(id, lead)| (id.clone(), lead.steps.clone()))
            .collect();
        out.sort();
        out
    })
}

impl Threads {
    fn recompute(self: &Rc<Self>) {
        let (leads, turns_at) = {
            let steps = self.steps.borrow();
            let peers = self.peers.borrow();
            let previews = self.previews.borrow();
            let activity = self.activity.borrow();
            let followed: HashSet<String> = self.followed.borrow().keys().cloned().collect();
            crate::sessions::with_chats(|chats, live, now| {
                self.follow_peers(chats);
                let inputs = Inputs { chats, parsed: &crate::sessions::parsed, live, now, steps: &steps, peers: &peers, followed: &followed, previews: &previews, activity: &activity, turns_at: Cell::new(None) };
                (join(&inputs), inputs.turns_at.get())
            })
        };
        self.look_again(turns_at);
        self.fetch_previews(&leads);
        let moved = *self.leads.borrow() != leads;
        if moved {
            let was = self.leads.replace(leads);
            for (id, lead) in self.leads.borrow().iter().filter(|(id, lead)| was.get(*id) != Some(*lead)) {
                self.write(id, lead);
            }
            self.values.borrow_mut().retain(|id, _| self.leads.borrow().contains_key(id));
            self.publish();
        }
        crate::tasks::publish();
        if moved {
            crate::chat::publish_waiting();
        }
    }

    fn heard_activity(&self, item: &Json) {
        let said = activities(item);
        let mut moved = false;
        for (id, lead) in self.leads.borrow_mut().iter_mut() {
            if tell(&mut lead.rows, &said) {
                self.write(id, lead);
                moved = true;
            }
        }
        *self.activity.borrow_mut() = said;
        if moved {
            self.publish();
        }
    }

    fn write(&self, id: &str, lead: &Lead) {
        let mut values = self.values.borrow_mut();
        let was = values.get(id).cloned().unwrap_or(Value::Nil);
        values.insert(id.to_owned(), lead_value(lead).reconcile(&was));
    }

    fn value(&self) -> Value {
        Value::record(self.values.borrow().iter().map(|(id, lead)| (id.as_str(), lead.clone())))
    }

    fn publish(&self) {
        // Read again for each: a write can call `threads.follow` before the next window has its own.
        for (_, shared) in self.shared.borrow().iter() {
            shared.set(self.value());
        }
    }

    fn look_again(self: &Rc<Self>, at: Option<i64>) {
        let Some(at) = at.filter(|at| self.due.get().is_none_or(|due| *at < due)) else { return };
        self.due.set(Some(at));
        let me = self.clone();
        engine::get().spawn(async move {
            zgx::timer::sleep(std::time::Duration::from_secs((at - crate::sessions::now_seconds()).max(1) as u64)).await;
            if me.due.get() == Some(at) {
                me.due.set(None);
                me.recompute();
            }
        });
    }

    fn fetch_previews(self: &Rc<Self>, leads: &HashMap<String, Lead>) {
        for (id, lead) in leads {
            let Some((key, roles)) = &lead.unstarted else { continue };
            if self.previews.borrow().get(id).is_some_and(|(k, _)| k == key) {
                continue;
            }
            self.previews.borrow_mut().insert(id.clone(), (key.clone(), None));
            let (me, id, key) = (self.clone(), id.clone(), key.clone());
            let params = json!({ "ownerChatId": id, "roles": roles, "steps": true });
            engine::get().spawn(async move {
                let Ok(answer) = engine::get().call("PreviewRoutes", params).await else { return };
                let Ok(preview) = serde_json::from_value::<Preview>(answer) else { return };
                let fresh = me.previews.borrow().get(&id).is_some_and(|(k, _)| *k == key);
                if fresh {
                    me.previews.borrow_mut().insert(id, (key, Some(preview)));
                    me.recompute();
                }
            });
        }
    }

    fn follow_peers(self: &Rc<Self>, chats: &Json) {
        let here = crate::sessions::here();
        let mut followed = self.followed.borrow_mut();
        for (id, read_at) in followed.iter_mut() {
            let chat = chats.as_array().into_iter().flatten().find(|c| c["id"].as_str() == Some(id));
            if !chat.is_some_and(|c| here.is_some() && c["deviceId"].as_str() == here.as_deref() && !c["archived"].as_bool().unwrap_or(false)) {
                continue;
            }
            let said = chat.and_then(|c| c["lastMessageAt"].as_str()).map(str::to_owned);
            if *read_at == said && self.peers.borrow().contains_key(id) {
                continue;
            }
            *read_at = said;
            let (me, id) = (self.clone(), id.clone());
            engine::get().spawn(async move {
                let watching: Vec<String> = match engine::get().call("SetThreadWatches", json!({ "chatId": id })).await {
                    Ok(answer) => answer["watching"].as_array().into_iter().flatten().filter_map(Json::as_str).map(str::to_owned).collect(),
                    Err(_) => Vec::new(),
                };
                if !me.followed.borrow().contains_key(&id) {
                    return;
                }
                let moved = me.peers.borrow().get(&id) != Some(&watching);
                me.peers.borrow_mut().insert(id, watching);
                if moved {
                    me.recompute();
                }
            });
        }
    }

    fn follow(self: &Rc<Self>, chats: Vec<String>) {
        self.followed.borrow_mut().retain(|id, _| chats.contains(id));
        self.peers.borrow_mut().retain(|id, _| chats.contains(id));
        for id in chats {
            self.followed.borrow_mut().entry(id).or_insert(None);
        }
        self.recompute();
    }

    fn heard_steps(self: &Rc<Self>, item: Json) {
        *self.steps.borrow_mut() = item.as_array().into_iter().flatten().filter_map(|s| serde_json::from_value(s.clone()).ok()).collect();
        self.recompute();
    }
}

async fn mutate(params: Json) -> Result<Value, String> {
    engine::get().call("Mutate", params).await.map(|_| Value::Nil)
}

pub(crate) async fn approve(chat: String) -> Result<Value, String> {
    mutate(json!({ "op": "approvePlan", "chatId": chat })).await?;
    crate::tasks::approved(&chat).await;
    Ok(Value::Nil)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.map(Value::list).unwrap_or_default().iter().map(text).filter(|s| !s.is_empty()).collect()
}

fn edit_params(args: &Value) -> Json {
    let mut params = json!({
        "op": "editPlan",
        "chatId": args.field("chat").map(text).unwrap_or_default(),
        "removeStepIds": strings(args.field("remove")),
        "order": strings(args.field("order")),
        "steps": args.field("steps").map(Value::list).unwrap_or_default().iter().map(|s| {
            let mut step = json!({ "title": s.field("title").map(text).unwrap_or_default(), "notes": s.field("spec").map(text).unwrap_or_default() });
            for (key, wire) in [("id", "stepId"), ("role", "role")] {
                if let Some(v) = s.field(key).map(text).filter(|v| !v.is_empty()) {
                    step[wire] = json!(v);
                }
            }
            if s.field("images").is_some() {
                step["images"] = json!(strings(s.field("images")));
            }
            match s.field("target") {
                Some(Value::Bool(false)) => step["target"] = Json::Null,
                Some(t @ Value::Map(_)) => step["target"] = target_params(t),
                _ => {}
            }
            step
        }).collect::<Vec<_>>(),
    });
    if let Some(overview) = args.field("overview") {
        params["overview"] = json!(text(overview));
    }
    if args.field("overview_images").is_some() {
        params["overviewImages"] = json!(strings(args.field("overview_images")));
    }
    params
}

fn target_params(t: &Value) -> Json {
    let field = |key: &str| t.field(key).map(text).filter(|v| !v.is_empty());
    let mut harness = field("harness");
    let mut model = field("model");
    if let Some((h, m)) = model.clone().as_deref().and_then(|v| v.split_once('/')) {
        harness = Some(h.to_owned());
        model = Some(m.to_owned());
    }
    let mut target = json!({ "harness": harness });
    if let Some(model) = model {
        target["model"] = json!(model);
    }
    if let Some(effort) = field("effort") {
        target["reasoning"] = json!(effort);
    }
    target
}

fn mark_params(args: &Value) -> Result<Json, String> {
    let outcome = match args.field("state").map(text).as_deref() {
        Some("done") => json!("done"),
        Some("skipped") => json!("skipped"),
        Some("open") => Json::Null,
        _ => return Err("state must be done, skipped or open".to_string()),
    };
    Ok(json!({ "op": "updateTaskStep", "stepId": args.field("step").map(text).unwrap_or_default(), "patch": { "outcome": outcome } }))
}

pub fn install(cx: &mut WindowContext, host: &ScriptHost) {
    let t = THREADS.with(Rc::clone);
    let window = t.next_window.get();
    t.next_window.set(window + 1);
    t.shared.borrow_mut().push((window, host.shared("chat.threads", t.value())));
    let me = Rc::downgrade(&t);
    cx.on_closed(move || {
        if let Some(t) = me.upgrade() {
            t.shared.borrow_mut().retain(|(w, _)| *w != window);
        }
    });
    if !t.watching.replace(true) {
        let weak = Rc::downgrade(&t);
        engine::get().on_connect(move |rpc| {
            let Some(t) = weak.upgrade() else { return };
            t.previews.borrow_mut().clear();
            t.followed.borrow_mut().values_mut().for_each(|at| *at = None);
            let heard = Rc::downgrade(&t);
            *t.steps_watch.borrow_mut() = Some(rpc.watch("WatchTaskSteps", json!({}), move |item| {
                if let Some(t) = heard.upgrade() {
                    t.heard_steps(item);
                }
            }));
            let heard = Rc::downgrade(&t);
            *t.activity_watch.borrow_mut() = Some(rpc.watch("WatchThreadActivity", json!({}), move |item| {
                if let Some(t) = heard.upgrade() {
                    t.heard_activity(&item);
                }
            }));
        });
    }
    let f = t.clone();
    host.action("threads.follow", move |args| f.follow(strings(args.field("chats"))));
    host.async_action("threads.approve", |args| { let allowed = crate::plugins::preview::refuse("threads.approve"); async move {
        allowed?;
        approve(args.field("chat").map(text).unwrap_or_default()).await
    } });
    host.async_action("threads.edit", |args| { let allowed = crate::plugins::preview::refuse("threads.edit"); async move {
        allowed?;
        mutate(edit_params(&args)).await
    } });
    host.async_action("threads.mark", |args| { let allowed = crate::plugins::preview::refuse("threads.mark"); async move {
        allowed?;
        mutate(mark_params(&args)?).await
    } });
    host.async_action("threads.change", |args| { let allowed = crate::plugins::preview::refuse("threads.change"); async move {
        allowed?;
        let word = |key: &str| args.field(key).map(text).unwrap_or_default();
        mutate(json!({ "op": "changeThread", "chatId": word("chat"), "change": word("change") })).await
    } });
    host.async_action("threads.retry", |args| { let allowed = crate::plugins::preview::refuse("threads.retry"); async move {
        allowed?;
        mutate(json!({ "op": "retryStep", "stepId": args.field("step").map(text).unwrap_or_default() })).await
    } });
    host.async_action("threads.carry", |args| { let allowed = crate::plugins::preview::refuse("threads.carry"); async move {
        allowed?;
        mutate(json!({ "op": "carryStep", "stepId": args.field("step").map(text).unwrap_or_default() })).await
    } });
}

#[cfg(test)]
pub(crate) fn join_for_tests(chats: Json, steps: Vec<TaskStep>) {
    THREADS.with(|t| {
        let leads = join(&Inputs {
            chats: &chats,
            parsed: &tests::parse,
            live: &|_| None,
            now: chrono::Utc::now(),
            steps: &steps,
            peers: &HashMap::new(),
            followed: &HashSet::new(),
            previews: &HashMap::new(),
            activity: &HashMap::new(),
            turns_at: Cell::new(None),
        });
        *t.leads.borrow_mut() = leads;
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(super) fn parse(_: &str, chat: &Json) -> Option<Rc<Chat>> {
        serde_json::from_value(chat.clone()).ok().map(Rc::new)
    }

    pub(crate) fn joins() -> usize {
        JOINS.with(Cell::get)
    }

    pub(crate) fn hear_activity(item: &Json) {
        THREADS.with(|t| t.heard_activity(item));
    }

    pub(crate) fn published() -> Value {
        THREADS.with(|t| t.value())
    }

    pub(crate) fn stand_as_joined_anew() {
        THREADS.with(|t| {
            let (kept, said) = (t.leads.take(), t.value());
            t.values.borrow_mut().clear();
            t.recompute();
            assert!(kept == *t.leads.borrow(), "the kept rows are not what a join gives");
            assert!(said == t.value(), "what was published is not what the rows say");
        });
    }

    pub(crate) fn looks_again_at() -> Option<i64> {
        THREADS.with(|t| t.due.get())
    }

    pub(crate) fn look() {
        THREADS.with(|t| t.recompute());
    }

    pub(crate) fn follow_plan(steps: Vec<TaskStep>) {
        THREADS.with(|t| {
            *t.steps.borrow_mut() = steps;
            t.recompute();
        });
    }

    pub(crate) fn watch_peers(lead: &str, peers: &[&str]) {
        THREADS.with(|t| {
            t.peers.borrow_mut().insert(lead.to_owned(), peers.iter().map(|p| (*p).to_owned()).collect());
            t.recompute();
        });
    }

    pub(crate) fn row(lead: &str, chat: &str) -> Value {
        THREADS.with(|t| t.leads.borrow()[lead].rows.iter().find(|r| r.chat.as_deref() == Some(chat)).map(row_value).unwrap())
    }

    pub(crate) fn chat(id: &str, extra: Json) -> Json {
        let mut c = json!({
            "id": id, "deviceId": "mac", "archived": false, "createdAt": "2026-11-14T10:00:00Z",
            "config": { "harness": "claude-code", "model": "claude-opus-5-5", "sandbox": "workspace-write" },
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            c[k] = v.clone();
        }
        c
    }

    pub(crate) fn owned(id: &str, lead: &str, status: &str) -> Json {
        chat(id, json!({
            "title": id,
            "lastMessagePreview": format!("{id} says\nmore"),
            "delegation": { "delegatedByChatId": lead, "depth": 1, "anchor": "m1", "wake": "always", "status": status, "startedAt": "2026-11-14T10:00:00Z" },
        }))
    }

    pub(crate) const TITLES: [&str; 5] = ["Add CSV export", "Add rate limiting", "Fix the flaky test", "Upgrade the date library", "Write the release notes"];

    pub(crate) fn plan(lead: &str, threads: &[Option<&str>]) -> Vec<TaskStep> {
        TITLES
            .iter()
            .enumerate()
            .map(|(i, title)| {
                serde_json::from_value(json!({
                    "id": format!("s{}", i + 1), "ownerChatId": lead, "title": title, "notes": format!("spec of {title}"),
                    "orderKey": format!("a{}", i + 1), "chatId": threads.get(i).copied().flatten(),
                }))
                .unwrap()
            })
            .rev()
            .collect()
    }

    fn inputs<'a>(chats: &'a Json, steps: &'a [TaskStep], peers: &'a HashMap<String, Vec<String>>, previews: &'a HashMap<String, (String, Option<Preview>)>, live: &'a dyn Fn(&str) -> Option<Session>, activity: &'a HashMap<String, Activity>) -> Inputs<'a> {
        static NONE: std::sync::LazyLock<HashSet<String>> = std::sync::LazyLock::new(HashSet::new);
        Inputs { chats, parsed: &parse, live, now: chrono::Utc::now(), steps, peers, followed: &NONE, previews, activity, turns_at: Cell::new(None) }
    }

    fn joined(chats: Json, steps: &[TaskStep], peers: HashMap<String, Vec<String>>, live: &dyn Fn(&str) -> Option<Session>) -> HashMap<String, Lead> {
        join(&inputs(&chats, steps, &peers, &HashMap::new(), live, &HashMap::new()))
    }

    fn summary(lead: &Lead) -> Vec<(&'static str, Option<usize>, String, ThreadState)> {
        lead.rows.iter().map(|r| (r.kind, r.number, r.title.clone(), r.state)).collect()
    }

    #[test]
    fn a_planning_chat_publishes_its_plan_and_its_steps_in_order_then_four_run_once_approved() {
        let pending = json!([chat("lead", json!({ "title": "Storefront", "plan": { "overview": "Four changes" }, "planPending": true }))]);
        let leads = joined(pending.clone(), &plan("lead", &[]), HashMap::new(), &|_| None);
        let lead = &leads["lead"];
        assert_eq!(summary(lead), TITLES.iter().enumerate().map(|(i, t)| ("step", Some(i + 1), t.to_string(), ThreadState::Planned)).collect::<Vec<_>>());
        assert_eq!(lead.rows[0].spec.as_deref(), Some("spec of Add CSV export"));
        assert_eq!(lead.rows[0].line.as_deref(), Some("spec of Add CSV export"));
        assert_eq!(lead.rows[0].harness.as_deref(), Some("claude-code"), "a step with no role runs on its lead's agent");
        let value = lead_value(lead);
        let plan_of = value.field("plan").unwrap();
        assert_eq!(plan_of.field("overview").map(text).as_deref(), Some("Four changes"));
        assert_eq!(plan_of.field("pending"), Some(&Value::Bool(true)));
        assert_eq!(plan_of.field("order").unwrap().list().iter().map(text).collect::<Vec<_>>(), ["s1", "s2", "s3", "s4", "s5"]);
        assert_eq!(plan_of.field("progress").unwrap().field("total").and_then(Value::as_f64), Some(5.));
        join_for_tests(pending, plan("lead", &[]));
        assert_eq!(waiting_plans(), [("lead".to_string(), TITLES.iter().enumerate().map(|(i, t)| (format!("s{}", i + 1), t.to_string())).collect::<Vec<_>>())]);

        let mut running = vec![chat("lead", json!({ "title": "Storefront", "plan": { "overview": "Four changes" } }))];
        running.extend(["k1", "k2", "k3", "k4"].map(|k| owned(k, "lead", "running")));
        let working = |id: &str| (id == "k2").then(|| serde_json::from_value(json!({ "chatId": id, "deviceId": "mac", "status": "working", "updatedAt": chrono::Utc::now() })).unwrap());
        let steps = plan("lead", &[Some("k1"), Some("k2"), Some("k3"), Some("k4")]);
        let leads = joined(Json::Array(running.clone()), &steps, HashMap::new(), &working);
        let lead = &leads["lead"];
        assert_eq!(
            summary(lead),
            [
                ("owned", Some(1), "k1".to_string(), ThreadState::Working),
                ("owned", Some(2), "k2".to_string(), ThreadState::Working),
                ("owned", Some(3), "k3".to_string(), ThreadState::Working),
                ("owned", Some(4), "k4".to_string(), ThreadState::Working),
                ("step", Some(5), TITLES[4].to_string(), ThreadState::Planned),
            ]
        );
        assert_eq!(lead.rows[1].chat.as_deref(), Some("k2"));
        assert_eq!(lead.rows[1].step.as_deref(), Some("s2"));
        assert_eq!(lead.rows[1].line.as_deref(), Some("k2 says"));
        assert!(lead.rows[1].locked && !lead.rows[4].locked);
        join_for_tests(Json::Array(running), steps);
        assert!(waiting_plans().is_empty(), "an approved plan waits on no one");
    }

    #[test]
    fn a_thread_that_ran_two_steps_shows_the_open_one_and_an_unbound_owned_thread_has_its_own_row() {
        let mut chats = vec![chat("lead", json!({ "plan": {} }))];
        chats.push(owned("k1", "lead", "running"));
        chats.push(owned("free", "lead", "completed"));
        let mut settled = owned("done", "lead", "completed");
        settled["lastMessageAt"] = json!("2026-11-14T10:05:00Z");
        settled["settle"] = json!({ "settled": true, "at": "2026-11-14T10:06:00Z" });
        chats.push(settled);
        let mut steps = plan("lead", &[Some("k1"), None, Some("k1")]);
        steps.iter_mut().find(|s| s.id == "s1").unwrap().outcome = Some(zeron_proto::StepOutcome::Done);
        let leads = joined(Json::Array(chats), &steps, HashMap::new(), &|_| None);
        let rows = summary(&leads["lead"]);
        assert_eq!(rows[0], ("step", Some(2), TITLES[1].to_string(), ThreadState::Planned), "step 1 is done on k1, which now runs step 3");
        assert_eq!(rows[1], ("owned", Some(3), "k1".to_string(), ThreadState::Working));
        assert_eq!(&rows[4..], [("owned", None, "done".to_string(), ThreadState::Done), ("owned", None, "free".to_string(), ThreadState::ReadyForReview)]);
        assert_eq!(leads["lead"].states[0], ThreadState::Done);
    }

    #[test]
    fn a_rerun_step_numbers_its_attempt_and_its_earlier_thread_is_no_row_of_its_own() {
        let mut chats = vec![chat("lead", json!({ "plan": {} }))];
        chats.push(owned("try1", "lead", "completed"));
        chats.push(owned("try2", "lead", "running"));
        let mut steps = plan("lead", &[Some("try2")]);
        let rerun = steps.iter_mut().find(|s| s.id == "s1").unwrap();
        rerun.earlier = vec!["try1".into()];
        rerun.turn = serde_json::from_value(json!({ "ended": "completed", "facts": { "ms": 419000, "tools": 2, "failed": 0 } })).unwrap();
        let idle_with_battery = |id: &str| {
            (id == "try2").then(|| {
                serde_json::from_value(json!({
                    "chatId": id, "deviceId": "mac", "status": "idle", "updatedAt": chrono::Utc::now(),
                    "backgroundTasks": [{ "id": "bg", "command": "node battery.js", "description": "Run the battery" }],
                }))
                .unwrap()
            })
        };
        let leads = joined(Json::Array(chats), &steps, HashMap::new(), &idle_with_battery);
        let lead = &leads["lead"];
        assert!(lead.rows.iter().all(|r| r.chat.as_deref() != Some("try1")), "{:?}", summary(lead));
        let row = row_value(&lead.rows[0]);
        assert_eq!(row.field("chat").map(text).as_deref(), Some("try2"));
        assert_eq!(row.field("state").map(text).as_deref(), Some("working"));
        assert_eq!(row.field("attempt").and_then(Value::as_f64), Some(2.));
        let earlier = row.field("earlier").unwrap().list();
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].field("id").map(text).as_deref(), Some("try1"));
        assert_eq!(earlier[0].field("title").map(text).as_deref(), Some("try1"));
        assert_eq!(row.field("background").unwrap().list().iter().map(text).collect::<Vec<_>>(), ["Run the battery"]);
        let turn = row.field("turn").unwrap();
        assert_eq!([turn.field("ms"), turn.field("tools"), turn.field("failed")].map(|v| v.and_then(Value::as_f64)), [Some(419000.), Some(2.), Some(0.)]);
        assert_eq!(turn.field("no_text"), None);
    }

    #[test]
    fn a_working_row_says_what_its_thread_did_last_and_since_when_it_is_quiet() {
        let chats = json!([chat("lead", json!({ "plan": {} })), owned("k1", "lead", "running"), owned("k2", "lead", "completed")]);
        let steps = plan("lead", &[Some("k1"), Some("k2")]);
        let item = json!({ "threads": {
            "k1": { "activity": "Run npm test", "activityAt": 1_800_000_000, "quietSince": 1_800_000_000 },
            "k2": { "activity": "Done.", "activityAt": 1_800_000_100 },
        } });
        let activity = activities(&item);
        let turn = |id: &str| (id == "k1").then(|| serde_json::from_value(json!({ "chatId": id, "deviceId": "mac", "status": "working", "startedAt": "2027-01-15T08:00:00Z", "updatedAt": chrono::Utc::now() })).unwrap());
        let leads = join(&inputs(&chats, &steps, &HashMap::new(), &HashMap::new(), &turn, &activity));
        let rows: Vec<Value> = leads["lead"].rows.iter().map(row_value).collect();
        let working = rows.iter().find(|r| r.field("chat").map(text).as_deref() == Some("k1")).unwrap();
        assert_eq!(working.field("activity").map(text).as_deref(), Some("Run npm test"));
        assert_eq!(working.field("activity_at").and_then(Value::as_f64), Some(1_800_000_000.));
        assert_eq!(working.field("quiet_since").and_then(Value::as_f64), Some(1_800_000_000.));
        assert_eq!(working.field("turn_started_at").and_then(Value::as_f64), Some(1_800_000_000.), "its turn's start, in seconds");
        let review = rows.iter().find(|r| r.field("chat").map(text).as_deref() == Some("k2")).unwrap();
        assert_eq!(review.field("state").map(text).as_deref(), Some("readyForReview"));
        assert_eq!(review.field("activity"), Some(&Value::Nil), "only a working row says what it does");
        assert_eq!(review.field("turn_started_at"), Some(&Value::Nil));
    }

    #[test]
    fn a_closed_plan_leaves_the_groups_and_its_review_step_counts_only_in_its_history() {
        let closed = json!({ "number": 1, "overview": "Grade them", "writtenAt": "2026-11-14T10:00:00Z", "closedAt": "2026-11-14T12:00:00Z", "until": "m2" });
        let chats = json!([chat("lead", json!({ "plan": { "overview": "Then the bench", "closed": [closed] } })), owned("k1", "lead", "completed"), owned("k2", "lead", "completed")]);
        let mut steps = plan("lead", &[Some("k1"), Some("k2")]);
        for s in steps.iter_mut() {
            s.plan = if ["s1", "s2", "s3"].contains(&s.id.as_str()) { 1 } else { 2 };
            s.updated_at = "2026-11-14T11:30:00Z".parse().unwrap();
        }
        steps.iter_mut().find(|s| s.id == "s2").unwrap().outcome = Some(zeron_proto::StepOutcome::Done);
        let leads = joined(chats, &steps, HashMap::new(), &|_| None);
        let lead = &leads["lead"];
        assert_eq!(summary(lead), (3..5).map(|i| ("step", Some(i - 2), TITLES[i].to_string(), ThreadState::Planned)).collect::<Vec<_>>(), "the current plan numbers from 1, and the closed plan's steps have no row in the groups");
        let value = lead_value(lead);
        let plan_of = value.field("plan").unwrap();
        let num = |v: &Value, k: &str| v.field(k).and_then(Value::as_f64);
        assert_eq!(num(plan_of, "number"), Some(2.));
        assert_eq!([num(plan_of.field("progress").unwrap(), "done"), num(plan_of.field("progress").unwrap(), "total")], [Some(0.), Some(2.)], "the closed plan's steps are not in the current progress");
        assert_eq!(num(plan_of, "review"), Some(1.), "a step the closed plan never ran is not to review");
        assert_eq!(plan_of.field("order").unwrap().list().iter().map(text).collect::<Vec<_>>(), ["s4", "s5"]);
        let closed = plan_of.field("closed").unwrap().list();
        assert_eq!(closed.len(), 1);
        let old = &closed[0];
        assert_eq!([num(old, "number"), num(old, "done"), num(old, "total"), num(old, "review"), num(old, "ran")], [Some(1.), Some(1.), Some(3.), Some(1.), Some(5400.)]);
        assert_eq!([old.field("overview").map(text), old.field("until").map(text)], [Some("Grade them".into()), Some("m2".into())]);
        let rows = old.field("rows").unwrap().list();
        let row = |r: &Value| (r.field("chat").filter(|c| **c != Value::Nil).map(text), num(r, "number"), num(r, "plan"), r.field("state").map(text));
        assert_eq!(
            rows.iter().map(row).collect::<Vec<_>>(),
            [(Some("k1".into()), Some(1.), Some(1.), Some("readyForReview".into())), (Some("k2".into()), Some(2.), Some(1.), Some("done".into())), (None, Some(3.), Some(1.), Some("planned".into()))]
        );
    }

    #[test]
    fn a_watched_peer_comes_as_a_read_only_row() {
        let chats = json!([chat("lead", json!({})), chat("peer", json!({ "title": "Their thread", "createdByChatId": "elsewhere" })), owned("k1", "lead", "running")]);
        let peers = HashMap::from([("lead".to_string(), vec!["peer".to_string(), "gone".to_string()])]);
        let leads = joined(chats, &[], peers, &|_| None);
        let lead = &leads["lead"];
        assert_eq!(summary(lead), [("owned", None, "k1".to_string(), ThreadState::Working), ("peer", None, "Their thread".to_string(), ThreadState::ReadyForReview)]);
        let read_only: Vec<bool> = lead.rows.iter().map(|r| row_value(r).field("read_only") == Some(&Value::Bool(true))).collect();
        assert_eq!(read_only, [false, true]);
        assert!(lead_value(lead).field("plan") == Some(&Value::Nil), "no plan, no plan bar");
        assert_eq!(row_value(&lead.rows[1]).field("state").map(text).as_deref(), Some("readyForReview"));
    }

    #[test]
    fn an_unstarted_step_shows_the_agent_it_will_run_on() {
        let mut steps = plan("lead", &[]);
        steps.iter_mut().for_each(|s| s.role = Some("validator".into()));
        let preview: Preview = serde_json::from_value(json!({ "rows": [{ "role": "validator", "source": "routed", "target": { "harness": "codex", "model": "gpt-6.1-terra" } }] })).unwrap();
        let key = route_preview::preview_key(&route_preview::plan_steps("lead", &steps));
        let previews = HashMap::from([("lead".to_string(), (key, Some(preview)))]);
        let at = |plan: Json| {
            let chats = json!([chat("lead", json!({ "plan": plan }))]);
            let leads = join(&inputs(&chats, &steps, &HashMap::new(), &previews, &|_| None, &HashMap::new()));
            let row = &leads["lead"].rows[0];
            (row.harness.clone(), row.model.clone(), leads["lead"].unstarted.is_some())
        };
        assert_eq!(at(json!({})), (Some("codex".into()), Some("gpt-6.1-terra".into()), true), "its role's route");
        assert_eq!(at(json!({ "sameAgents": true })), (Some("claude-code".into()), Some("claude-opus-5-5".into()), false), "the lead's own agent, no route asked for");
    }

    #[test]
    fn the_plan_writes_are_the_engines_ops() {
        let args = Value::from_json(r#"{"chat":"lead","overview":"New","steps":[{"id":"s2","title":"Renamed","spec":"why","role":"design"},{"title":"Added"}],"remove":["s4"],"order":["s2","s1"]}"#).unwrap();
        assert_eq!(
            edit_params(&args),
            json!({ "op": "editPlan", "chatId": "lead", "overview": "New", "removeStepIds": ["s4"], "order": ["s2", "s1"],
                "steps": [{ "stepId": "s2", "title": "Renamed", "notes": "why", "role": "design" }, { "title": "Added", "notes": "" }] })
        );
        let mark = |state: &str| mark_params(&Value::from_json(&format!(r#"{{"step":"s1","state":"{state}"}}"#)).unwrap());
        assert_eq!(mark("done").unwrap()["patch"], json!({ "outcome": "done" }));
        assert_eq!(mark("open").unwrap()["patch"], json!({ "outcome": null }));
        assert!(mark("later").is_err());
    }
}
