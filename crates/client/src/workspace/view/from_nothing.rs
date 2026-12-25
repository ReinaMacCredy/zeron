//! The list kept from rebuild to rebuild against one derived from nothing, over random changes: a row that
//! stands too long shows at no line of the code.

use super::*;
use crate::workspace::{Ask, WorkspaceChange, WorkspaceStore};
use chrono::Duration;
use serde_json::json;
use zeron_doc::{RegistryDoc, RegistryRow, apply_op};
use zeron_proto::{SidebarPinChange, SidebarSectionChange};

const HOSTS: [&str; 3] = ["mac", "mini", "cloud-s1"];
const SECOND: i64 = 1_000;
const HOUR: i64 = 3_600 * SECOND;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 8) % sides
    }

    fn one_in(&mut self, sides: u64) -> bool {
        self.roll(sides) == 0
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len() as u64) as usize]
    }

    fn chat(&mut self) -> String {
        format!("c{:02}", self.roll(14))
    }

    /// A chat runs on one host, but for a stray.
    fn host_of(&mut self, chat: &str) -> &'static str {
        if self.one_in(8) {
            return self.of(&HOSTS);
        }
        HOSTS[usize::from(chat.as_bytes()[2]) % HOSTS.len()]
    }

    fn some_chat(&mut self, sides: u64) -> Option<String> {
        self.one_in(sides).then(|| self.chat())
    }

    /// How long ago something was, often beside a moment a row turns on.
    fn age(&mut self) -> Duration {
        let edge = self.of(&[
            0,
            45 * SECOND,
            60 * SECOND,
            HOUR,
            24 * HOUR,
            72 * HOUR,
            200 * HOUR,
        ]);
        let half = Duration::microseconds(500 * self.roll(2) as i64);
        (Duration::milliseconds(edge + self.roll(5) as i64 - 2) + half).max(Duration::zero())
    }
}

fn chat(dice: &mut Dice, now: DateTime<Utc>) -> Chat {
    let (id, lead) = (dice.chat(), dice.chat());
    let last = (!dice.one_in(5)).then(|| now - dice.age());
    let at = now - dice.age();
    serde_json::from_value(json!({
        "id": id, "deviceId": dice.host_of(&id), "archived": dice.one_in(5),
        "title": dice.of(&[None, Some("One"), Some("Two"), Some(" ")]), "lastMessagePreview": "a\nb",
        "spaceId": dice.of(&[None, Some("s0"), Some("s1"), Some("s2"), Some("gone")]),
        "sourceContext": (!dice.one_in(3)).then(|| json!({
            "checkoutId": dice.of(&["k0", "k1", ""]), "repoRoot": "/r", "cwd": "/r", "branch": dice.of(&["a", "b"]), "observedAt": now,
        })),
        "config": (!dice.one_in(6)).then(|| json!({
            "harness": dice.of(&["codex", "claude-code"]), "model": dice.of(&["gpt-5", "x-1"]), "reasoning": null, "sandbox": "workspace-write",
        })),
        "lastMessageAt": last, "createdAt": at - Duration::hours(1), "lastSeenAt": dice.one_in(2).then_some(at),
        "createdByChatId": dice.one_in(2).then_some(&lead), "childKind": dice.of(&[None, None, Some("subagent"), Some("subagent"), Some("side")]),
        "sidechatSourceChatId": dice.some_chat(6), "forkedFromChatId": dice.some_chat(8),
        "settle": dice.one_in(4).then(|| json!({ "settled": dice.one_in(2), "at": at })), "unsettledAt": dice.one_in(5).then_some(at),
        "moved": dice.one_in(5).then(|| json!({
            "state": dice.of(&["pending", "moving", "moved", "failed"]), "deviceId": "mini", "device": "Mini", "chatId": dice.chat(),
        })),
    }))
    .unwrap()
}

fn session(dice: &mut Dice, now: DateTime<Utc>) -> Session {
    let id = dice.chat();
    let beat = if dice.one_in(4) {
        dice.age()
    } else {
        Duration::zero()
    };
    serde_json::from_value(json!({
        "chatId": id, "deviceId": dice.host_of(&id), "status": dice.of(&["idle", "working", "working", "awaitingInput", "awaitingInput", "errored"]),
        "startedAt": now - dice.age(), "updatedAt": now - beat, "heldBySubagents": dice.one_in(4), "compacting": dice.one_in(6),
        "runningSubagents": dice.roll(3), "blockedOnWait": dice.one_in(6),
        "waiting": dice.one_in(3).then(|| json!({ "since": now, "on": [{
            "id": "w", "kind": dice.of(&["agent", "process", "subagentChat"]), "label": "L", "deviceId": dice.of(&HOSTS), "harness": "codex",
        }]})),
        "backgroundTasks": if dice.one_in(3) { json!([{ "id": "b", "command": "sleep", "startedAt": now }]) } else { json!([]) },
    }))
    .unwrap()
}

/// One change to the registry, as either device may write it. What it refuses is no change.
fn write(doc: &mut RegistryDoc, dice: &mut Dice, now: DateTime<Utc>) {
    let (id, other, group) = (
        dice.chat(),
        dice.some_chat(2),
        dice.of(&["g0", "opened:c03"]).to_owned(),
    );
    let space = dice.of(&["s0", "s1", "s2"]);
    let task = dice.of(&["t0", "t1", "t2", "t3"]);
    let section = |change| SidebarPinChange::Section { change };
    let pin = match dice.roll(34) {
        0..=4 => return doc.upsert_chat(&chat(dice, now)).unwrap(),
        5..=9 | 29..=33 => return doc.upsert_session(&session(dice, now)).unwrap(),
        10 => {
            let beats: Vec<Session> = doc
                .read_sessions()
                .unwrap()
                .into_iter()
                .map(|s| Session {
                    updated_at: now,
                    ..s
                })
                .collect();
            return doc.touch_sessions(&beats[..beats.len().min(3)]).unwrap();
        }
        11 => return drop(doc.set_chat_last_message(&id, "said", now, 3)),
        12 => return drop(doc.set_chat_seen(&id, now)),
        13 => return drop(doc.rename_chat(&id, dice.of(&["One", "Three"]))),
        14 => return drop(doc.set_chat_archived(&id, dice.one_in(2))),
        15 => return drop(doc.set_chat_sleep(&id, dice.one_in(2).then(|| now + dice.age()), now)),
        16 => return drop(doc.delete_chat(&id)),
        17 => {
            let device = json!({ "id": dice.of(&HOSTS), "name": dice.of(&["Studio", "Desk", ""]), "platform": "macos", "lastSeenAt": now });
            return doc
                .upsert_device(&serde_json::from_value(device).unwrap())
                .unwrap();
        }
        18 => {
            let project = json!({ "id": space, "deviceId": dice.of(&HOSTS), "path": format!("/{space}"), "gitDetected": true,
                "repositoryId": dice.of(&[None, Some("commit:1")]), "createdAt": now - dice.age() });
            return doc
                .upsert_space(&serde_json::from_value(project).unwrap())
                .unwrap();
        }
        19 if dice.one_in(3) => return drop(doc.delete_space(space)),
        19 => return drop(doc.rename_space(space, dice.of(&[None, Some("Site"), Some("App")]))),
        20 | 26 => {
            let new = json!({ "id": task, "spaceId": space, "title": "T", "notes": "", "chatId": (!dice.one_in(4)).then_some(&id), "orderKey": "", "createdAt": now, "updatedAt": now });
            let _ = doc.create_task(&serde_json::from_value(new).unwrap());
            return;
        }
        21 if dice.one_in(6) => return drop(doc.delete_task(task, now)),
        21 => section(SidebarSectionChange::Create {
            id: group,
            name: "Group".into(),
        }),
        22 | 27 => section(SidebarSectionChange::Assign {
            session_id: id,
            section_id: (!dice.one_in(4)).then_some(group),
            after: other,
            before: None,
        }),
        23 => section(match dice.roll(4) {
            0 => SidebarSectionChange::Rename {
                id: group,
                name: "Named".into(),
            },
            1 => SidebarSectionChange::Collapse {
                id: group,
                collapsed: dice.one_in(2),
            },
            2 => SidebarSectionChange::Pin {
                id: group,
                pinned: dice.one_in(2),
            },
            _ => SidebarSectionChange::Delete { id: group },
        }),
        24 | 28 => SidebarPinChange::Pin {
            session_id: id,
            after: other,
            before: None,
        },
        _ => SidebarPinChange::Unpin { session_id: id },
    };
    let _ = doc.change_sidebar_pin(&pin);
}

/// A list as an app draws it: what heads it, and its rows by id.
type Said = Vec<(String, Vec<String>)>;

fn lists(of: &WorkspaceSnapshot) -> [(Said, Vec<&Arc<SessionRow>>); 11] {
    fn said<'a>(
        all: impl Iterator<Item = (String, &'a Vec<Arc<SessionRow>>)>,
    ) -> (Said, Vec<&'a Arc<SessionRow>>) {
        let all: Vec<_> = all.collect();
        let ids = |rows: &[Arc<SessionRow>]| rows.iter().map(|row| row.id.clone()).collect();
        (
            all.iter()
                .map(|(head, rows)| (head.clone(), ids(rows)))
                .collect(),
            all.iter().flat_map(|(_, rows)| *rows).collect(),
        )
    }
    let one = |rows| said(std::iter::once((String::new(), rows)));
    let head = |head: String| (vec![(head, vec![])], vec![]);
    let FrontPage {
        pinned,
        sections,
        recent,
        groups,
        settled,
        nested,
    } = &of.front;
    let nested: BTreeMap<_, _> = nested.iter().collect();
    let mut projects = of.projects.clone();
    projects
        .iter_mut()
        .for_each(|project| project.sessions.clear());
    [
        one(pinned),
        said(
            sections
                .iter()
                .map(|s| (format!("{} {} {}", s.id, s.name, s.collapsed), &s.sessions)),
        ),
        one(recent),
        said(
            groups
                .iter()
                .map(|g| (format!("{} {}", g.id, g.name), &g.sessions)),
        ),
        one(settled),
        said(nested.into_iter().map(|(lead, rows)| (lead.clone(), rows))),
        one(&of.archived),
        head(format!("{projects:?}")),
        head(format!("{:?}", of.devices)),
        head(format!("{:?}", of.tasks)),
        head(format!("{:?}", of.today)),
    ]
}

/// The list an app keeps, from nothing but what `since` hands it.
struct AppCopy {
    revision: u64,
    rows: HashMap<String, Arc<SessionRow>>,
    lists: [Said; 11],
}

impl Default for AppCopy {
    fn default() -> Self {
        let empty = WorkspaceSnapshot::default();
        Self {
            revision: 0,
            rows: HashMap::new(),
            lists: lists(&empty).map(|(said, _)| said),
        }
    }
}

impl AppCopy {
    fn apply(&mut self, change: &WorkspaceChange) {
        if change.since == 0 {
            *self = Self::default();
        }
        assert_eq!(change.since, self.revision);
        self.revision = change.now.revision;
        self.rows
            .extend(change.rows.iter().map(|row| (row.id.clone(), row.clone())));
        for id in &change.gone {
            assert!(self.rows.remove(id).is_some(), "{id} was not there");
        }
        let m = change.moved;
        let moved = [
            m.pinned, m.sections, m.recent, m.groups, m.settled, m.nested, m.archived, m.projects,
            m.devices, m.tasks, m.today,
        ];
        for ((said, (now, _)), moved) in self.lists.iter_mut().zip(lists(&change.now)).zip(moved) {
            assert!(
                change.since == 0 || !moved || *said != now,
                "handed over for nothing"
            );
            if moved {
                *said = now;
            }
        }
    }

    fn check(&self, now: &WorkspaceSnapshot, at: &str) {
        let shown = lists(now);
        for (i, (said, rows)) in shown.iter().enumerate() {
            assert_eq!(self.lists[i], *said, "{at}: list {i}");
            for row in rows {
                assert_eq!(self.rows.get(&row.id), Some(*row), "{at}");
            }
        }
        let ids: HashSet<&str> = shown
            .iter()
            .flat_map(|(_, rows)| rows)
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(self.rows.len(), ids.len(), "{at}: a row no list holds");
        let again = &now.pull_requests;
        for row in [&again.open, &again.merged, &again.closed, &now.projectless]
            .into_iter()
            .chain(now.projects.iter().map(|project| &project.sessions))
            .flatten()
        {
            assert!(
                ids.contains(row.id.as_str()),
                "{at}: {} is in no list an app keeps",
                row.id
            );
        }
    }
}

struct World {
    dice: Dice,
    now: DateTime<Utc>,
    phone: WorkspaceStore,
    mac: RegistryDoc,
    room: HashMap<(String, String), RegistryRow>,
    seq: u64,
    sends: HashMap<String, SendState>,
    asks: HashMap<String, Ask>,
    synced: bool,
    /// The state an open chat holds, and what it said when it took it.
    open: Option<(Arc<WorkspaceState>, WorkspaceState)>,
    app: AppCopy,
}

impl World {
    fn new(seed: u64) -> Self {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let now = DateTime::from_timestamp_millis(1_798_113_600_000).unwrap();
        let mut phone = RegistryDoc::new("phone");
        for _ in 0..20 {
            phone.upsert_chat(&chat(&mut dice, now)).unwrap();
        }
        Self {
            dice,
            now,
            phone: WorkspaceStore::new(phone),
            mac: RegistryDoc::new("mac"),
            room: HashMap::new(),
            seq: 0,
            sends: HashMap::new(),
            asks: HashMap::new(),
            synced: false,
            open: None,
            app: AppCopy::default(),
        }
    }

    /// Carries one device's writes to the room and to both, as the server does.
    fn sync(&mut self) {
        let from_phone = self.dice.one_in(2);
        let batches = if from_phone {
            self.phone.mutate(RegistryDoc::take_pushable)
        } else {
            self.mac.take_pushable()
        };
        for batch in batches {
            if from_phone && self.dice.one_in(6) {
                self.phone
                    .mutate(|doc| doc.reject_batch(&batch.batch, "test"));
                continue;
            }
            self.seq += 1;
            let mut rows = Vec::new();
            for op in &batch.ops {
                let key = (op.kind.clone(), op.id.clone());
                if let (Some(row), true) = apply_op(self.room.get(&key), op) {
                    self.room.insert(key, row.clone());
                    rows.push(row);
                }
            }
            let _ = self.mac.apply_rows(self.seq, rows.clone());
            let _ = self.phone.mutate(|doc| doc.apply_rows(self.seq, rows));
            if from_phone {
                self.phone
                    .mutate(|doc| doc.ack_batch(&batch.batch, self.seq));
            } else {
                self.mac.ack_batch(&batch.batch, self.seq);
            }
        }
        if self.dice.one_in(8) {
            let rows = self.room.values().cloned().collect();
            let _ = self
                .phone
                .mutate(|doc| doc.apply_state(self.seq, true, 0, rows));
        }
    }

    /// Something the registry does not hold.
    fn hear(&mut self) {
        let (dice, now, phone) = (&mut self.dice, self.now, &self.phone);
        let host = dice.of(&HOSTS);
        match dice.roll(12) {
            0 | 1 => phone.set_presence(host, (now - dice.age()).timestamp_millis()),
            2 => phone.replace_presence(HashMap::new()),
            3 | 4 => phone.put_change_request(
                serde_json::from_value(json!({
                    "checkoutId": dice.of(&["k0", "k1", ""]), "deviceId": host, "cwd": "/r", "branch": dice.of(&["a", "b"]), "updatedAt": now,
                    "changeRequest": (!dice.one_in(3)).then(|| json!({
                        "provider": "github", "number": dice.roll(2), "title": "P", "url": "u", "state": dice.of(&["open", "merged", "closed"]),
                        "baseRef": "main", "headRef": "a",
                    })),
                }))
                .unwrap(),
            ),
            5 | 6 => {
                let own = (0..dice.roll(6)).map(|_| Session { device_id: host.into(), ..session(dice, now) }).collect();
                phone.put_host_sessions(host, own);
            }
            7 => drop(phone.drop_host_sessions(host)),
            8 => phone.put_settle_days(host, dice.of(&[1, 3, 9])),
            9 => {
                use SidebarOrganization::*;
                phone.set_sidebar_view(SidebarView {
                    organization: dice.of(&[Inbox, Inbox, ByProject, ByDevice, InOneList]),
                    sort: dice.of(&[SidebarSort::LastUpdated, SidebarSort::Created]),
                    active_first: dice.one_in(2),
                });
            }
            10 => {
                let id = dice.chat();
                match dice.roll(3) {
                    0 => drop(self.sends.remove(&id)),
                    1 => drop(self.asks.insert(id, Ask::Answered("a".into()))),
                    _ => drop(self.sends.insert(id, dice.of(&[SendState::Sending, SendState::Failed]))),
                }
            }
            _ => {
                self.synced = !dice.one_in(3);
                let run = json!({ "chatId": dice.chat(), "startedAtMs": (now - dice.age()).timestamp_millis(), "status": "running" });
                phone.put_today(host, Some(serde_json::from_value(json!({ "runs": [run] })).unwrap()), None, None);
            }
        }
    }

    /// Moves the clock, often to beside the moment a row turns on.
    fn wait(&mut self) {
        let dice = &mut self.dice;
        let step = match dice.roll(16) {
            0..=3 => return,
            4..=9 => SECOND,
            10 => dice.roll(100) as i64 * SECOND,
            11 => -(dice.roll(3) as i64 * SECOND),
            12 if dice.one_in(4) => dice.of(&[HOUR, 24 * HOUR]),
            _ => {
                let (state, _) = self.phone.state();
                let (Some(chats), Some(sessions)) = (
                    std::num::NonZero::new(state.chats.len()),
                    std::num::NonZero::new(state.sessions.len()),
                ) else {
                    return;
                };
                let chat = &state.chats[dice.roll(chats.get() as u64) as usize];
                let session = &state.sessions[dice.roll(sessions.get() as u64) as usize];
                let (since, every) = match dice.roll(5) {
                    0 => (sort_key(chat), dice.of(&[60 * SECOND, HOUR, 24 * HOUR])),
                    2 => {
                        let old = |chat: &&Chat| chat.sidechat_source_chat_id.is_some();
                        let aside = state.chats.iter().find(old);
                        (aside.map_or(self.now, sort_key), 24 * HOUR)
                    }
                    1 => {
                        let sleep = state.chats.iter().find_map(|chat| chat.sleep.as_ref());
                        (sleep.map_or(self.now, |sleep| sleep.until), 24 * HOUR)
                    }
                    _ => (session.updated_at, 45 * SECOND),
                };
                let past = (self.now - since).num_milliseconds();
                let next = if past < 0 {
                    -past
                } else {
                    every - past % every
                };
                next + dice.roll(4) as i64 - 1
            }
        };
        self.now += Duration::milliseconds(step);
    }

    fn check(&mut self, at: &str) {
        let before = self.phone.snapshot();
        let shown =
            self.phone
                .recompute_at(|| self.now, "phone", &self.sends, &self.asks, self.synced);
        let after = self.phone.snapshot();

        let bytes = self.phone.mutate(|doc| doc.to_bytes()).unwrap();
        let doc = RegistryDoc::from_bytes(&bytes, "phone").unwrap();
        let state = doc.read_all().unwrap();
        assert!(
            *self.phone.state().0 == state,
            "{at}: the state was not read again"
        );
        let phone = &self.phone;
        let mut fresh = derive(
            &state,
            doc.sidebar_preferences().as_ref(),
            &DeriveContext {
                self_device_id: "phone",
                now: self.now,
                presence: &phone.presence(),
                change_requests: &crate::lock(&phone.change_requests).clone(),
                host_sessions: &crate::lock(&phone.host_sessions).clone(),
                asks: &self.asks,
                send_states: &self.sends,
                synced: self.synced,
                settle_days: &crate::lock(&phone.settle_days).clone(),
                sidebar: *crate::lock(&phone.sidebar),
                today_refresh: *crate::lock(&phone.today_refresh),
                today_runs: &crate::lock(&phone.today_runs).clone(),
                accounts: &crate::lock(&phone.accounts).clone(),
                today_prs: &crate::lock(&phone.today_prs).clone(),
                previous: None,
            },
        );
        for (id, row) in &fresh.sessions {
            assert_eq!(after.sessions.get(id), Some(row), "{at}: {id}");
        }
        if shown.is_some() {
            fresh.revision = after.revision;
            assert_eq!(*after, fresh, "{at}");
            assert!(
                !after.shows_as(&before),
                "{at}: a new snapshot that shows the same"
            );
        } else {
            assert!(after.shows_as(&fresh), "{at}: a change was not shown");
        }

        // Every step, a few steps late, or dropped because the copy had moved on.
        let change = phone.since(self.app.revision);
        if !self.dice.one_in(3) {
            self.app.apply(&change);
            self.app.check(&after, at);
        }

        if let Some((held, said)) = &self.open {
            assert!(**held == *said, "{at}: written under an open chat");
        }
        if self.dice.one_in(3) {
            let (state, _) = phone.state();
            let said = (*state).clone();
            self.open = self.dice.one_in(3).then_some((state, said));
        }
    }
}

#[test]
fn a_kept_list_says_what_one_from_nothing_does() {
    for seed in 1..=12 {
        let mut world = World::new(seed);
        for step in 0..150 {
            for _ in 0..=world.dice.roll(2) {
                let (dice, now) = (&mut world.dice, world.now);
                match dice.roll(8) {
                    0..=2 => world.phone.mutate(|doc| write(doc, dice, now)),
                    3 | 4 => write(&mut world.mac, dice, now),
                    5 => world.sync(),
                    _ => world.hear(),
                }
            }
            world.wait();
            world.check(&format!("seed {seed}, step {step}"));
        }
    }
}
