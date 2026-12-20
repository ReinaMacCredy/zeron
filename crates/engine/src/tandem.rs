//! Tandem mode's hand-offs for the chats this engine hosts: whose turn it is
//! in each chat's pair, and which row the queue owes once a turn ends.

use std::collections::HashMap;
use std::sync::Mutex;

use zeron_proto::tandem::{HANDOFF_TOOL, MAX_HANDOFFS, RETURN_TOOL, TandemLeg, TandemStart};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub plan: String,
    pub replan_if: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Back {
    pub why: Option<String>,
    pub report: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hop {
    Run(Plan),
    Back(Back),
}

#[derive(Default)]
struct Pair {
    executing: bool,
    plan: Option<Plan>,
    back: Option<Back>,
    owed: Option<Hop>,
    /// A hop left the queue's hands and its turn has not started yet.
    passing: bool,
    handoffs: u32,
    dropped: bool,
    /// A row on its way to the agent that the person did not write.
    zerons: Option<String>,
    /// The planner's full note, as its context still holds it.
    told: Option<String>,
    shown: Shown,
    due: Option<TandemStart>,
}

/// What the chat's transcript last said of the mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Shown {
    /// The transcript itself tells.
    #[default]
    Unread,
    Off,
    On(TandemStart),
}

#[derive(Default)]
pub(crate) struct TandemRuns(Mutex<HashMap<String, Pair>>);

impl TandemRuns {
    fn with<R>(&self, chat_id: &str, edit: impl FnOnce(&mut Pair) -> R) -> R {
        let mut pairs = self.0.lock().unwrap_or_else(|e| e.into_inner());
        edit(pairs.entry(chat_id.to_owned()).or_default())
    }

    fn peek<R>(&self, chat_id: &str, read: impl FnOnce(&mut Pair) -> R) -> Option<R> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(chat_id)
            .map(read)
    }

    /// A message reaches the chat's agent. `leg` is a hand-off row's; anyone
    /// else's message goes to the planner and starts the count again.
    pub fn message(&self, chat_id: &str, leg: Option<TandemLeg>) {
        self.with(chat_id, |pair| {
            pair.executing = leg == Some(TandemLeg::Executor);
            pair.back = None;
            pair.dropped |= matches!(pair.owed.take(), Some(Hop::Run(_)));
            pair.passing = false;
            if leg.is_none() {
                pair.handoffs = 0;
                pair.dropped |= pair.plan.take().is_some();
            }
        });
    }

    /// The person's message is on its way into the planner's live turn, ahead of any plan not yet run.
    pub fn person_first(&self, chat_id: &str) {
        self.peek(chat_id, |pair| {
            pair.handoffs = 0;
            pair.dropped |=
                pair.plan.take().is_some() || matches!(pair.owed.take(), Some(Hop::Run(_)));
        });
    }

    /// Marks the row `id` as Zeron's or another chat's: it reaches the planner without starting the count again.
    pub fn zeron_row(&self, chat_id: &str, id: &str) {
        self.peek(chat_id, |pair| pair.zerons = Some(id.to_owned()));
    }

    pub fn take_zeron_row(&self, chat_id: &str, id: &str) -> bool {
        self.peek(chat_id, |pair| {
            let marked = pair.zerons.as_deref() == Some(id);
            if marked {
                pair.zerons = None;
            }
            marked
        })
        .unwrap_or(false)
    }

    /// Whether a plan was dropped since this was last asked: a newer message reached the planner first.
    pub fn take_dropped(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| std::mem::take(&mut pair.dropped))
            .unwrap_or(false)
    }

    /// Whether the planner still has `note` in its context; it does from now on.
    pub fn tell(&self, chat_id: &str, note: &str) -> bool {
        self.with(chat_id, |pair| {
            let known = pair.told.as_deref() == Some(note);
            if !known {
                pair.told = Some(note.to_owned());
            }
            known
        })
    }

    /// A message brings the planner its part. The transcript says so once the reply begins,
    /// unless `read`, what it said last, is the same.
    pub fn starts(
        &self,
        chat_id: &str,
        start: TandemStart,
        read: impl FnOnce() -> Option<TandemStart>,
    ) {
        let said = match self.with(chat_id, |pair| pair.shown.clone()) {
            Shown::Unread => read(),
            Shown::Off => None,
            Shown::On(said) => Some(said),
        };
        self.with(chat_id, |pair| {
            if said.as_ref() != Some(&start) {
                pair.due = Some(start.clone());
            }
            pair.shown = Shown::On(start);
        });
    }

    /// The line the reply now beginning goes under.
    pub fn take_start(&self, chat_id: &str) -> Option<TandemStart> {
        self.peek(chat_id, |pair| pair.due.take()).flatten()
    }

    pub fn off(&self, chat_id: &str) {
        self.peek(chat_id, |pair| {
            pair.shown = Shown::Off;
            pair.due = None;
        });
    }

    /// The transcript was cut back.
    pub fn reread(&self, chat_id: &str) {
        self.peek(chat_id, |pair| {
            pair.shown = Shown::Unread;
            pair.due = None;
        });
    }

    /// The planner's context lost its note, or it no longer holds. Whether there was one.
    pub fn untell(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| pair.told.take().is_some())
            .unwrap_or(false)
    }

    /// Counts a hand-off the planner asks for, or says why it cannot have one.
    pub fn admit(&self, chat_id: &str) -> Result<(), String> {
        self.with(chat_id, |pair| {
            if pair.executing {
                return Err(format!(
                    "You are the executor in this chat: {RETURN_TOOL} hands the work back to the planner."
                ));
            }
            if pair.handoffs >= MAX_HANDOFFS {
                return Err(format!(
                    "This message has used its {MAX_HANDOFFS} hand-offs. Tell the person where the work stands instead."
                ));
            }
            pair.handoffs += 1;
            Ok(())
        })
    }

    /// The plan the executor gets in this chat once the planner's turn ends.
    pub fn hand_off(&self, chat_id: &str, plan: Plan) -> Result<bool, String> {
        // A plan that replaces one not yet run is the same hand-off.
        if self
            .peek(chat_id, |pair| pair.plan.is_none())
            .unwrap_or(true)
        {
            self.admit(chat_id)?;
        }
        Ok(self.with(chat_id, |pair| pair.plan.replace(plan).is_some()))
    }

    pub fn hand_back(&self, chat_id: &str, back: Back) -> Result<(), String> {
        self.with(chat_id, |pair| {
            if !pair.executing {
                return Err(format!(
                    "You are the planner in this chat, so there is nothing to hand back: {HANDOFF_TOOL} sends a plan to the executor."
                ));
            }
            pair.back = Some(back);
            Ok(())
        })
    }

    /// A turn that did not complete (stopped, failed) passes nothing on.
    pub fn turn_ended(&self, chat_id: &str, completed: bool) {
        self.peek(chat_id, |pair| {
            let (was_executing, plan, back) = (pair.executing, pair.plan.take(), pair.back.take());
            pair.executing = false;
            pair.owed = match (completed, was_executing, plan) {
                (true, true, _) => Some(Hop::Back(back.unwrap_or_default())),
                (true, false, Some(plan)) => Some(Hop::Run(plan)),
                _ => None,
            };
        });
    }

    /// Whether the plan now handed off is the first since the person's message, or a later one.
    pub fn revised(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| pair.handoffs > 1)
            .unwrap_or(false)
    }

    pub fn executing(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| pair.executing).unwrap_or(false)
    }

    pub fn owes(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| pair.owed.is_some())
            .unwrap_or(false)
    }

    /// Whether the chat is between two turns of one piece of work, so the turn that just ended is not its end.
    pub fn holds(&self, chat_id: &str) -> bool {
        self.peek(chat_id, |pair| pair.owed.is_some() || pair.passing)
            .unwrap_or(false)
    }

    pub fn take(&self, chat_id: &str) -> Option<Hop> {
        self.peek(chat_id, |pair| {
            let hop = pair.owed.take();
            pair.passing = hop.is_some();
            hop
        })
        .flatten()
    }

    /// A hop that gave way to a message already waiting in the queue.
    pub fn gave_way(&self, chat_id: &str, hop: &Hop) {
        self.with(chat_id, |pair| {
            pair.passing = false;
            pair.dropped |= matches!(hop, Hop::Run(_));
        });
    }

    /// A hop that will not run: the chat left Tandem, or its row could not start. `plan` when it carried one.
    pub fn stalled(&self, chat_id: &str, plan: bool) {
        self.peek(chat_id, |pair| {
            pair.executing = false;
            pair.passing = false;
            pair.dropped |= plan || matches!(pair.owed.take(), Some(Hop::Run(_)));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(text: &str) -> Plan {
        Plan {
            plan: text.into(),
            replan_if: None,
        }
    }

    #[test]
    fn a_plan_goes_out_when_the_planners_turn_ends_and_the_executors_end_comes_back() {
        let runs = TandemRuns::default();
        runs.message("c", None);
        assert_eq!(runs.hand_off("c", plan("one")), Ok(false));
        assert!(
            !runs.owes("c"),
            "nothing is owed while the planner's turn runs"
        );
        runs.turn_ended("c", true);
        assert_eq!(runs.take("c"), Some(Hop::Run(plan("one"))));

        runs.message("c", Some(TandemLeg::Executor));
        assert!(
            runs.hand_off("c", plan("two")).is_err(),
            "the executor plans nothing"
        );
        runs.turn_ended("c", true);
        assert_eq!(
            runs.take("c"),
            Some(Hop::Back(Back::default())),
            "an executor that only ends its turn still hands back"
        );

        runs.message("c", Some(TandemLeg::Planner));
        assert!(runs.hand_back("c", Back::default()).is_err());
        runs.turn_ended("c", true);
        assert_eq!(
            runs.take("c"),
            None,
            "a planner that hands nothing off ends the run"
        );
    }

    #[test]
    fn a_stopped_turn_and_a_newer_message_pass_nothing_on() {
        let runs = TandemRuns::default();
        runs.message("c", None);
        runs.hand_off("c", plan("one")).unwrap();
        runs.turn_ended("c", false);
        assert_eq!(runs.take("c"), None);

        runs.hand_off("c", plan("two")).unwrap();
        runs.message("c", None);
        assert!(
            runs.take_dropped("c"),
            "the planner is told its plan was dropped"
        );
        assert!(!runs.take_dropped("c"));

        runs.hand_off("c", plan("three")).unwrap();
        runs.hand_off("c", plan("four")).unwrap();
        assert!(
            !runs.revised("c"),
            "a plan replaced before it ran is one hand-off"
        );
        runs.person_first("c");
        assert!(
            runs.take_dropped("c"),
            "a steered message drops the plan too"
        );
        runs.hand_off("c", plan("five")).unwrap();
        runs.turn_ended("c", true);
        runs.message("c", Some(TandemLeg::Planner));
        assert!(
            runs.take_dropped("c"),
            "so does a wake that got in before the plan ran"
        );

        runs.hand_off("c", plan("six")).unwrap();
        runs.turn_ended("c", true);
        runs.take("c");
        assert!(runs.holds("c"));
        runs.stalled("c", true);
        assert!(
            !runs.holds("c") && runs.take_dropped("c"),
            "a hop that cannot start holds nothing"
        );
        runs.turn_ended("c", true);
        assert_eq!(runs.take("c"), None);

        runs.message("c", Some(TandemLeg::Executor));
        runs.hand_back(
            "c",
            Back {
                why: Some("tests fail".into()),
                report: None,
            },
        )
        .unwrap();
        runs.message("c", None);
        runs.turn_ended("c", true);
        assert_eq!(
            runs.take("c"),
            None,
            "the person's message took the turn to the planner"
        );
    }

    #[test]
    fn one_message_gets_a_bounded_number_of_hand_offs() {
        let runs = TandemRuns::default();
        runs.message("c", None);
        for _ in 0..MAX_HANDOFFS {
            runs.hand_off("c", plan("p")).unwrap();
            runs.turn_ended("c", true);
            runs.take("c");
            runs.message("c", Some(TandemLeg::Executor));
            runs.turn_ended("c", true);
            runs.take("c");
            runs.message("c", Some(TandemLeg::Planner));
        }
        assert!(runs.hand_off("c", plan("p")).is_err());
        runs.message("c", None);
        assert!(
            runs.hand_off("c", plan("p")).is_ok(),
            "the person's next message starts the count again"
        );
    }
}
