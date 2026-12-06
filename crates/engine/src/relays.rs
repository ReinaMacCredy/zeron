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

    pub fn take_cut_off(&mut self) -> HashMap<String, Vec<Relay>> {
        std::mem::take(&mut self.cut_off)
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

    pub fn dropped(&mut self, chat: &str, row: &str) -> Option<Relay> {
        let all = self.live.get_mut(chat)?;
        let at = all.iter().position(|r| r.row == row && !r.taken)?;
        let relay = all.remove(at);
        if all.is_empty() {
            self.live.remove(chat);
        }
        Some(relay)
    }

    pub fn delivered(&mut self, chat: &str, spawn: &str) -> Option<Relay> {
        let all = self.live.get_mut(chat)?;
        let at = all.iter().position(|r| r.taken && r.spawn == spawn)?;
        let relay = all.remove(at);
        if all.is_empty() {
            self.live.remove(chat);
        }
        Some(relay)
    }

    pub fn turn_ended(&mut self, chat: &str) -> Vec<Relay> {
        let Some(all) = self.live.get_mut(chat) else {
            return Vec::new();
        };
        let (missed, waiting): (Vec<Relay>, Vec<Relay>) =
            std::mem::take(all).into_iter().partition(|r| r.taken);
        if waiting.is_empty() {
            self.live.remove(chat);
        } else {
            *all = waiting;
        }
        missed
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
            relays.delivered("lead", "spawn-a"),
            None,
            "still in the lead's queue"
        );
        assert!(
            relays.turn_ended("lead").is_empty(),
            "a turn that never took it does not fail it"
        );
        relays.taken("lead", "r1");
        assert_eq!(relays.delivered("lead", "spawn-b"), None);
        assert_eq!(
            relays.delivered("lead", "spawn-a").map(|r| r.row),
            Some("r1".into())
        );
        relays.taken("lead", "r2");
        relays.untaken("lead", "r2");
        assert!(
            relays.turn_ended("lead").is_empty(),
            "a dispatch that failed gave it back"
        );
        relays.taken("lead", "r2");
        let missed = relays.turn_ended("lead");
        assert_eq!(
            missed
                .iter()
                .map(|r| (r.row.as_str(), r.text.as_str()))
                .collect::<Vec<_>>(),
            [("r2", "And sort them.")]
        );
        assert!(relays.live.is_empty());
        relays.expect("lead", "r3", "spawn-a", "Stop there.");
        assert!(relays.expects("lead", "r3"));
        assert_eq!(
            relays.dropped("lead", "r3").map(|r| r.text),
            Some("Stop there.".into())
        );
        assert!(!relays.expects("lead", "r3") && relays.live.is_empty());
    }
}
