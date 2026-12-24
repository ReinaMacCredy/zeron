use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use loro::event::DiffEvent;
use loro::{
    Container, ContainerID, ContainerTrait, Index, LoroDoc, LoroMap, LoroValue, ToJson,
    ValueOrContainer,
};
use zeron_doc::{MessagePart, MessageStatus, SessionMessageEntry};

use super::Memo;
use super::snapshot::{AppendHint, Entry};

#[derive(Debug, Default)]
pub(crate) struct Dirty {
    pub list: bool,
    pub entries: HashMap<ContainerID, Touched>,
    pub queue: bool,
    pub commands: bool,
    pub meta: bool,
}

/// What changed of a message: some of its parts, which parts it has, or more than that.
#[derive(Debug, Default)]
pub(crate) struct Touched {
    parts: HashSet<ContainerID>,
    list: bool,
    whole: bool,
}

impl Dirty {
    pub fn all() -> Self {
        Self {
            list: true,
            entries: HashMap::new(),
            queue: true,
            commands: true,
            meta: true,
        }
    }

    pub fn observe(&mut self, event: &DiffEvent<'_>) {
        for change in &event.events {
            let path = change.path;
            let Some((_, Index::Key(root))) = path.first() else {
                continue;
            };
            match root.as_str() {
                "messages" => match path.get(1) {
                    Some((entry, _)) => {
                        let touched = self.entries.entry(entry.clone()).or_default();
                        match (path.get(2), path.get(3)) {
                            (Some((_, Index::Key(key))), part) if key.as_str() == "parts" => {
                                match part {
                                    Some((part, _)) => {
                                        touched.parts.insert(part.clone());
                                    }
                                    None => touched.list = true,
                                }
                            }
                            _ => touched.whole = true,
                        }
                    }
                    None => self.list = true,
                },
                "queue" => self.queue = true,
                "commands" => self.commands = true,
                "meta" => self.meta = true,
                _ => {}
            }
        }
    }
}

type Read = (Option<Arc<SessionMessageEntry>>, Vec<ContainerID>);

struct Slot {
    cid: ContainerID,
    raw_rev: u64,
    entry: Option<Arc<SessionMessageEntry>>,
    /// Where each part of a message still being written was read from.
    parts: Vec<ContainerID>,
}

#[derive(Debug, Default)]
pub(crate) struct TranscriptChange {
    pub reset: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub changed: Vec<String>,
}

pub(crate) struct Tracker {
    slots: Vec<Slot>,
    slot_index: HashMap<ContainerID, usize>,
    raw_ids: HashMap<String, u32>,
    /// The slots each joined entry is made of.
    groups: Vec<Vec<usize>>,
    joined: Vec<Arc<Entry>>,
    by_root: HashMap<ContainerID, (Vec<u64>, Arc<Entry>)>,
    briefs: Memo<Entry, Brief>,
    next_rev: u64,
    initialized: bool,
    pub decodes: u64,
    /// Parts read out of the document by those decodes.
    pub decoded_parts: u64,
}

/// What the composer and the roster read of a message.
pub(crate) struct Brief {
    /// It holds a question the person has not answered.
    pub asks: bool,
    /// The message with nothing but its subagents' spawns.
    pub spawns: Arc<SessionMessageEntry>,
}

impl Brief {
    fn of(entry: &Entry) -> Self {
        let spawns = entry.parts().iter().filter(|part| {
            matches!(
                part,
                MessagePart::Tool {
                    subagent_ref: Some(_),
                    subagent_status: Some(_),
                    ..
                }
            )
        });
        Self {
            asks: entry.parts().iter().any(super::unanswered),
            spawns: Arc::new(with_parts(&entry.message, spawns.cloned().collect())),
        }
    }
}

fn with_parts(entry: &SessionMessageEntry, parts: Vec<MessagePart>) -> SessionMessageEntry {
    SessionMessageEntry {
        id: entry.id.clone(),
        role: entry.role,
        parts,
        created_at: entry.created_at,
        device_id: entry.device_id.clone(),
        status: entry.status,
        continuation_of: entry.continuation_of.clone(),
        duration_ms: entry.duration_ms,
        from_chat_id: entry.from_chat_id.clone(),
        fork_import: entry.fork_import,
        answers_request_id: entry.answers_request_id.clone(),
    }
}

fn decode(map: &LoroMap) -> Option<Arc<SessionMessageEntry>> {
    let value = map.get_deep_value().to_json_value();
    match zeron_doc::decode_entry_json(value) {
        Ok(entry) => Some(Arc::new(entry)),
        Err(err) => {
            tracing::debug!(error = %err, "transcript entry not decodable yet");
            None
        }
    }
}

/// `None` for a message with a damaged part, which a decode names by its place in the message.
fn part_ids(map: &LoroMap) -> Option<Vec<ContainerID>> {
    let Some(ValueOrContainer::Container(Container::List(list))) = map.get("parts") else {
        return None;
    };
    (0..list.len())
        .map(|i| match list.get(i) {
            Some(ValueOrContainer::Container(Container::Map(part))) => matches!(
                part.get("id"),
                Some(ValueOrContainer::Value(LoroValue::String(_)))
            )
            .then(|| part.id()),
            _ => None,
        })
        .collect()
}

/// One part, as a decode of its whole message reads it.
fn decode_part(doc: &LoroDoc, cid: &ContainerID) -> Option<MessagePart> {
    let Some(Container::Map(map)) = doc.get_container(cid.clone()) else {
        return None;
    };
    let value = map.get_deep_value().to_json_value();
    let id = value.get("id")?.as_str()?.to_owned();
    let message = serde_json::json!({ "id": "", "role": "assistant", "createdAt": 0, "deviceId": "", "parts": [value] });
    let part = zeron_doc::decode_entry_json(message).ok()?.parts.pop()?;
    (part.id() == id).then_some(part)
}

impl Tracker {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            slot_index: HashMap::new(),
            raw_ids: HashMap::new(),
            groups: Vec::new(),
            joined: Vec::new(),
            by_root: HashMap::new(),
            briefs: Memo::default(),
            next_rev: 0,
            initialized: false,
            decodes: 0,
            decoded_parts: 0,
        }
    }

    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.joined
    }

    pub fn briefs(&mut self) -> &[(Arc<Entry>, Brief)] {
        self.briefs
            .follow(&self.joined, |entry, _| Brief::of(entry))
    }

    pub fn contains_id(&self, id: &str) -> bool {
        self.raw_ids.contains_key(id)
    }

    pub fn next_rev(&mut self) -> u64 {
        self.next_rev += 1;
        self.next_rev
    }

    fn note_id(&mut self, id: Option<&str>, delta: i32) {
        let Some(id) = id else { return };
        if delta > 0 {
            *self.raw_ids.entry(id.to_owned()).or_default() += 1;
        } else if let Some(count) = self.raw_ids.get_mut(id) {
            *count -= 1;
            if *count == 0 {
                self.raw_ids.remove(id);
            }
        }
    }

    fn decode_slot(
        &mut self,
        doc: &LoroDoc,
        map: &LoroMap,
        before: Option<(Read, &Touched)>,
    ) -> Slot {
        self.decodes += 1;
        let raw_rev = self.next_rev();
        let read =
            before.and_then(|(before, touched)| self.decode_touched(doc, map, before, touched));
        let (entry, parts) = read.unwrap_or_else(|| {
            let entry = decode(map);
            self.decoded_parts += entry.as_ref().map_or(0, |entry| entry.parts.len() as u64);
            let written = entry
                .as_ref()
                .is_some_and(|entry| entry.status == Some(MessageStatus::Streaming));
            (
                entry,
                written.then(|| part_ids(map)).flatten().unwrap_or_default(),
            )
        });
        Slot {
            cid: map.id(),
            raw_rev,
            entry,
            parts,
        }
    }

    /// The message with only its touched parts read again. `None` when that is not enough to know the rest.
    fn decode_touched(
        &mut self,
        doc: &LoroDoc,
        map: &LoroMap,
        (before, was): Read,
        touched: &Touched,
    ) -> Option<Read> {
        let before = before?;
        if touched.whole || was.len() != before.parts.len() {
            return None;
        }
        let ids = if touched.list {
            part_ids(map)?
        } else {
            was.clone()
        };
        let place: HashMap<&ContainerID, usize> =
            was.iter().enumerate().map(|(i, id)| (id, i)).collect();
        let parts = ids
            .iter()
            .map(
                |id| match place.get(id).filter(|_| !touched.parts.contains(id)) {
                    Some(&at) => Some(before.parts[at].clone()),
                    None => {
                        self.decoded_parts += 1;
                        decode_part(doc, id)
                    }
                },
            )
            .collect::<Option<Vec<_>>>()?;
        Some((Some(Arc::new(with_parts(&before, parts))), ids))
    }

    pub fn refresh(&mut self, doc: &LoroDoc, dirty: &Dirty) -> Option<TranscriptChange> {
        let first = !self.initialized;
        if !first && !dirty.list && dirty.entries.is_empty() {
            return None;
        }
        self.initialized = true;
        let mut touched = first || dirty.list;
        if first || dirty.list {
            let list = doc.get_list("messages");
            let mut old: HashMap<ContainerID, Slot> = self
                .slots
                .drain(..)
                .map(|slot| (slot.cid.clone(), slot))
                .collect();
            let mut slots = Vec::with_capacity(list.len());
            for i in 0..list.len() {
                let Some(ValueOrContainer::Container(Container::Map(map))) = list.get(i) else {
                    continue;
                };
                let cid = map.id();
                let slot = match (old.remove(&cid), dirty.entries.get(&cid)) {
                    (Some(slot), None) => slot,
                    (slot, touched) => {
                        self.decode_slot(doc, &map, slot.map(|s| (s.entry, s.parts)).zip(touched))
                    }
                };
                slots.push(slot);
            }
            self.slots = slots;
            self.slot_index = self
                .slots
                .iter()
                .enumerate()
                .map(|(i, s)| (s.cid.clone(), i))
                .collect();
            self.raw_ids.clear();
            let ids: Vec<String> = self
                .slots
                .iter()
                .filter_map(|s| s.entry.as_ref().map(|e| e.id.clone()))
                .collect();
            for id in ids {
                self.note_id(Some(&id), 1);
            }
        } else {
            let mut regroup = false;
            let mut places = Vec::new();
            for (cid, parts) in &dirty.entries {
                let Some(&ix) = self.slot_index.get(cid) else {
                    continue;
                };
                let Some(Container::Map(map)) = doc.get_container(cid.clone()) else {
                    continue;
                };
                let old = self.slots[ix].entry.clone();
                let before = (old.clone(), std::mem::take(&mut self.slots[ix].parts));
                let slot = self.decode_slot(doc, &map, Some((before, parts)));
                let old_id = old.as_ref().map(|e| e.id.as_str());
                let new_id = slot.entry.as_ref().map(|e| e.id.as_str());
                if old_id != new_id {
                    self.note_id(old_id, -1);
                    self.note_id(new_id, 1);
                }
                regroup |= old_id != new_id
                    || old.as_ref().map(|e| &e.continuation_of)
                        != slot.entry.as_ref().map(|e| &e.continuation_of);
                self.slots[ix] = slot;
                places.push(ix);
            }
            if !regroup {
                places.sort_unstable();
                return (!places.is_empty()).then(|| self.rejoin_at(&places));
            }
            touched = true;
        }
        if !touched {
            return None;
        }
        Some(self.rejoin(first))
    }

    /// `rejoin` where the same slots still make the same entries.
    fn rejoin_at(&mut self, places: &[usize]) -> TranscriptChange {
        let mut changed = Vec::new();
        for ix in places {
            let Some(at) = self.groups.iter().rposition(|members| members.contains(ix)) else {
                continue;
            };
            let members = std::mem::take(&mut self.groups[at]);
            self.joined[at] = self.join(&members, &mut changed);
            self.groups[at] = members;
        }
        TranscriptChange {
            reset: false,
            changed,
        }
    }

    fn rejoin(&mut self, reset: bool) -> TranscriptChange {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut root_group: HashMap<&str, usize> = HashMap::new();
        for (i, slot) in self.slots.iter().enumerate() {
            let Some(entry) = &slot.entry else { continue };
            match entry
                .continuation_of
                .as_deref()
                .and_then(|root| root_group.get(root))
            {
                Some(&group) => groups[group].push(i),
                None => {
                    if entry.continuation_of.is_none() {
                        root_group.insert(entry.id.as_str(), groups.len());
                    }
                    groups.push(vec![i]);
                }
            }
        }

        let mut changed = Vec::new();
        self.joined = groups
            .iter()
            .map(|members| self.join(members, &mut changed))
            .collect();
        self.groups = groups;
        if self.by_root.len() != self.joined.len() {
            let roots: HashSet<&ContainerID> = self
                .groups
                .iter()
                .map(|members| &self.slots[members[0]].cid)
                .collect();
            self.by_root.retain(|root, _| roots.contains(root));
        }
        TranscriptChange { reset, changed }
    }

    fn join(&mut self, members: &[usize], changed: &mut Vec<String>) -> Arc<Entry> {
        let root = &self.slots[members[0]];
        let sig: Vec<u64> = members.iter().map(|&i| self.slots[i].raw_rev).collect();
        let previous = self.by_root.get(&root.cid);
        if let Some((old_sig, entry)) = previous
            && *old_sig == sig
        {
            return entry.clone();
        }
        let root_entry = root.entry.as_ref().expect("grouped by its entry");
        let message = if members.len() == 1 {
            root_entry.clone()
        } else {
            let mut message = (**root_entry).clone();
            for &i in &members[1..] {
                if let Some(part) = self.slots[i].entry.as_ref() {
                    message.parts.extend(part.parts.iter().cloned());
                    if part.duration_ms.is_some() {
                        message.duration_ms = part.duration_ms;
                    }
                }
            }
            Arc::new(message)
        };
        self.next_rev += 1;
        changed.push(message.id.clone());
        let entry = Arc::new(Entry {
            id: message.id.clone(),
            rev: self.next_rev,
            append: previous.and_then(|(_, before)| append_hint(before, &message)),
            message,
            echo: None,
        });
        self.by_root.insert(root.cid.clone(), (sig, entry.clone()));
        entry
    }
}

fn append_hint(prev: &Entry, next: &SessionMessageEntry) -> Option<AppendHint> {
    let old = &prev.message;
    if old.id != next.id
        || old.role != next.role
        || old.created_at != next.created_at
        || old.device_id != next.device_id
        || old.status != next.status
        || old.duration_ms != next.duration_ms
        || old.parts.len() != next.parts.len()
    {
        return None;
    }
    let mut grown = None;
    for (ix, (a, b)) in old.parts.iter().zip(&next.parts).enumerate() {
        if a == b {
            continue;
        }
        let ok = match (a, b) {
            (MessagePart::Text { id: ia, text: ta }, MessagePart::Text { id: ib, text: tb })
            | (
                MessagePart::Reasoning { id: ia, text: ta },
                MessagePart::Reasoning { id: ib, text: tb },
            ) => ia == ib && tb.len() > ta.len() && tb.starts_with(ta.as_str()),
            _ => false,
        };
        if !ok || grown.is_some() {
            return None;
        }
        grown = Some(ix);
    }
    let part_index = grown?;
    let base_rev = match prev.append {
        Some(hint) if hint.part_index == part_index => hint.base_rev,
        _ => prev.rev,
    };
    Some(AppendHint {
        base_rev,
        part_index,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use zeron_doc::{MessageRole, MessageStatus, SegmentWriter, SessionDoc};

    use super::*;

    fn user(id: &str, text: &str) -> SessionMessageEntry {
        SessionMessageEntry {
            id: id.into(),
            role: MessageRole::User,
            parts: vec![MessagePart::Text {
                id: "t0".into(),
                text: text.into(),
            }],
            created_at: 1,
            device_id: "phone".into(),
            status: Some(MessageStatus::Complete),
            continuation_of: None,
            duration_ms: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
        }
    }

    struct Rig {
        doc: SessionDoc,
        dirty: Arc<Mutex<Dirty>>,
        _sub: loro::Subscription,
        tracker: Tracker,
    }

    impl Rig {
        fn new() -> Self {
            let doc = SessionDoc::init("chat").unwrap();
            let dirty = Arc::new(Mutex::new(Dirty::default()));
            let sink = dirty.clone();
            let sub = doc.doc().subscribe_root(Arc::new(move |event| {
                sink.lock().unwrap().observe(&event);
            }));
            Self {
                doc,
                dirty,
                _sub: sub,
                tracker: Tracker::new(),
            }
        }

        fn refresh(&mut self) -> Option<TranscriptChange> {
            let dirty = std::mem::take(&mut *self.dirty.lock().unwrap());
            self.tracker.refresh(self.doc.doc(), &dirty)
        }
    }

    #[test]
    fn streaming_redecodes_only_the_live_entry() {
        let mut rig = Rig::new();
        for i in 0..50 {
            rig.doc
                .push_message(&user(&format!("u{i}"), "hello"))
                .unwrap();
        }
        let first = rig.refresh().unwrap();
        assert!(first.reset);
        assert_eq!(rig.tracker.entries().len(), 50);
        let before: Vec<Arc<Entry>> = rig.tracker.entries().to_vec();
        let decodes = rig.tracker.decodes;

        let mut state = SegmentWriter::begin(&rig.doc, "a1", "host", 2)
            .unwrap()
            .into_state();
        rig.refresh().unwrap();
        let mut text = String::new();
        for word in ["streaming ", "one ", "word ", "at ", "a ", "time"] {
            text.push_str(word);
            let mut writer = SegmentWriter::resume(&rig.doc, state.0, state.1);
            writer
                .sync(&[MessagePart::Text {
                    id: "p0".into(),
                    text: text.clone(),
                }])
                .unwrap();
            state = writer.into_state();
            let change = rig.refresh().unwrap();
            assert_eq!(change.changed, vec!["a1".to_owned()]);
        }
        assert_eq!(rig.tracker.decodes - decodes, 1 + 6);
        for (old, new) in before.iter().zip(rig.tracker.entries()) {
            assert!(Arc::ptr_eq(old, new));
        }
        let live = rig.tracker.entries().last().unwrap();
        let hint = live.append.expect("text growth is an append");
        assert_eq!(hint.part_index, 0);
    }

    /// The phone's way: the host writes, and its changes arrive as an import.
    #[test]
    fn a_touched_message_reads_as_a_whole_decode_reads_it() {
        let host = SessionDoc::init("chat").unwrap();
        let mut rig = Rig::new();
        let mut sync = |host: &SessionDoc, what: &str| {
            let seen = rig.doc.doc().oplog_vv();
            rig.doc
                .doc()
                .import(&host.doc().export(loro::ExportMode::updates(&seen)).unwrap())
                .unwrap();
            let parts = rig.tracker.decoded_parts;
            rig.refresh();
            let mut whole = Tracker::new();
            whole.refresh(rig.doc.doc(), &Dirty::all());
            let messages = |tracker: &Tracker| {
                tracker
                    .entries()
                    .iter()
                    .map(|e| e.message.clone())
                    .collect::<Vec<_>>()
            };
            assert_eq!(messages(&rig.tracker), messages(&whole), "{what}");
            rig.tracker.decoded_parts - parts
        };
        let mut state = SegmentWriter::begin(&host, "a1", "host", 2)
            .unwrap()
            .into_state();
        let part = |id: &str, text: &str| MessagePart::Text {
            id: id.into(),
            text: text.into(),
        };
        let mut parts: Vec<MessagePart> = (0..6).map(|i| part(&format!("p{i}"), "one")).collect();
        let mut write = |parts: &[MessagePart]| {
            let mut writer = SegmentWriter::resume(&host, state.0, std::mem::take(&mut state.1));
            writer.sync(parts).unwrap();
            state = writer.into_state();
        };
        write(&parts);
        assert_eq!(sync(&host, "the first copy"), 6);
        for (at, what) in [(5, "the newest part grows"), (0, "the oldest part grows")] {
            parts[at] = part(&format!("p{at}"), "one two");
            write(&parts);
            assert_eq!(sync(&host, what), 1);
        }
        parts[2] = part("p2", "another text");
        parts.push(MessagePart::Error {
            id: "p6".into(),
            message: "it broke".into(),
        });
        write(&parts);
        assert_eq!(sync(&host, "one part changes and one is added"), 2);

        let raw = || match host.doc().get_list("messages").get(0) {
            Some(ValueOrContainer::Container(Container::Map(message))) => {
                match message.get("parts") {
                    Some(ValueOrContainer::Container(Container::List(parts))) => (message, parts),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        };
        let (message, list) = raw();
        let place = |at: usize, id: &str| {
            let map = list.insert_container(at, LoroMap::new()).unwrap();
            map.insert("id", id).unwrap();
            map.insert("kind", "error").unwrap();
            map.insert("message", "moved").unwrap();
            map
        };
        list.delete(3, 1).unwrap();
        host.commit();
        assert_eq!(sync(&host, "a part is deleted"), 0);
        list.delete(5, 1).unwrap();
        let moved = place(0, "p6");
        host.commit();
        assert_eq!(sync(&host, "the last part moves to the front"), 1);
        moved.insert("message", 7).unwrap();
        moved.delete("id").unwrap();
        host.commit();
        sync(&host, "a part is damaged");
        place(0, "p7");
        host.commit();
        sync(&host, "a part is added before the damaged one");
        list.delete(1, 1).unwrap();
        host.commit();
        sync(&host, "the damaged part goes");
        message.insert("status", "complete").unwrap();
        host.commit();
        sync(&host, "the message ends");
        place(1, "p8");
        host.commit();
        sync(&host, "a part is added after the end");
    }

    #[test]
    fn continuations_join_onto_their_root() {
        let mut rig = Rig::new();
        rig.doc.push_message(&user("root", "a")).unwrap();
        let mut cont = user("c1", "b");
        cont.continuation_of = Some("root".into());
        rig.doc.push_message(&cont).unwrap();
        rig.refresh();
        let entries = rig.tracker.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message.parts.len(), 2);
        assert!(rig.tracker.contains_id("c1"));

        let Some(ValueOrContainer::Container(Container::Map(second))) =
            rig.doc.doc().get_list("messages").get(1)
        else {
            unreachable!();
        };
        second.insert("durationMs", 5).unwrap();
        rig.doc.commit();
        rig.refresh();
        assert_eq!(
            rig.tracker.entries().len(),
            1,
            "a change in the second half stays in the joined message"
        );
        assert_eq!(rig.tracker.entries()[0].message.duration_ms, Some(5));
        second.insert("continuationOf", "elsewhere").unwrap();
        rig.doc.commit();
        rig.refresh();
        assert_eq!(
            rig.tracker.entries().len(),
            2,
            "it no longer continues that message"
        );
    }
}
