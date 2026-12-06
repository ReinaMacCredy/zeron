use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Relay {
    pub row: String,
    pub spawn: String,
    pub text: String,
    taken: bool,
}

#[derive(Default, Clone, PartialEq)]
pub(crate) struct Relays {
    live: HashMap<String, Vec<Relay>>,
    cut_off: HashMap<String, Vec<Relay>>,
}

impl Relays {
    pub fn restored(saved: HashMap<String, Vec<Relay>>) -> Self {
        Self {
            live: HashMap::new(),
            cut_off: saved,
        }
    }

    pub fn saved(&self) -> HashMap<String, Vec<Relay>> {
        let mut all = self.cut_off.clone();
        for (chat, relays) in &self.live {
            all.entry(chat.clone())
                .or_default()
                .extend(relays.iter().cloned());
        }
        all
    }

    pub fn cut_off(&self) -> Vec<(String, Relay)> {
        self.cut_off
            .iter()
            .flat_map(|(chat, relays)| relays.iter().map(|r| (chat.clone(), r.clone())))
            .collect()
    }

    pub fn forget_cut_off(&mut self, chat: &str, row: &str) {
        forget(&mut self.cut_off, chat, row);
    }

    pub fn expect(&mut self, chat: &str, row: &str, spawn: &str, text: &str) {
        self.live.entry(chat.to_owned()).or_default().push(Relay {
            row: row.to_owned(),
            spawn: spawn.to_owned(),
            text: text.to_owned(),
            taken: false,
        });
    }

    pub fn taken(&mut self, chat: &str, row: &str) {
        self.mark(chat, row, true);
    }

    pub fn untaken(&mut self, chat: &str, row: &str) {
        self.mark(chat, row, false);
    }

    fn mark(&mut self, chat: &str, row: &str, taken: bool) {
        if let Some(relay) = self
            .live
            .get_mut(chat)
            .and_then(|all| all.iter_mut().find(|r| r.row == row))
        {
            relay.taken = taken;
        }
    }

    pub fn expects(&self, chat: &str, row: &str) -> bool {
        self.live
            .get(chat)
            .is_some_and(|all| all.iter().any(|r| r.row == row))
    }

    pub fn waiting(&self, chat: &str, row: &str) -> Option<Relay> {
        self.live
            .get(chat)?
            .iter()
            .find(|r| r.row == row && !r.taken)
            .cloned()
    }

    pub fn delivered(&self, chat: &str, spawn: &str, sent: &str) -> Option<Relay> {
        let taken: Vec<&Relay> = self
            .live
            .get(chat)?
            .iter()
            .filter(|r| r.taken && r.spawn == spawn)
            .collect();
        taken
            .iter()
            .find(|r| r.text.trim() == sent.trim())
            .or(taken.first())
            .map(|r| (*r).clone())
    }

    pub fn missed(&self, chat: &str) -> Vec<Relay> {
        self.live
            .get(chat)
            .into_iter()
            .flatten()
            .filter(|r| r.taken)
            .cloned()
            .collect()
    }

    pub fn forget(&mut self, chat: &str, row: &str) {
        forget(&mut self.live, chat, row);
    }
}

fn forget(relays: &mut HashMap<String, Vec<Relay>>, chat: &str, row: &str) {
    if let Some(all) = relays.get_mut(chat) {
        all.retain(|r| r.row != row);
        if all.is_empty() {
            relays.remove(chat);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_is_claimed_by_the_lead_turn_that_carried_it() {
        let mut relays = Relays::default();
        relays.expect("lead", "r1", "spawn-a", "Use the Latin names.");
        relays.expect("lead", "r2", "spawn-a", "And sort them.");
        assert_eq!(
            relays.delivered("lead", "spawn-a", "Use the Latin names."),
            None,
            "still in the lead's queue"
        );
        assert!(
            relays.missed("lead").is_empty(),
            "a turn that never took it does not fail it"
        );
        relays.taken("lead", "r1");
        assert_eq!(
            relays.delivered("lead", "spawn-b", "Use the Latin names."),
            None
        );
        assert_eq!(
            relays
                .delivered("lead", "spawn-a", "Latin, please")
                .map(|r| r.row),
            Some("r1".into()),
            "words the lead reworded fall back to the first taken"
        );
        relays.forget("lead", "r1");
        relays.taken("lead", "r2");
        relays.untaken("lead", "r2");
        assert!(
            relays.missed("lead").is_empty(),
            "a dispatch that failed gave it back"
        );
        relays.taken("lead", "r2");
        assert_eq!(
            relays
                .missed("lead")
                .iter()
                .map(|r| (r.row.as_str(), r.text.as_str()))
                .collect::<Vec<_>>(),
            [("r2", "And sort them.")]
        );
        relays.forget("lead", "r2");
        assert!(relays.live.is_empty());
        relays.expect("lead", "r3", "spawn-a", "Stop there.");
        assert!(relays.expects("lead", "r3"));
        assert_eq!(
            relays.waiting("lead", "r3").map(|r| r.text),
            Some("Stop there.".into())
        );
        relays.taken("lead", "r3");
        assert_eq!(
            relays.waiting("lead", "r3"),
            None,
            "taken, no longer waiting"
        );
        relays.forget("lead", "r3");
        assert!(!relays.expects("lead", "r3") && relays.live.is_empty());
    }
}
