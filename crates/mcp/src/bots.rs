use serde_json::{Value, json};
use zeron_rpc::methods;

use crate::ThreadTools;
use crate::plugins::tool;

pub(crate) const BOT_MEMORY: &str = "bot_memory";
pub(crate) const BOT_SCHEDULE: &str = "bot_schedule";

pub(crate) fn tools() -> Vec<Value> {
    let s = |what: &str| json!({ "type": "string", "description": what });
    vec![
        tool(
            BOT_MEMORY,
            "Your memory as a Bot: markdown notes kept between your chats and shared by all of them. MEMORY.md is the main file (how your owner wants you to work); a rule about one repository or workflow goes in its own file (repos/<name>.md). `list` the notes, `read` one, `write` its whole text, or `delete` it. Write verified gotchas and what you're told to remember; never secrets or task state.",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "read", "write", "delete"] },
                    "path": s("A note's relative .md path (default MEMORY.md)."),
                    "content": s("For write: the note's whole new text.")
                },
                "required": ["action"]
            }),
        ),
        tool(
            BOT_SCHEDULE,
            "Your schedules and promises as a Bot, kept and fired by Zeron's engine even with no window open. When one is due, a new chat of yours opens with its `prompt`, so write the prompt to stand on its own. A `schedule` runs `at` a time (Unix ms), every `everyMinutes`, or at `time` (HH:MM, this device's clock) on `days` (mon..sun; every day when left out); a `promise` (kind promise) records an `outcome` you told someone they'll get, owed at `replyTo`, and opens a chat about it at `dueAt`. `list` them, `pause`/`resume` one, `redate` a promise (new `at`), `close` it once delivered, or `delete` one.",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "create", "pause", "resume", "redate", "close", "delete"] },
                    "id": s("The schedule's id, from list or create."),
                    "kind": { "type": "string", "enum": ["schedule", "promise"] },
                    "prompt": s("For a schedule: what the new chat is asked when it fires."),
                    "everyMinutes": { "type": "integer", "minimum": 1 },
                    "at": { "type": "integer", "description": "When (Unix ms)." },
                    "time": s("A time of day, HH:MM, like 09:00."),
                    "days": { "type": "array", "items": { "type": "string", "enum": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] } },
                    "dueAt": { "type": "integer", "description": "For a promise: when it's owed (Unix ms)." },
                    "outcome": s("For a promise: what you said they'd get."),
                    "replyTo": s("For a promise: where the result is owed.")
                },
                "required": ["action"]
            }),
        ),
    ]
}

impl ThreadTools {
    async fn bot_call(&self, method: &str, args: &Value) -> Result<Value, String> {
        let mut args = if args.is_null() {
            json!({})
        } else {
            args.clone()
        };
        let Some(map) = args.as_object_mut() else {
            return Err("invalid arguments: expected an object".into());
        };
        map.remove("botId");
        map.insert("chat".into(), json!(self.chat_id));
        self.client
            .call(method, args)
            .await
            .map_err(|e| e.to_string())
    }

    pub(crate) async fn bot_files(&self, tool: &str, args: &Value) -> Result<Value, String> {
        let method = match tool {
            BOT_MEMORY => methods::BOT_MEMORY,
            _ => methods::BOT_SCHEDULE,
        };
        self.bot_call(method, args).await
    }

    pub(crate) async fn bot_switches(&self) -> (bool, bool) {
        *self
            .bot_switches
            .get_or_init(|| async {
                let list = json!({ "action": "list" });
                let on = |asked: Result<Value, String>| {
                    asked.map_or_else(|err| err.contains(methods::BOT_AWAY), |_| true)
                };
                (
                    on(self.bot_call(methods::BOT_MEMORY, &list).await),
                    on(self.bot_call(methods::BOT_SCHEDULE, &list).await),
                )
            })
            .await
    }

    /// What a Bot's chat is told as it starts (MCP `instructions`): its
    /// MEMORY.md. None for a chat of no Bot, or of a Bot with no memory.
    pub(crate) async fn bot_instructions(&self) -> Option<String> {
        let read = json!({ "action": "read" });
        let memory = match self.bot_call(methods::BOT_MEMORY, &read).await {
            Ok(memory) => memory,
            Err(err) if err.contains(methods::BOT_AWAY) => {
                return Some(format!("Your memory could not be read: {err}"));
            }
            Err(_) => return None,
        };
        let memory = memory["content"].as_str().unwrap_or("").trim();
        if memory.is_empty() {
            return None;
        }
        Some(format!("Your memory (MEMORY.md):\n{memory}"))
    }
}
