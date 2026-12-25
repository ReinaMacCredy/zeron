use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use loro::event::DiffEvent;
use loro::{Container, ContainerID, Index, LoroDoc, LoroMap, LoroValue, ToJson, ValueOrContainer};
use serde::Deserialize;
use zeron_doc::{MessageRole, MessageStatus};
use zeron_proto::{Chat, TodayRun, TodayRunStatus, TodayRuns, TodayWait};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub started_at_ms: i64,
    pub duration_ms: Option<i64>,
    pub status: TodayRunStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryHead {
    id: String,
    role: MessageRole,
    #[serde(default)]
    created_at: i64,
    #[serde(default)]
    status: Option<MessageStatus>,
    #[serde(default)]
    continuation_of: Option<String>,
    #[serde(default)]
    duration_ms: Option<i64>,
}

pub(crate) type Wait = (i64, Option<i64>);

struct Message {
    turn: Option<EntryHead>,
    waits: Vec<Wait>,
}

impl Message {
    fn read(map: &LoroMap) -> Self {
        let head = serde_json::from_value::<EntryHead>(map.get_value().to_json_value());
        Self {
            turn: head.ok().filter(|head| head.role == MessageRole::Assistant),
            waits: stamped_waits(map),
        }
    }
}

/// Questions stamped with when they were asked, as `(asked, answered)`; older parts carry no stamp.
fn stamped_waits(message: &LoroMap) -> Vec<Wait> {
    let Some(ValueOrContainer::Container(Container::List(parts))) = message.get("parts") else {
        return Vec::new();
    };
    let mut waits = Vec::new();
    for part in 0..parts.len() {
        let Some(ValueOrContainer::Container(Container::Map(part))) = parts.get(part) else {
            continue;
        };
        let field = |key: &str| match part.get(key) {
            Some(ValueOrContainer::Value(value)) => Some(value),
            _ => None,
        };
        let stamp = |key: &str| match field(key) {
            Some(LoroValue::I64(ms)) => Some(ms),
            _ => None,
        };
        let input =
            matches!(field("kind"), Some(LoroValue::String(kind)) if kind.as_str() == "input");
        if input && let Some(asked) = stamp("askedAtMs") {
            waits.push((asked, stamp("answeredAtMs")));
        }
    }
    waits
}

#[derive(Default)]
struct ChatRuns {
    messages: HashMap<ContainerID, Message>,
    turns: Vec<Turn>,
    waits: Vec<Wait>,
}

impl ChatRuns {
    fn update(&mut self, doc: &LoroDoc, changed: &HashSet<ContainerID>) {
        let mut held = std::mem::take(self);
        let LoroValue::List(items) = doc.get_list("messages").get_value() else {
            return;
        };
        let mut roots = HashMap::<String, usize>::new();
        for item in items.iter() {
            let LoroValue::Container(id) = item else {
                continue;
            };
            let known = held.messages.remove(id).filter(|_| !changed.contains(id));
            let message = match known {
                Some(message) => message,
                None => match doc.get_container(id.clone()) {
                    Some(Container::Map(map)) => Message::read(&map),
                    _ => continue,
                },
            };
            self.waits.extend(&message.waits);
            if let Some(head) = &message.turn {
                self.join(head, &mut roots);
            }
            self.messages.insert(id.clone(), message);
        }
    }

    fn join(&mut self, head: &EntryHead, roots: &mut HashMap<String, usize>) {
        let status = match head.status {
            Some(MessageStatus::Streaming) => TodayRunStatus::Running,
            Some(MessageStatus::Aborted) => TodayRunStatus::Aborted,
            _ => TodayRunStatus::Complete,
        };
        if let Some(&at) = head.continuation_of.as_ref().and_then(|id| roots.get(id)) {
            let turn = &mut self.turns[at];
            turn.status = status;
            turn.duration_ms = head
                .duration_ms
                .map(|ms| (head.created_at + ms - turn.started_at_ms).max(0));
            return;
        }
        roots.insert(head.id.clone(), self.turns.len());
        self.turns.push(Turn {
            started_at_ms: head.created_at,
            duration_ms: head.duration_ms,
            status,
        });
    }

    fn since(&self, since_ms: i64) -> (Vec<Turn>, Vec<Wait>) {
        let turns = self.turns.iter();
        let waits = self.waits.iter();
        (
            turns
                .filter(|turn| turn.started_at_ms >= since_ms)
                .copied()
                .collect(),
            waits
                .filter(|(_, ended)| ended.is_none_or(|ended| ended >= since_ms))
                .copied()
                .collect(),
        )
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Default)]
struct Changed {
    any: bool,
    messages: HashSet<ContainerID>,
}

#[derive(Default)]
pub(crate) struct KeptChat {
    room_gen: u32,
    runs: Mutex<Option<ChatRuns>>,
    changed: Mutex<Changed>,
}

impl KeptChat {
    fn unchanged_since(&self, since_ms: i64) -> Option<(Vec<Turn>, Vec<Wait>)> {
        let runs = lock(&self.runs);
        if lock(&self.changed).any {
            return None;
        }
        Some(runs.as_ref()?.since(since_ms))
    }

    /// Takes the changes before it reads, so one that lands during the read is left for the next.
    pub(crate) fn read_since(&self, doc: &LoroDoc, since_ms: i64) -> (Vec<Turn>, Vec<Wait>) {
        let mut runs = lock(&self.runs);
        let changed = std::mem::take(&mut *lock(&self.changed));
        let mut kept = runs.take();
        if changed.any || kept.is_none() {
            kept.get_or_insert_default().update(doc, &changed.messages);
        }
        runs.insert(kept.unwrap_or_default()).since(since_ms)
    }
}

/// The turns and questions of the chats asked about, by message, for as long as each document stays
/// the one they were read from.
#[derive(Default)]
pub(crate) struct KeptRuns(Mutex<HashMap<String, Arc<KeptChat>>>);

impl KeptRuns {
    /// `None` too for a chat whose room moved to chat2 since: its document may be another one now.
    pub(crate) fn unchanged_since(
        &self,
        chat: &Chat,
        since_ms: i64,
    ) -> Option<(Vec<Turn>, Vec<Wait>)> {
        let kept = lock(&self.0).get(&chat.id).cloned()?;
        if kept.room_gen < 2 && chat.room_gen.unwrap_or(1) >= 2 {
            return None;
        }
        kept.unchanged_since(since_ms)
    }

    pub(crate) fn chat(&self, chat_id: &str, room_gen: u32) -> Arc<KeptChat> {
        let new = || {
            Arc::new(KeptChat {
                room_gen,
                ..KeptChat::default()
            })
        };
        lock(&self.0)
            .entry(chat_id.to_owned())
            .or_insert_with(new)
            .clone()
    }

    pub(crate) fn observe(&self, chat_id: &str, event: &DiffEvent<'_>) {
        let Some(kept) = lock(&self.0).get(chat_id).cloned() else {
            return;
        };
        let mut changed = lock(&kept.changed);
        for change in &event.events {
            let path = change.path;
            if matches!(path.first(), Some((_, Index::Key(key))) if key.as_str() == "messages") {
                changed.any = true;
                changed
                    .messages
                    .extend(path.get(1).map(|(message, _)| message.clone()));
            }
        }
    }

    pub(crate) fn forget(&self, chat_id: &str) {
        lock(&self.0).remove(chat_id);
    }

    pub(crate) fn keep_active_since(&self, chats: &[Chat], since_ms: i64) {
        let active: HashSet<&str> = chats
            .iter()
            .filter(|chat| active_since(chat, since_ms))
            .map(|chat| chat.id.as_str())
            .collect();
        lock(&self.0).retain(|id, _| active.contains(id.as_str()));
    }
}

fn active_since(chat: &Chat, since_ms: i64) -> bool {
    chat.last_message_at
        .is_some_and(|at| at.timestamp_millis() >= since_ms)
}

pub(crate) fn today_runs(
    chats: &[Chat],
    since_ms: i64,
    chat_ids: Option<&[String]>,
    mut read: impl FnMut(&Chat) -> (Vec<Turn>, Vec<Wait>),
) -> TodayRuns {
    let mut runs = Vec::new();
    let mut waits = Vec::new();
    let picked = chats.iter().filter(|chat| match chat_ids {
        Some(ids) => ids.iter().any(|id| *id == chat.id),
        None => !chat.archived && chat.is_top_level() && active_since(chat, since_ms),
    });
    for chat in picked {
        let (turns, chat_waits) = read(chat);
        runs.extend(turns.into_iter().map(|turn| TodayRun {
            chat_id: chat.id.clone(),
            title: chat.title.clone(),
            harness: chat.config.as_ref().map(|config| config.harness),
            started_at_ms: turn.started_at_ms,
            duration_ms: turn.duration_ms,
            status: turn.status,
        }));
        waits.extend(chat_waits.into_iter().map(|(asked, ended)| TodayWait {
            chat_id: chat.id.clone(),
            started_at_ms: asked,
            ended_at_ms: ended,
        }));
    }
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at_ms));
    TodayRuns { runs, waits }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeron_doc::{MessagePart, SessionDoc, SessionMessageEntry};

    fn entry(
        id: &str,
        role: MessageRole,
        created_at: i64,
        status: Option<MessageStatus>,
        continuation_of: Option<&str>,
        duration_ms: Option<i64>,
    ) -> SessionMessageEntry {
        SessionMessageEntry {
            id: id.into(),
            role,
            parts: vec![MessagePart::Text {
                id: format!("{id}-t"),
                text: "hi".into(),
            }],
            created_at,
            device_id: "d".into(),
            status,
            continuation_of: continuation_of.map(Into::into),
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms,
        }
    }

    #[test]
    fn turns_join_continuations_and_skip_turns_before_since() {
        use MessageRole::{Assistant, User};
        use MessageStatus::{Aborted, Complete, Streaming};
        let doc = SessionDoc::init("c").unwrap();
        for e in [
            entry("u0", User, 500, None, None, None),
            entry("a0", Assistant, 600, Some(Complete), None, Some(100)),
            entry("u1", User, 1_000, None, None, None),
            entry("a1", Assistant, 1_100, Some(Complete), None, Some(200)),
            entry(
                "a1b",
                Assistant,
                1_400,
                Some(Complete),
                Some("a1"),
                Some(300),
            ),
            entry("a2", Assistant, 2_000, Some(Aborted), None, Some(50)),
            entry("a3", Assistant, 3_000, Some(Streaming), None, None),
        ] {
            doc.push_message(&e).unwrap();
        }
        assert_eq!(
            KeptChat::default().read_since(doc.doc(), 1_000).0,
            vec![
                Turn {
                    started_at_ms: 1_100,
                    duration_ms: Some(600),
                    status: TodayRunStatus::Complete,
                },
                Turn {
                    started_at_ms: 2_000,
                    duration_ms: Some(50),
                    status: TodayRunStatus::Aborted,
                },
                Turn {
                    started_at_ms: 3_000,
                    duration_ms: None,
                    status: TodayRunStatus::Running,
                },
            ]
        );
    }

    fn chat(id: &str, last_ms: Option<i64>) -> Chat {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "deviceId": "d",
            "archived": false,
            "createdAt": "2026-10-17T00:00:00Z",
            "lastMessageAt": last_ms.map(|ms| chrono::DateTime::from_timestamp_millis(ms).unwrap()),
        }))
        .unwrap()
    }

    #[test]
    fn rows_come_from_chats_active_since_newest_first() {
        let mut archived = chat("archived", Some(5_000));
        archived.archived = true;
        let chats = vec![
            chat("stale", Some(500)),
            chat("idle", None),
            chat("a", Some(2_500)),
            chat("b", Some(4_000)),
            archived,
        ];
        let mut opened = Vec::new();
        let runs = today_runs(&chats, 1_000, None, |chat| {
            opened.push(chat.id.clone());
            let start = if chat.id == "a" { 2_000 } else { 3_000 };
            let turn = Turn {
                started_at_ms: start,
                duration_ms: Some(10),
                status: TodayRunStatus::Complete,
            };
            (vec![turn], Vec::new())
        });
        assert_eq!(opened, ["a", "b"]);
        let order: Vec<(&str, i64)> = runs
            .runs
            .iter()
            .map(|run| (run.chat_id.as_str(), run.started_at_ms))
            .collect();
        assert_eq!(order, [("b", 3_000), ("a", 2_000)]);
    }

    #[test]
    fn explicit_chats_skip_the_inbox_filters_and_bring_their_stamped_waits() {
        let doc = SessionDoc::init("c").unwrap();
        let question = |id: &str, asked: Option<i64>, answered: Option<i64>| MessagePart::Input {
            id: format!("in-{id}"),
            request_id: id.into(),
            questions: Vec::new(),
            resolved: answered.is_some(),
            answers: None,
            asked_at_ms: asked,
            answered_at_ms: answered,
        };
        let mut asks = entry("a0", MessageRole::Assistant, 900, None, None, None);
        asks.parts = vec![
            question("old", None, None),
            question("done", Some(1_200), Some(1_500)),
            question("open", Some(2_000), None),
            question("before", Some(100), Some(400)),
        ];
        doc.push_message(&asks).unwrap();
        assert_eq!(
            KeptChat::default().read_since(doc.doc(), 1_000).1,
            vec![(1_200, Some(1_500)), (2_000, None)],
            "an unstamped question and a wait over before `since` are left out"
        );

        let mut child = chat("child", None);
        child.created_by_chat_id = Some("parent".into());
        child.delegation = serde_json::from_value(serde_json::json!({
            "delegatedByChatId": "parent", "depth": 1, "anchor": "m", "wake": "always", "status": "running",
            "startedAt": "2026-10-17T00:00:00Z",
        }))
        .unwrap();
        assert!(!child.is_top_level());
        let chats = vec![
            chat("parent", Some(5_000)),
            child,
            chat("other", Some(5_000)),
        ];
        let ids = ["child".to_string()];
        let runs = today_runs(&chats, 1_000, Some(&ids), |_| {
            (
                vec![Turn {
                    started_at_ms: 1_100,
                    duration_ms: Some(10),
                    status: TodayRunStatus::Complete,
                }],
                vec![(1_200, None)],
            )
        });
        assert_eq!(runs.runs.len(), 1);
        assert_eq!(runs.runs[0].chat_id, "child");
        assert_eq!(
            runs.waits,
            vec![TodayWait {
                chat_id: "child".into(),
                started_at_ms: 1_200,
                ended_at_ms: None,
            }]
        );
    }

    /// The walk of a whole document that `ChatRuns` has to agree with.
    fn walked_turns(doc: &LoroDoc, since_ms: i64) -> Vec<Turn> {
        let messages = doc.get_list("messages");
        let mut roots = HashMap::<String, usize>::new();
        let mut turns: Vec<Turn> = Vec::new();
        for index in 0..messages.len() {
            let Some(ValueOrContainer::Container(Container::Map(map))) = messages.get(index) else {
                continue;
            };
            let Ok(head) = serde_json::from_value::<EntryHead>(map.get_value().to_json_value())
            else {
                continue;
            };
            if head.role != MessageRole::Assistant {
                continue;
            }
            let status = match head.status {
                Some(MessageStatus::Streaming) => TodayRunStatus::Running,
                Some(MessageStatus::Aborted) => TodayRunStatus::Aborted,
                _ => TodayRunStatus::Complete,
            };
            if let Some(&at) = head.continuation_of.as_ref().and_then(|id| roots.get(id)) {
                let turn = &mut turns[at];
                turn.status = status;
                turn.duration_ms = head
                    .duration_ms
                    .map(|ms| (head.created_at + ms - turn.started_at_ms).max(0));
                continue;
            }
            roots.insert(head.id, turns.len());
            turns.push(Turn {
                started_at_ms: head.created_at,
                duration_ms: head.duration_ms,
                status,
            });
        }
        turns.retain(|turn| turn.started_at_ms >= since_ms);
        turns
    }

    fn walked_waits(doc: &LoroDoc, since_ms: i64) -> Vec<(i64, Option<i64>)> {
        let messages = doc.get_list("messages");
        let mut waits = Vec::new();
        for index in 0..messages.len() {
            let Some(ValueOrContainer::Container(Container::Map(map))) = messages.get(index) else {
                continue;
            };
            let Some(ValueOrContainer::Container(Container::List(parts))) = map.get("parts") else {
                continue;
            };
            for part in 0..parts.len() {
                let Some(ValueOrContainer::Container(Container::Map(part))) = parts.get(part)
                else {
                    continue;
                };
                let field = |key: &str| match part.get(key) {
                    Some(ValueOrContainer::Value(value)) => Some(value),
                    _ => None,
                };
                let stamp = |key: &str| match field(key) {
                    Some(LoroValue::I64(ms)) => Some(ms),
                    _ => None,
                };
                let input = matches!(field("kind"), Some(LoroValue::String(kind)) if kind.as_str() == "input");
                if input
                    && let Some(asked) = stamp("askedAtMs")
                    && stamp("answeredAtMs").is_none_or(|ended| ended >= since_ms)
                {
                    waits.push((asked, stamp("answeredAtMs")));
                }
            }
        }
        waits
    }

    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % sides
        }
    }

    fn question(id: &str, asked: Option<i64>, answered: Option<i64>) -> MessagePart {
        MessagePart::Input {
            id: id.into(),
            request_id: id.into(),
            questions: Vec::new(),
            resolved: answered.is_some(),
            answers: None,
            asked_at_ms: asked,
            answered_at_ms: answered,
        }
    }

    fn change(doc: &SessionDoc, dice: &mut Dice, step: usize) {
        let ids: Vec<String> = doc
            .read_entries()
            .unwrap()
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        let earlier = |dice: &mut Dice| match ids.len() {
            0 => "none".to_owned(),
            len => ids[dice.roll(len as u64) as usize].clone(),
        };
        let at = dice.roll(5_000) as i64;
        let id = format!("m{step}");
        let status = [
            None,
            Some(MessageStatus::Streaming),
            Some(MessageStatus::Complete),
            Some(MessageStatus::Aborted),
        ][dice.roll(4) as usize];
        let lasted = (dice.roll(3) > 0).then(|| dice.roll(900) as i64);
        match dice.roll(8) {
            0 => doc
                .push_message(&entry(&id, MessageRole::User, at, None, None, None))
                .unwrap(),
            1 | 2 => doc
                .push_message(&entry(
                    &id,
                    MessageRole::Assistant,
                    at,
                    status,
                    None,
                    lasted,
                ))
                .unwrap(),
            3 => {
                let root = earlier(dice);
                doc.push_message(&entry(
                    &id,
                    MessageRole::Assistant,
                    at,
                    status,
                    Some(&root),
                    lasted,
                ))
                .unwrap();
            }
            4 => {
                let asked = (dice.roll(4) > 0).then_some(at);
                let answered = (dice.roll(2) > 0).then(|| at + dice.roll(3_000) as i64);
                let mut asks = entry(&id, MessageRole::Assistant, at, status, None, None);
                asks.parts.push(question(&id, asked, answered));
                doc.push_message(&asks).unwrap();
            }
            5 => {
                doc.resolve_input(&earlier(dice), None, at + 500).unwrap();
            }
            6 => {
                doc.set_message_status(&earlier(dice), status.unwrap_or(MessageStatus::Complete))
                    .unwrap();
            }
            _ => {
                let from = ids.len().saturating_sub(1 + dice.roll(3) as usize);
                doc.truncate_from(ids.get(from).map_or("none", String::as_str))
                    .unwrap();
            }
        }
    }

    fn copy_new_ops(from: &LoroDoc, to: &LoroDoc) {
        let update = from
            .export(loro::ExportMode::updates(&to.oplog_vv()))
            .unwrap();
        to.import(&update).unwrap();
    }

    fn doc_host(dir: &std::path::Path) -> crate::DocHost {
        crate::DocHost::new(
            Arc::new(zeron_sync::DocsStore::open(dir).unwrap()),
            crate::DocHostConfig {
                device_id: "d".into(),
                default_harness: zeron_proto::HarnessId::Mock,
                edge: None,
            },
        )
    }

    fn loads(host: &crate::DocHost) -> u64 {
        host.sync_resources()["documentLoads"].as_u64().unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn kept_runs_answer_like_a_walk_of_every_document() {
        let dir = tempfile::tempdir().unwrap();
        let host = doc_host(dir.path());
        let mut chats: Vec<Chat> = (0..20)
            .map(|n| chat(&format!("c{n}"), Some(1_000 + n * 200)))
            .collect();
        // Copies the host never opens, so walking them cannot refresh what the host kept.
        let mut copies: HashMap<String, LoroDoc> = HashMap::new();
        let check = |chats: &[Chat],
                     copies: &HashMap<String, LoroDoc>,
                     since: i64,
                     ids: Option<&[String]>,
                     step: usize| {
            let walked = today_runs(chats, since, ids, |chat| {
                copies
                    .get(&chat.id)
                    .map(|doc| (walked_turns(doc, since), walked_waits(doc, since)))
                    .unwrap_or_default()
            });
            assert_eq!(
                host.today_runs(chats, since, ids),
                walked,
                "step {step}, since {since}"
            );
        };
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        for step in 0..600 {
            let hot = if dice.roll(2) == 0 {
                3
            } else {
                chats.len() as u64
            };
            let id = format!("c{}", dice.roll(hot));
            match dice.roll(12) {
                0 => {
                    host.purge_chat(&id);
                    copies.remove(&id);
                    let row = chats.iter().position(|chat| chat.id == id).unwrap();
                    let row = chats.remove(row);
                    check(&chats, &copies, 1_000, None, step);
                    chats.push(row);
                }
                1..=3 => {
                    let handle = host.open_local(&id).unwrap();
                    let elsewhere = LoroDoc::new();
                    copy_new_ops(handle.doc().doc(), &elsewhere);
                    let elsewhere = SessionDoc::from_doc(elsewhere);
                    change(&elsewhere, &mut dice, step);
                    copy_new_ops(elsewhere.doc(), handle.doc().doc());
                    copy_new_ops(handle.doc().doc(), copies.entry(id).or_default());
                }
                _ => {
                    let handle = host.open_local(&id).unwrap();
                    change(handle.doc(), &mut dice, step);
                    copy_new_ops(handle.doc().doc(), copies.entry(id).or_default());
                }
            }
            let since = [0, 1_000, 2_600, 4_000][dice.roll(4) as usize];
            check(&chats, &copies, 1_000, None, step);
            check(&chats, &copies, since, None, step);
            let ids = [format!("c{}", dice.roll(20)), "gone".into()];
            check(&chats, &copies, since, Some(&ids), step);
        }

        check(&chats, &copies, 1_000, None, 600);
        let before = loads(&host);
        check(&chats, &copies, 1_000, None, 600);
        assert_eq!(
            loads(&host),
            before,
            "nothing changed, so no document is opened"
        );
        host.shutdown_workers().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_turn_written_while_a_chat_is_read_is_not_missed() {
        let dir = tempfile::tempdir().unwrap();
        let host = doc_host(dir.path());
        let chats = [chat("a", Some(5_000))];
        let handle = host.open_local("a").unwrap();
        let writer = {
            let handle = handle.clone();
            std::thread::spawn(move || {
                for n in 0..200 {
                    let turn = entry(
                        &format!("m{n}"),
                        MessageRole::Assistant,
                        2_000 + n,
                        Some(MessageStatus::Streaming),
                        None,
                        None,
                    );
                    handle.doc().push_message(&turn).unwrap();
                }
                for n in 0..200 {
                    handle
                        .doc()
                        .set_message_status(&format!("m{n}"), MessageStatus::Complete)
                        .unwrap();
                }
            })
        };
        while !writer.is_finished() {
            host.today_runs(&chats, 1_000, None);
        }
        writer.join().unwrap();
        let runs = host.today_runs(&chats, 1_000, None).runs;
        let ended = |run: &&TodayRun| run.status == TodayRunStatus::Complete;
        assert_eq!((runs.len(), runs.iter().filter(ended).count()), (200, 200));
        drop(handle);
        host.shutdown_workers().await;
    }
}
