//! What clearing a sidebar group, or the Settled shelf, puts away.

use std::collections::{HashMap, HashSet};

use crate::SidebarSection;
use crate::threads::{Relation, WorksFor};

const OPENED: &str = "opened:";

/// A chat as a clearing reads it. Archived and system chats are left out of the list.
#[derive(Debug, Clone, Copy)]
pub struct Standing<'a> {
    pub id: &'a str,
    /// The chat it is deleted with.
    goes_with: Option<&'a str>,
    /// The person's own, in no list but that chat's.
    aside: bool,
    /// Its turn runs or asks, or it waits on work that will wake it.
    working: bool,
}

impl<'a> Standing<'a> {
    pub fn new(id: &'a str, relation: Option<Relation<'a>>, working: bool) -> Self {
        let with = relation.filter(|relation| relation.goes_with);
        Self {
            id,
            goes_with: with.map(|relation| relation.from),
            aside: with.is_some_and(|relation| relation.works_for == WorksFor::Person),
            working,
        }
    }
}

/// Threads put away together, and the groups that go once they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Load {
    /// Threads the sidebar lists; what goes with one is not counted.
    pub threads: u32,
    pub chat_ids: Vec<String>,
    pub section_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClearOut {
    /// The chat that heads the group, which stays; none in a group the person made.
    pub main: Option<String>,
    pub all: Load,
    /// Without the threads still working and those over them: archiving a chat stops what works for it.
    pub idle: Load,
    /// What to stop before `all` goes.
    pub stop: Vec<String>,
}

struct Thread<'a> {
    id: &'a str,
    under: Vec<&'a str>,
    section: Option<&'a str>,
    working: bool,
}

struct Lists<'a> {
    chats: HashMap<&'a str, Standing<'a>>,
    with: HashMap<&'a str, Vec<&'a str>>,
    sections: HashMap<&'a str, &'a SidebarSection>,
    /// In a group of their own or pinned: they stay when the chat they go with leaves.
    placed: HashSet<&'a str>,
}

impl<'a> Lists<'a> {
    fn new(chats: &[Standing<'a>], sections: &'a [SidebarSection], pinned: &'a [String]) -> Self {
        let mut with: HashMap<&str, Vec<&str>> = HashMap::new();
        for chat in chats {
            if let Some(lead) = chat.goes_with {
                with.entry(lead).or_default().push(chat.id);
            }
        }
        Self {
            chats: chats.iter().map(|chat| (chat.id, *chat)).collect(),
            with,
            sections: sections
                .iter()
                .map(|section| (section.id.as_str(), section))
                .collect(),
            placed: sections
                .iter()
                .flat_map(|section| &section.session_ids)
                .chain(pinned)
                .map(String::as_str)
                .collect(),
        }
    }

    fn members(&self, section: &str) -> impl Iterator<Item = &'a str> + '_ {
        let ids = self
            .sections
            .get(section)
            .map(|section| section.session_ids.as_slice())
            .unwrap_or_default();
        ids.iter()
            .map(String::as_str)
            .filter(|id| self.chats.get(id).is_some_and(|chat| !chat.aside))
    }

    /// `id`, then every thread listed under it; whether any of them works.
    fn take(&self, id: &'a str, seen: &mut HashSet<&'a str>, out: &mut Vec<Thread<'a>>) -> bool {
        if !seen.insert(id) {
            return false;
        }
        let mut thread = Thread {
            id,
            under: Vec::new(),
            section: None,
            working: self.chats[id].working,
        };
        let mut leads = vec![id];
        while let Some(lead) = leads.pop() {
            for &under in self.with.get(lead).into_iter().flatten() {
                let chat = self.chats[under];
                if (chat.aside || !self.placed.contains(under)) && seen.insert(under) {
                    thread.working |= chat.working;
                    thread.under.push(under);
                    leads.push(under);
                }
            }
        }
        if let Some((&own, _)) = self
            .sections
            .get_key_value(format!("{OPENED}{id}").as_str())
        {
            thread.section = Some(own);
            for member in self.members(own) {
                thread.working |= self.take(member, seen, out);
            }
        }
        let working = thread.working;
        out.push(thread);
        working
    }
}

fn load(threads: &[Thread], section: Option<&str>) -> Load {
    Load {
        threads: threads.len() as u32,
        chat_ids: threads
            .iter()
            .flat_map(|thread| std::iter::once(thread.id).chain(thread.under.iter().copied()))
            .map(str::to_owned)
            .collect(),
        section_ids: section
            .into_iter()
            .chain(threads.iter().filter_map(|thread| thread.section))
            .map(str::to_owned)
            .collect(),
    }
}

/// The group `section`, its main thread left standing.
pub fn group(
    section: &str,
    chats: &[Standing],
    sections: &[SidebarSection],
    pinned: &[String],
) -> ClearOut {
    let lists = Lists::new(chats, sections, pinned);
    let main = section
        .strip_prefix(OPENED)
        .and_then(|lead| lists.chats.get(lead))
        .map(|chat| chat.id);
    let mut seen: HashSet<&str> = main.into_iter().collect();
    let mut threads = Vec::new();
    for id in lists.members(section) {
        lists.take(id, &mut seen, &mut threads);
    }
    let all = load(&threads, Some(section));
    let stop = all
        .chat_ids
        .iter()
        .filter(|id| lists.chats[id.as_str()].working)
        .cloned()
        .collect();
    let (working, idle): (Vec<_>, Vec<_>) = threads.into_iter().partition(|thread| thread.working);
    ClearOut {
        main: main.map(str::to_owned),
        all,
        idle: load(&idle, working.is_empty().then_some(section)),
        stop,
    }
}

/// The threads `ids` off the Settled shelf; one with work under way anywhere under it stays.
pub fn settled(
    ids: &[String],
    chats: &[Standing],
    sections: &[SidebarSection],
    pinned: &[String],
) -> Load {
    let lists = Lists::new(chats, sections, pinned);
    let mut seen = HashSet::new();
    let mut idle = Vec::new();
    for (&id, _) in ids
        .iter()
        .filter_map(|id| lists.chats.get_key_value(id.as_str()))
    {
        let mut threads = Vec::new();
        if !lists.take(id, &mut seen, &mut threads) {
            idle.append(&mut threads);
        }
    }
    load(&idle, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::threads::StartedWith;

    fn under(from: &str, works_for: WorksFor, goes_with: bool) -> Option<Relation<'_>> {
        Some(Relation {
            from,
            works_for,
            goes_with,
            started_with: StartedWith::Nothing,
            by_agent: true,
            taken: false,
        })
    }

    fn section(id: &str, chats: &[&str]) -> SidebarSection {
        SidebarSection {
            id: id.into(),
            name: id.into(),
            session_ids: chats.iter().map(|id| id.to_string()).collect(),
            collapsed: false,
            pinned: false,
        }
    }

    #[test]
    fn a_group_is_cleared_down_to_its_main_thread() {
        let lead =
            |id, from, working| Standing::new(id, under(from, WorksFor::Lead, true), working);
        let chats = [
            Standing::new("main", None, true),
            Standing::new("note", under("main", WorksFor::Person, true), false),
            Standing::new("opened", under("main", WorksFor::Person, false), false),
            lead("a", "main", false),
            lead("a-hidden", "a", false),
            lead("a-pinned", "a", false),
            Standing::new("a-note", under("a", WorksFor::Person, true), false),
            lead("b", "main", false),
            lead("b-works", "b", true),
            Standing::new("elsewhere", None, false),
        ];
        let sections = [
            section(
                "opened:main",
                &["main", "note", "opened", "a", "b", "archived"],
            ),
            section("opened:b", &["b-works"]),
            section("mine", &["elsewhere"]),
        ];
        let out = group("opened:main", &chats, &sections, &["a-pinned".into()]);
        assert_eq!(out.main.as_deref(), Some("main"));
        assert_eq!(out.all.threads, 4);
        assert_eq!(
            out.all.chat_ids,
            ["opened", "a", "a-hidden", "a-note", "b-works", "b"]
        );
        assert_eq!(out.all.section_ids, ["opened:main", "opened:b"]);
        assert_eq!(out.stop, ["b-works"]);
        // "b" waits for what works under it, so both stay, and so does the group.
        assert_eq!(out.idle.threads, 2);
        assert_eq!(out.idle.chat_ids, ["opened", "a", "a-hidden", "a-note"]);
        assert!(out.idle.section_ids.is_empty());

        let own = group("mine", &chats, &sections, &[]);
        assert_eq!(
            (own.main, own.all.threads, own.all == own.idle),
            (None, 1, true)
        );
        assert_eq!(own.all.section_ids, ["mine"]);

        let shelf = settled(
            &["a".into(), "b".into(), "gone".into()],
            &chats,
            &sections,
            &[],
        );
        assert_eq!(shelf.chat_ids, ["a", "a-hidden", "a-pinned", "a-note"]);
        assert_eq!((shelf.threads, shelf.section_ids.len()), (1, 0));
    }
}
