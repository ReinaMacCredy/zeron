use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Approvals, THREAD, ToolSeams, args, result_json};
use crate::cua_backend::tests::{Fixture, FixtureOptions, fixture_with};
use crate::manager::{ComputerManager, ComputerManagerEnv, ComputerManagerOptions};
use crate::tools::{ComputerToolContext, ComputerTools, computer_tool_families};

struct Traced {
    fixture: Fixture,
    tools: Arc<ComputerTools>,
    manager: Arc<ComputerManager>,
    context: ComputerToolContext,
}

fn traced() -> Traced {
    let fixture = fixture_with(FixtureOptions {
        native_revision: Some(Some(37)),
        ..FixtureOptions::default()
    });
    fixture.set_elements(vec![
        json!({
            "role": "AXButton",
            "label": "Five",
            "frame": { "x": -290, "y": 30, "width": 20, "height": 20 },
            "element_token": "five-token",
            "actions": ["AXPress"],
        }),
        json!({
            "role": "AXTextArea",
            "label": "Note",
            "value": "one",
            "frame": { "x": -260, "y": 30, "width": 60, "height": 20 },
            "element_token": "note-token",
            "actions": ["AXShowMenu"],
        }),
    ]);
    fixture.on_tool(
        "wait_for_settle",
        |_| json!({ "structuredContent": { "settled": true, "waited_ms": 100, "events_seen": 0 } }),
    );
    let mut options = ComputerManagerOptions::new(fixture.backend.clone());
    options.seams = Arc::new(Approvals {
        mode: std::sync::Mutex::new(Some(zeron_proto::AccessMode::FullAccess)),
        decide: std::sync::Mutex::new(None),
        gate: options.approval_gate.clone(),
        cards: std::sync::Mutex::default(),
        turn_inactive: std::sync::atomic::AtomicBool::new(false),
    });
    options.env = ComputerManagerEnv::default();
    let manager = ComputerManager::new(options);
    let context = ComputerToolContext {
        chat_id: THREAD.into(),
        chat_label: None,
        turn_id: Some("turn-traced".into()),
        session_key: "session-traced".into(),
        request_id: json!(1),
        signal: tokio_util::sync::CancellationToken::new(),
        seams: Arc::new(ToolSeams::default()),
        mutation_dispatched: Arc::default(),
    };
    Traced {
        fixture,
        tools: ComputerTools::new(manager.clone(), computer_tool_families(&manager)),
        manager,
        context,
    }
}

impl Traced {
    async fn call(&self, tool: &str, arguments: Value) -> (Value, Vec<String>) {
        let before = self.fixture.call_count();
        let result = self.tools.call(tool, args(arguments), &self.context).await;
        assert!(!result.is_error, "{tool}: {result:?}");
        let names = self.fixture.calls()[before..]
            .iter()
            .map(|call| format!("{} {}", call.name.clone().unwrap_or_default(), call.args))
            .collect();
        (result_json(&result), names)
    }
}

#[tokio::test(start_paused = true)]
async fn trace() {
    let t = traced();
    let window = "cua:10:20";
    let (state, first) = t
        .call("computer_get_state", json!({ "window_id": window }))
        .await;
    eprintln!("== first state {first:#?}");
    let find = |label: &str| {
        state["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["label"] == label)
            .unwrap()["ref"]
            .clone()
    };
    let (five, note) = (find("Five"), find("Note"));
    for (tool, arguments) in [
        ("computer_get_state", json!({ "window_id": window })),
        ("computer_list_windows", json!({})),
        (
            "computer_click",
            json!({ "window_id": window, "ref": five, "include_screenshot": false }),
        ),
        (
            "computer_click",
            json!({ "window_id": window, "ref": five }),
        ),
        (
            "computer_set_value",
            json!({ "window_id": window, "ref": note, "value": "two", "include_screenshot": false }),
        ),
        (
            "computer_perform_action",
            json!({ "window_id": window, "ref": note, "action": "AXShowMenu" }),
        ),
        (
            "computer_press_key",
            json!({ "window_id": window, "key": "enter", "include_screenshot": false }),
        ),
    ] {
        tokio::time::advance(Duration::from_secs(3)).await;
        let (_, names) = t.call(tool, arguments).await;
        eprintln!("== {tool} {names:#?}");
    }
    t.manager.dispose().await;
}
