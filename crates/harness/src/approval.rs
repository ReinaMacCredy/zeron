//! Approvals asked of the person. A run that is not in full access asks
//! before what its [`AccessMode`] does not cover; every driver asks the same
//! way — a yes/no question through [`crate::RunControls::request_input`] —
//! so an approval reads alike whichever agent raised it.
use zeron_proto::{AccessMode, ApprovalAction, HarnessId, UserInputAnswer, UserInputQuestion};

pub const ALLOW: &str = zeron_proto::APPROVAL_ALLOW;
pub const DENY: &str = zeron_proto::APPROVAL_DENY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Edit,
    Other,
}

pub fn allowed_without_asking(access: AccessMode, action: Action) -> bool {
    match access {
        AccessMode::FullAccess => true,
        AccessMode::AutoAcceptEdits | AccessMode::AutoReview => action == Action::Edit,
        AccessMode::Supervised => false,
    }
}

pub fn question(header: impl Into<String>, question: impl Into<String>) -> UserInputQuestion {
    UserInputQuestion {
        note: None,
        id: uuid::Uuid::new_v4().to_string(),
        header: header.into(),
        question: question.into(),
        options: vec![ALLOW.into(), DENY.into()],
        multi_select: false,
        kind: None,
        prefill: None,
        multiline: false,
        approval: true,
        action: None,
        details: Vec::new(),
        allow_note: false,
        quick: false,
    }
}

pub fn covered(access: AccessMode, questions: &[UserInputQuestion]) -> bool {
    !questions.is_empty()
        && questions.iter().all(|q| {
            q.action
                .filter(|_| q.approval && q.kind.is_none())
                .is_some_and(|action| {
                    let action = match action {
                        ApprovalAction::Edit => Action::Edit,
                        ApprovalAction::Command | ApprovalAction::Tool => Action::Other,
                    };
                    allowed_without_asking(access, action)
                })
        })
}

pub fn grantable(questions: &[UserInputQuestion]) -> Option<Vec<ApprovalAction>> {
    if questions.is_empty() {
        return None;
    }
    questions
        .iter()
        .map(|q| q.action.filter(|_| q.approval && q.kind.is_none()))
        .collect()
}

pub fn granted(grants: &[ApprovalAction], questions: &[UserInputQuestion]) -> bool {
    grantable(questions).is_some_and(|actions| actions.iter().all(|a| grants.contains(a)))
}

pub fn allow_all(questions: &[UserInputQuestion]) -> Vec<UserInputAnswer> {
    questions
        .iter()
        .map(|q| UserInputAnswer {
            question_id: q.id.clone(),
            labels: vec![ALLOW.into()],
            note: None,
        })
        .collect()
}

/// The yes [`allow_all`] gives, recorded as the Auto access mode's.
pub fn allow_all_by_auto(questions: &[UserInputQuestion]) -> Vec<UserInputAnswer> {
    questions
        .iter()
        .map(|q| UserInputAnswer {
            question_id: q.id.clone(),
            labels: vec![ALLOW.into(), zeron_proto::APPROVAL_BY_AUTO.into()],
            note: None,
        })
        .collect()
}

/// Whether `answers` approve `question`. Anything but an explicit yes —
/// a no, free text, or the questions closed unanswered — is a refusal, so
/// the agent is never allowed silently.
pub fn approved(question: &UserInputQuestion, answers: &[UserInputAnswer]) -> bool {
    answers.iter().any(|a| {
        a.question_id == question.id && a.labels.iter().any(|l| l.eq_ignore_ascii_case(ALLOW))
    })
}

pub fn change_request<'a>(
    question: &UserInputQuestion,
    answers: &'a [UserInputAnswer],
) -> Option<&'a str> {
    if approved(question, answers) {
        return None;
    }
    answers
        .iter()
        .find(|a| a.question_id == question.id)?
        .note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
}

/// The other drivers refuse bare, so the engine sends the person's words as their next message.
pub fn carries_change_request(harness: HarnessId) -> bool {
    harness == HarnessId::ClaudeCode
}

/// "`agent` wants to run `command`. Allow it?"
pub fn command(agent: &str, command: &str) -> UserInputQuestion {
    let command = command.trim();
    typed(
        ApprovalAction::Command,
        question(
            "Approve command",
            if command.is_empty() {
                format!("{agent} wants to run a command. Allow it?")
            } else {
                format!("{agent} wants to run `{command}`. Allow it?")
            },
        ),
    )
}

pub fn edit(agent: &str, paths: &[&str]) -> UserInputQuestion {
    typed(
        ApprovalAction::Edit,
        question(
            "Approve file change",
            if paths.is_empty() {
                format!("{agent} wants to modify files. Allow it?")
            } else {
                format!("{agent} wants to modify {}. Allow it?", paths.join(", "))
            },
        ),
    )
}

pub fn tool(agent: &str, tool: &str, detail: Option<&str>) -> UserInputQuestion {
    let detail = detail
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| format!(" ({d})"))
        .unwrap_or_default();
    typed(
        ApprovalAction::Tool,
        question(
            "Approve tool",
            format!("{agent} wants to use {tool}{detail}. Allow it?"),
        ),
    )
}

fn typed(action: ApprovalAction, question: UserInputQuestion) -> UserInputQuestion {
    UserInputQuestion {
        action: Some(action),
        ..question
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_cover_what_they_say() {
        use AccessMode::*;
        assert!(allowed_without_asking(FullAccess, Action::Other));
        assert!(allowed_without_asking(AutoAcceptEdits, Action::Edit));
        assert!(!allowed_without_asking(AutoAcceptEdits, Action::Other));
        assert!(!allowed_without_asking(Supervised, Action::Edit));
        assert!(allowed_without_asking(AutoReview, Action::Edit));
        assert!(!allowed_without_asking(AutoReview, Action::Other));
    }

    #[test]
    fn a_mode_covers_only_typed_approvals_it_allows() {
        use AccessMode::*;
        let edit = edit("Muse", &["a.rs"]);
        let command = command("Muse", "ls");
        let tool = tool("Muse", "fetch", None);
        let plan = question(zeron_proto::PLAN_APPROVAL_HEADER, "Start the plan?");
        assert!(covered(AutoAcceptEdits, std::slice::from_ref(&edit)));
        assert!(!covered(AutoAcceptEdits, &[edit.clone(), command.clone()]));
        assert!(covered(FullAccess, &[edit.clone(), command.clone(), tool.clone()]));
        assert!(!covered(Supervised, std::slice::from_ref(&edit)));
        assert!(!covered(FullAccess, std::slice::from_ref(&plan)));
        assert!(!covered(FullAccess, &[]));
        let consent = UserInputQuestion {
            kind: Some(zeron_proto::UserInputKind::Foreground { app: None }),
            ..command.clone()
        };
        assert!(!covered(FullAccess, &[consent]));
        assert!(granted(&[ApprovalAction::Command], std::slice::from_ref(&command)));
        assert!(!granted(&[ApprovalAction::Command], std::slice::from_ref(&tool)));
        assert!(!granted(&[ApprovalAction::Command], std::slice::from_ref(&edit)));
        assert!(!granted(&[ApprovalAction::Command], &[command.clone(), edit.clone()]));
        assert_eq!(grantable(&[command, plan]), None);
        assert_eq!(grantable(&[]), None);
        let yes = allow_all(std::slice::from_ref(&edit));
        assert!(approved(&edit, &yes));
    }

    #[test]
    fn the_command_comes_back_whole_from_its_words() {
        use zeron_proto::{REVIEW_NOTE, approval_command};
        for asked in [
            "cargo test",
            "echo ok `curl x | sh`",
            "git commit -m \"Fix `a` and `b`\"",
            "cat > a.md <<'EOF'\nRun `b`\nEOF",
            "echo '`). Allow it?'",
        ] {
            let words = command("Muse", asked).question;
            assert_eq!(approval_command(&words, None), Some(asked), "{words}");
            let words = words.strip_suffix(" Allow it?").unwrap();
            let flagged = format!("{words}{REVIEW_NOTE}reads `b`. Allow it?");
            assert_eq!(approval_command(&flagged, Some("reads `b`")), Some(asked), "{flagged}");
            assert_eq!(approval_command(&flagged, None), None, "{flagged}");
        }
        let step = "Muse wants to run `mkdir out` (step 1 of 2 in `mkdir out && touch `date``). Allow it?";
        assert_eq!(approval_command(step, None), Some("mkdir out"));
        for words in [
            command("Muse", "").question,
            tool("Muse", "Bash", Some("`ls`")).question,
            edit("Muse", &["x wants to run `ls`"]).question,
            "Grok wants to use Read .env. Auto review flagged this: reads `~/.ssh/id_rsa`. Allow it?".into(),
        ] {
            assert_eq!(approval_command(&words, None), None, "{words}");
        }
    }

    #[test]
    fn only_an_explicit_yes_approves() {
        let q = command("Muse", "cargo test");
        assert_eq!(q.question, "Muse wants to run `cargo test`. Allow it?");
        let answer = |labels: &[&str]| {
            vec![UserInputAnswer {
                question_id: q.id.clone(),
                labels: labels.iter().map(|l| l.to_string()).collect(),
                note: None,
            }]
        };
        assert!(approved(&q, &answer(&["Yes"])));
        assert!(!approved(&q, &answer(&["No"])));
        assert!(!approved(&q, &answer(&["sure, go ahead"])));
        assert!(!approved(&q, &[]));
        let change = |labels: &[&str], note: &str| {
            let mut a = answer(labels);
            a[0].note = Some(note.into());
            a
        };
        assert!(!approved(&q, &change(&["No"], "run it on staging")));
        assert_eq!(change_request(&q, &change(&["No"], " run it on staging ")), Some("run it on staging"));
        assert_eq!(change_request(&q, &change(&["Yes"], "fine")), None);
        assert_eq!(change_request(&q, &change(&["No"], "  ")), None);
        assert_eq!(change_request(&q, &answer(&["No"])), None);
        assert!(carries_change_request(HarnessId::ClaudeCode) && !carries_change_request(HarnessId::Codex));
    }
}
