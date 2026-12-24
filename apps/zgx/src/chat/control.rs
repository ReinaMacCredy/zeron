//! What a reply does in the browser and in the Mac's apps: one block where its first such call is, which
//! ds/control_card draws from the engine's record of the turn (src/control_session.rs), and the question
//! that asks to use a site or an app, which the composer shows.

use super::*;

pub(super) fn is_call(part: &Json) -> bool {
    crate::tool_details::computer_tool_of(part).is_some()
}

pub(super) fn in_entry(entry: &Json) -> bool {
    entry["parts"].as_array().into_iter().flatten().any(is_call)
}

/// `calls` are all of the reply's. Its rows are here for a turn the engine has no record of: an older
/// chat, or an engine from before there were any.
pub(super) fn block(calls: &[&Json], live: bool) -> Value {
    let first = calls.first().copied().unwrap_or(&Json::Null);
    let browser = crate::tool_details::computer_tool_of(first) == Some(BROWSER_TOOL);
    Value::record([
        ("id", Value::from(format!("c:{}", first["id"].as_str().unwrap_or_default()).as_str())),
        ("kind", Value::from("control")),
        ("place", Value::from(if browser { "browser" } else { "app" })),
        ("summary", Value::from(group_summary(calls).as_str())),
        ("live", Value::Bool(live)),
        ("tools", Value::List(tool_rows(calls, live).into())),
    ])
}

/// The turns the reply `message` can be of, by the ids of the messages that opened them, and whether it is
/// the first of its turn to call the browser or an app. Several only when several messages stand in a row
/// above it: the engine says which one it answered.
pub(super) fn turns(entries: &[Entry], message: &str) -> Option<(Vec<Rc<str>>, bool)> {
    let at = entries.iter().rposition(|e| &*e.id == message)?;
    let mut turns = Vec::new();
    let mut first = true;
    for entry in entries[..at].iter().rev() {
        if entry.opens_turn {
            turns.push(entry.id.clone());
        } else if !turns.is_empty() {
            break;
        } else if entry.controls() {
            first = false;
        }
    }
    Some((turns, first))
}

pub(super) fn turns_of(message: &str) -> Value {
    CHATS.with(Rc::clone)
        .views()
        .iter()
        .find_map(|view| {
            let open = view.open.borrow();
            let open = open.as_ref()?;
            let (turns, first) = turns(&open.entries, message)?;
            Some(Value::record([
                ("chat", Value::from(open.id.as_str())),
                ("turns", Value::List(turns.iter().map(|id| Value::from(&**id)).collect::<Vec<_>>().into())),
                ("first", Value::Bool(first)),
            ]))
        })
        .unwrap_or(Value::Nil)
}

/// An open question to use a site, an app, or to bring an app to the front, as the composer's card; None
/// for any other question.
pub(super) fn consent(questions: &[Json]) -> Option<Value> {
    use zeron_proto::UserInputKind;
    use zeron_proto::computer::cards::*;
    let questions: Vec<zeron_proto::UserInputQuestion> = serde_json::from_value(Json::Array(questions.to_vec())).ok()?;
    let opt = |s: Option<&str>| s.map_or(Value::Nil, Value::from);
    let choice = |key: &str, label: &str, answer: &str, primary: bool| {
        Value::record([("key", Value::from(key)), ("label", Value::from(label)), ("answer", Value::from(answer)), ("primary", Value::Bool(primary))])
    };
    let front = questions.iter().find_map(|q| match &q.kind {
        Some(UserInputKind::Foreground { app }) => Some((q, app.as_ref())),
        _ => None,
    });
    if let Some((question, app)) = front {
        return Some(Value::record([
            ("question", Value::from(question.id.as_str())),
            ("place", Value::from("app")),
            ("title", Value::from(foreground_title(app.map(|a| a.name.as_str())).as_str())),
            ("detail", Value::from(COMPUTER_FOREGROUND_DETAIL)),
            ("choices", Value::List(
                vec![
                    choice("no", COMPUTER_FOREGROUND_DECLINE, COMPUTER_FOREGROUND_DECLINE, false),
                    choice("allow", COMPUTER_FOREGROUND_ALLOW, COMPUTER_FOREGROUND_ALLOW, true),
                ]
                .into(),
            )),
        ]));
    }
    let question = consent_question(&questions)?;
    let (app, card) = (consent_app(question), consent_card(question));
    let place = match pane_consent_kind(question).as_deref() {
        Some(COMPUTER_PERMISSIONS_KIND) => "permission",
        Some(COMPUTER_PROFILE_KIND) | None => "app",
        Some(_) => "browser",
    };
    // Allow last, and filled.
    let choices: Vec<Value> = card
        .choices
        .into_iter()
        .rev()
        .map(|(c, label)| choice(consent_choice_key(&c), &label, c.answer_label(), c == ConsentChoice::Allow))
        .collect();
    Some(Value::record([
        ("question", Value::from(question.id.as_str())),
        ("place", Value::from(place)),
        ("title", Value::from(card.title.as_str())),
        ("detail", opt(Some(card.detail.as_str()).filter(|d| !d.is_empty()))),
        ("risk", opt(app.as_ref().and_then(elevated_risk))),
        ("disclosure", if place == "app" { Value::from(COMPUTER_FIRST_USE_DISCLOSURE) } else { Value::Nil }),
        ("choices", Value::List(choices.into())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, tool: &str) -> Json {
        json!({ "kind": "tool", "id": id, "resolved": true, "call": { "kind": "mcp", "server": "zeron", "tool": tool, "input": { "action": "click" } } })
    }
    fn exec(id: &str) -> Json {
        json!({ "kind": "tool", "id": id, "resolved": true, "call": { "kind": "exec", "command": "ls" } })
    }
    fn reply(id: &str, status: &str, parts: Vec<Json>) -> Json {
        json!({ "id": id, "role": "assistant", "status": status, "parts": parts })
    }
    fn ids(blocks: &Value) -> Vec<String> {
        blocks.list().iter().map(|b| text(b.field("id").unwrap())).collect()
    }

    #[test]
    fn a_reply_s_calls_are_one_block_where_the_first_is_and_the_rest_of_its_work_goes_on() {
        let words = json!({ "kind": "text", "id": "t1", "text": "Three mugs are in the cart." });
        let parts = vec![exec("x1"), call("b1", "browser"), exec("x2"), call("b2", "browser"), exec("x3"), words];
        let done = reply("a1", "complete", parts.clone());
        let shown = blocks(&done);
        assert_eq!(ids(&shown), ["g:x1", "c:b1", "g:x2", "t1"], "a later call neither shows again nor parts the commands round it");
        let card = &shown.list()[1];
        assert_eq!(card.field("place"), Some(&Value::from("browser")));
        assert_eq!(card.field("tools").unwrap().list().len(), 2, "its rows, for a turn without a record");
        assert_eq!(shown.list()[2].field("tools").unwrap().list().len(), 2);
        let compact = compact_blocks(&done).expect("it did other work");
        assert_eq!(ids(&compact), ["work", "c:b1", "t1"], "out of the fold");
        assert_eq!(compact.list()[0].field("tools").unwrap().list().len(), 3);

        // As the parts come: the row patched from the last one is the row built whole.
        let patched = |entry: &Json, came: &[&str]| {
            let came = came.iter().map(|id| (*id).to_owned()).collect();
            trusting(Some(&came), || built_entry(entry, "doc", None, None))
        };
        for n in 1..parts.len() {
            let entry = reply("live", "streaming", parts[..n].to_vec());
            let last = parts[n - 1]["id"].as_str().unwrap();
            assert_eq!(patched(&entry, &[last]), built_whole(|| built_entry(&entry, "doc", None, None)), "{n} parts");
        }
    }

    #[test]
    fn a_reply_s_turn_is_the_message_over_it_with_the_older_ones_folded_off_too() {
        let user = |id: &str| Entry::new(json!({ "id": id, "role": "user", "parts": [] }));
        let browses = |id: &str| Entry::new(reply(id, "complete", vec![call("b", "browser")]));
        let answer = Entry::new(json!({ "id": "q1", "role": "user", "answersRequestId": "r1", "parts": [] }));
        let mut entries = vec![
            user("u1"), browses("a1"), browses("a2"), answer, browses("a3"),
            user("u2"), user("u3"), browses("a4"),
            Entry::new(json!({ "id": "a5", "role": "assistant", "parts": [] })),
        ];
        let of = |entries: &[Entry], id: &str| turns(entries, id).map(|(turns, first)| (turns.iter().map(|t| t.to_string()).collect::<Vec<_>>(), first));
        let said = |entries: &[Entry]| ["a1", "a2", "a3", "a4", "a5"].map(|id| of(entries, id).unwrap());
        let one = |id: &str, first: bool| (vec![id.to_owned()], first);
        let both = |first: bool| (vec!["u3".to_owned(), "u2".to_owned()], first);
        let want = [one("u1", true), one("u1", false), one("u1", false), both(true), both(false)];
        assert_eq!(said(&entries), want, "an answer is no turn of its own; of two messages in a row the engine says which");
        let mut todo = None;
        for (at, entry) in entries.iter_mut().enumerate() {
            settle(entry, at, &mut todo);
        }
        assert_eq!(said(&entries), want, "their json let go");
        assert!(of(&entries, "gone").is_none());
    }
}
