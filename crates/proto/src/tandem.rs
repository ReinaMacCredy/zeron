//! Tandem mode: a chat's own model plans, and a second model runs each plan.
//! Hand-offs happen between turns, as rows the engine queues.

use serde::{Deserialize, Serialize};

pub const HANDOFF_TOOL: &str = "tandem_handoff";
pub const RETURN_TOOL: &str = "tandem_return";

/// Hand-offs one message of the person's may start, so a pair that keeps
/// passing the work back and forth stops.
pub const MAX_HANDOFFS: u32 = 12;

const RUN_ROW: &str = "tandem-run-";
const BACK_ROW: &str = "tandem-back-";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TandemLeg {
    #[default]
    Planner,
    Executor,
}

/// The id of the row that opens `leg`'s turn; [`leg_of`] reads it back.
pub fn row_id(leg: TandemLeg, unique: &str) -> String {
    match leg {
        TandemLeg::Executor => format!("{RUN_ROW}{unique}"),
        TandemLeg::Planner => format!("{BACK_ROW}{unique}"),
    }
}

pub fn leg_of(message_id: &str) -> Option<TandemLeg> {
    if message_id.starts_with(RUN_ROW) {
        Some(TandemLeg::Executor)
    } else if message_id.starts_with(BACK_ROW) {
        Some(TandemLeg::Planner)
    } else {
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TandemAgent {
    pub harness: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl TandemAgent {
    fn name(&self) -> &str {
        self.model.as_deref().unwrap_or(&self.harness)
    }
}

/// What a hand-off's divider carries: who takes over, and the plan or report that went with it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TandemRecord {
    /// Who takes over.
    pub leg: TandemLeg,
    pub planner: TandemAgent,
    pub executor: TandemAgent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The plan handed over, or the report handed back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replan_if: Option<String>,
    /// The executor's own chat, when it does not share the planner's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl TandemRecord {
    /// The divider's words, for readers that do not know the record.
    pub fn label(&self) -> String {
        let (from, to) = match self.leg {
            TandemLeg::Executor => (&self.planner, &self.executor),
            TandemLeg::Planner => (&self.executor, &self.planner),
        };
        match self.why.as_deref().filter(|why| !why.is_empty()) {
            Some(why) => format!("{} \u{2192} {} \u{b7} {why}", from.name(), to.name()),
            None => format!("{} \u{2192} {}", from.name(), to.name()),
        }
    }
}

/// The line a chat shows once its planner has the mode's note: who plans, who runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TandemStart {
    pub planner: TandemAgent,
    pub executor: TandemAgent,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// [`HANDOFF_TOOL`] is switched off, so the planner works alone.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_handoff: bool,
}

impl TandemStart {
    /// The line's words, for readers that do not know the record.
    pub fn label(&self) -> String {
        if self.no_handoff {
            return "Tandem on \u{b7} cannot hand off, the tool is off".to_owned();
        }
        format!(
            "Tandem on \u{b7} {} plans, {} runs",
            self.planner.name(),
            self.executor.name()
        )
    }
}

/// What either tool answers in a chat without a pair: every chat that could have one lists them.
pub const MODE_OFF: &str = "Tandem mode is off in this chat, so there is no executor: go on in this chat as you would without the tool.";

pub const PLAN_READY: &str = "plan ready";
/// A later plan for the same message of the person's.
pub const PLAN_REVISED: &str = "plan revised";
pub const PLAN_DONE: &str = "finished";

/// What the planner reads once the mode is on; [`planner_reminder`] stands for it after that.
pub fn planner_note(executor: &str, own_chat: bool) -> String {
    let sees = if own_chat {
        " It works in a chat of its own and sees only the plan, not this conversation, so the plan has to stand alone."
    } else {
        ""
    };
    format!(
        "Tandem mode is on. You are the planner in this chat, and {executor} carries out the plans you hand it with the Zeron tool {HANDOFF_TOOL} (load it with your tool search if you do not see it).{sees} You read, run commands and change files yourself as in any chat, such as for a probe, a reproduction or a small fix; work that takes a plan is the executor's. To hand it over, call {HANDOFF_TOOL} with a complete plan (the steps in order, the files, how to check each step, and what should make the executor stop and hand back), then end your turn. The plan runs once your turn ends, with nobody approving it first, and the turn comes back to you when the executor finishes or stops. So a hand-off needs the person's go-ahead as an edit of your own does: a question, a review or an audit ends in your answer, and what it found waits until they ask for it. When nothing needs handing over, answer without calling it."
    )
}

/// What the planner reads with a message while [`planner_note`] is still in its context.
pub fn planner_reminder(executor: &str) -> String {
    format!(
        "Tandem mode is still on: you are the planner, and {executor} carries out what you hand over with {HANDOFF_TOOL}, once the person has asked for that work."
    )
}

/// Whose turn a compaction interrupted, as a fact for what it keeps.
pub fn compacted_line(executor: &str, executing: bool) -> String {
    let turn = if executing {
        format!(
            "{executor}, the executor, was carrying out the planner's plan; its turn ends with a report, or with {RETURN_TOOL} when the plan does not hold"
        )
    } else {
        format!(
            "the planner had the turn; {executor} carries out what it hands over with {HANDOFF_TOOL}"
        )
    };
    format!("Tandem mode was on: {turn}")
}

/// What the planner reads when [`HANDOFF_TOOL`] is switched off for the chat.
pub fn no_handoff_note(executor: &str) -> String {
    format!(
        "Tandem mode is on, but the tool {HANDOFF_TOOL} is switched off (Zeron's Settings > Tools, or this chat's agent profile), so {executor} cannot be given a plan. Work as in any chat, and tell the person once that Tandem cannot hand off until they turn the tool on."
    )
}

/// What the executor reads with the plan, in the planner's own chat.
pub fn executor_note() -> String {
    format!(
        "Tandem mode: you are now the executor, and the message above is the planner's plan. Do what it says and check your work the way it says; do not redesign it. If the plan turns out wrong, a step fails in a way it did not foresee, or you need a decision it does not cover, stop and call {RETURN_TOOL} with why and what you found, then end your turn. When every step is done, end your turn with a short report of what you did and how the checks went: it goes back to the planner."
    )
}

/// The plan as an executor in a chat of its own receives it.
pub fn child_task(plan: &str, replan_if: Option<&str>) -> String {
    let mut text = String::from(
        "You are the executor in a Tandem run. A planner in another chat wrote the plan below and reads your final reply. Do what the plan says and check your work the way it says; do not redesign it. If the plan turns out wrong, a step fails in a way it did not foresee, or you need a decision it does not cover, stop and say so in your reply instead of improvising. When every step is done, reply with a short report of what you did and how the checks went.\n\nPlan:\n",
    );
    text.push_str(plan.trim());
    if let Some(replan) = replan_if.map(str::trim).filter(|replan| !replan.is_empty()) {
        text.push_str("\n\nHand back if: ");
        text.push_str(replan);
    }
    text
}

/// The row that opens the executor's turn in the planner's chat.
pub fn run_text(plan: &str, replan_if: Option<&str>) -> String {
    let mut text = plan.trim().to_owned();
    if let Some(replan) = replan_if.map(str::trim).filter(|replan| !replan.is_empty()) {
        text.push_str("\n\nHand back if: ");
        text.push_str(replan);
    }
    text
}

/// The row that gives the planner its turn back.
pub fn back_text(why: Option<&str>, report: Option<&str>) -> String {
    let why = why.map(str::trim).filter(|why| !why.is_empty());
    let report = report.map(str::trim).filter(|report| !report.is_empty());
    match (why, report) {
        (Some(why), Some(report)) => format!("The executor handed back: {why}\n\n{report}"),
        (Some(why), None) => format!("The executor handed back: {why}"),
        (None, Some(report)) => format!("The executor finished its turn.\n\n{report}"),
        (None, None) => {
            "The executor finished its turn. Its last reply above is its report.".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_id_names_its_leg() {
        assert_eq!(
            leg_of(&row_id(TandemLeg::Executor, "a")),
            Some(TandemLeg::Executor)
        );
        assert_eq!(
            leg_of(&row_id(TandemLeg::Planner, "a")),
            Some(TandemLeg::Planner)
        );
        assert_eq!(leg_of("delegated-1"), None);
    }
}
