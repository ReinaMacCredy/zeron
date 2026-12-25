//! The Plugins page offline: the mockup's plugins, MCP servers and skills on the demo computers
//! (.maestro/topic/ios-more-page/…/plugins.html). The MacBook Pro shows every state; the others
//! show a quieter page.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};
use zeron_rpc::methods as m;

use super::fixtures::MAC;
use crate::error::{ClientError, Result};
use crate::lock;

#[derive(Default)]
struct State {
    off: HashSet<String>,
    allowed: HashSet<String>,
    removed: HashSet<String>,
    installed: Vec<String>,
    servers: Option<Vec<Value>>,
    uninstalled: HashSet<String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static CHANGES: LazyLock<tokio::sync::watch::Sender<u64>> =
    LazyLock::new(|| tokio::sync::watch::channel(0).0);

pub(crate) fn changes() -> tokio::sync::watch::Receiver<u64> {
    CHANGES.subscribe()
}

fn changed() {
    CHANGES.send_modify(|n| *n += 1);
}

fn refused(method: &str, said: &str) -> Option<Result<Value>> {
    Some(Err(ClientError::HostError(format!("{method}: {said}"))))
}

fn plugin(
    id: &str,
    name: &str,
    description: &str,
    version: &str,
    author: Value,
    status: &str,
    permissions: &[&str],
) -> Value {
    json!({
        "id": id, "name": name, "description": description, "version": version, "author": author,
        "status": status, "hash": format!("demo-{id}-{version}"), "own": false,
        "icon_svg": icon(id), "permissions": permissions, "allowed": if status == "pending" { json!([]) } else { json!(permissions) },
        "ask": if status == "pending" { json!(permissions) } else { json!([]) },
    })
}

fn with(mut value: Value, extra: Value) -> Value {
    if let (Some(object), Value::Object(extra)) = (value.as_object_mut(), extra) {
        object.extend(extra);
    }
    value
}

/// The built-in plugins' own icons, as a computer sends them.
fn icon(id: &str) -> Option<&'static str> {
    match id {
        "git" => Some(include_str!(
            "../../../../apps/zgx/plugins-builtin/git/icon.svg"
        )),
        "github" => Some(include_str!(
            "../../../../apps/zgx/plugins-builtin/github/icon.svg"
        )),
        "parallax-scenes" => Some(include_str!(
            "../../../../apps/zgx/plugins-builtin/parallax-scenes/icon.svg"
        )),
        _ => None,
    }
}

fn plugins(device_id: &str) -> Vec<Value> {
    let state = lock(&STATE);
    let zeron = || json!({ "kind": "zeron" });
    let builtin = json!({ "builtin": true });
    let mut list = vec![
        with(
            plugin(
                "git",
                "Git",
                "See, stage and commit a chat's changes",
                "1.0.0",
                zeron(),
                "on",
                &["sessions_read", "files_read", "commands"],
            ),
            json!({ "builtin": true, "commands": ["git"] }),
        ),
        with(
            plugin(
                "github",
                "GitHub",
                "Your pull requests beside the threads",
                "1.0.0",
                zeron(),
                "on",
                &["github", "notifications", "network"],
            ),
            builtin.clone(),
        ),
    ];
    if device_id == MAC {
        let price = if state.allowed.contains("price") {
            "on"
        } else {
            "pending"
        };
        list.insert(
            0,
            with(
                plugin(
                    "price",
                    "Price watch",
                    "Tells you when a price in your list drops.",
                    "1.2.0",
                    json!({ "kind": "verified", "username": "mira" }),
                    price,
                    &["network", "notifications", "tools"],
                ),
                json!({ "network_hosts": ["api.prices.example"] }),
            ),
        );
        list.push(with(
            plugin(
                "parallax-scenes",
                "Parallax scenes",
                "Moving scenes behind a new chat",
                "1.0.0",
                zeron(),
                "on",
                &["ui_change"],
            ),
            builtin,
        ));
        list.push(with(
            plugin(
                "companion",
                "Companion",
                "A small friend that sits on your desktop.",
                "0.3.1",
                json!({ "kind": "unknown" }),
                "broken",
                &[],
            ),
            json!({ "error": "Its file is missing a part. Update it or remove it." }),
        ));
        for url in &state.installed {
            let id = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("plugin")
                .trim_end_matches(".zeron-plugin")
                .to_owned();
            let status = if state.allowed.contains(&id) {
                "on"
            } else {
                "pending"
            };
            list.push(plugin(
                &id,
                &id,
                "Installed from a link.",
                "1.0.0",
                json!({ "kind": "unknown" }),
                status,
                &["network"],
            ));
        }
    }
    list.retain(|p| !state.removed.contains(p["id"].as_str().unwrap_or_default()));
    for p in &mut list {
        if state.off.contains(p["id"].as_str().unwrap_or_default()) && p["status"] == "on" {
            p["status"] = json!("off");
        }
    }
    list
}

const PRESETS: [(&str, &str, &str); 10] = [
    ("linear", "Linear", "Issues, cycles and projects"),
    ("notion", "Notion", "Pages, databases and comments"),
    ("sentry", "Sentry", "Issues, stack traces and releases"),
    ("atlassian", "Atlassian", "Jira issues and Confluence pages"),
    ("stripe", "Stripe", "Customers, payments and subscriptions"),
    ("supabase", "Supabase", "Postgres, functions and logs"),
    ("vercel", "Vercel", "Deployments, build logs and domains"),
    ("cloudflare", "Cloudflare", "Workers, storage and docs"),
    ("posthog", "PostHog", "Analytics, flags and experiments"),
    ("context7", "Context7", "Up-to-date library docs"),
];

fn auth_of(preset: &str) -> &'static str {
    if preset == "context7" {
        "none"
    } else {
        "oauth"
    }
}

fn server(id: &str, name: &str, status: &str) -> Value {
    json!({
        "id": id, "name": name, "preset": id, "transport": "http", "url": format!("https://mcp.{id}.example"),
        "enabled": status != "disabled", "storage": "vault", "status": status, "authKind": auth_of(id),
    })
}

fn servers(device_id: &str) -> Vec<Value> {
    if device_id != MAC {
        return Vec::new();
    }
    let mut state = lock(&STATE);
    state
        .servers
        .get_or_insert_with(|| {
            let mut sentry = server("sentry", "Sentry", "reauthRequired");
            sentry["lastError"] = json!("Signed out. Sign in again to use it.");
            vec![
                server("linear", "Linear", "connected"),
                sentry,
                json!({
                    "id": "shop-db", "name": "Shop database", "transport": "stdio", "command": "shop-mcp",
                    "enabled": true, "storage": "local", "status": "connected", "authKind": "none",
                }),
            ]
        })
        .clone()
}

fn snapshot(device_id: &str) -> Value {
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|(id, name, description)| {
            json!({
                "id": id, "name": name, "description": description, "url": format!("https://mcp.{id}.example"),
                "transport": "http", "authKind": auth_of(id),
            })
        })
        .collect();
    json!({ "storage": "vault", "vaultAvailable": true, "presets": presets, "servers": servers(device_id) })
}

fn set_server(id: &str, change: impl FnOnce(&mut Value)) {
    if let Some(server) = lock(&STATE)
        .servers
        .iter_mut()
        .flatten()
        .find(|s| s["id"] == id)
    {
        change(server);
    }
}

const SKILLS: [(&str, &str, &[&str]); 15] = [
    (
        "Accessibility check",
        "Finds contrast, focus and label problems on a page",
        &["claude", "codex"],
    ),
    (
        "Animation review",
        "Reads a transition frame by frame and says what jumps",
        &["claude"],
    ),
    (
        "Bug hunt",
        "Chases one bug from symptom to cause",
        &["claude", "codex", "devin"],
    ),
    (
        "Changelog",
        "Writes release notes from the commits since a tag",
        &["claude", "codex"],
    ),
    (
        "Code review",
        "Reviews a change for bugs before it merges",
        &["claude", "codex", "agy"],
    ),
    (
        "Database schema",
        "Tables, keys and indexes that will not hurt later",
        &["claude"],
    ),
    (
        "Docs writer",
        "Turns working code into a page people can follow",
        &["claude", "codex", "devin"],
    ),
    (
        "Frontend design",
        "Layouts and type that do not look generated",
        &["claude", "codex"],
    ),
    (
        "Landing page",
        "One page that says what a product does",
        &["claude"],
    ),
    (
        "PDF",
        "Read, fill, merge and split PDF files",
        &["claude", "agy"],
    ),
    (
        "Release checklist",
        "Everything to check before a version goes out",
        &["claude", "codex"],
    ),
    ("Slides", "Makes and edits presentations", &["claude"]),
    (
        "Spreadsheet",
        "Opens, cleans and charts table files",
        &["claude", "codex"],
    ),
    (
        "Test writer",
        "Tests for what can really break",
        &["codex", "devin"],
    ),
    (
        "Web research",
        "Searches, reads the sources and cites them",
        &["claude", "devin"],
    ),
];

fn agent_of(harness: &str) -> Option<(&'static str, &'static str)> {
    match harness {
        "claude-code" => Some(("claude", "/Users/demo/.claude/skills")),
        "codex" => Some(("codex", "/Users/demo/.codex/skills")),
        "devin" => Some(("devin", "/Users/demo/.agents/skills")),
        "antigravity" => Some(("agy", "/Users/demo/.agents/skills")),
        _ => None,
    }
}

fn slug(title: &str) -> String {
    title.to_lowercase().replace(' ', "-")
}

/// The Skills page's list for an agent. Not `ListSkills`: the demo's composer answers that with its own.
pub(crate) fn page_skills(device_id: &str, harness: &str) -> Vec<Value> {
    let Some((agent, root)) = agent_of(harness) else {
        return Vec::new();
    };
    if device_id != MAC && !matches!(agent, "claude" | "codex") {
        return Vec::new();
    }
    let gone = lock(&STATE).uninstalled.clone();
    SKILLS
        .iter()
        .filter(|(title, _, agents)| agents.contains(&agent) && !gone.contains(&slug(title)))
        .map(|(title, description, _)| {
            json!({
                "name": slug(title), "path": format!("{root}/{}/SKILL.md", slug(title)), "description": description,
                "enabled": true, "digest": format!("demo-{}", slug(title)),
            })
        })
        .collect()
}

fn skill_text(name: &str) -> Option<String> {
    let (title, description, _) = SKILLS.iter().find(|(title, _, _)| slug(title) == name)?;
    Some(format!(
        "---\nname: {name}\ndescription: {description}\n---\n\n# {title}\n\n{description}. Use it when the request names this kind of work.\n\n## Steps\n\n1. Read what is already there before changing anything.\n2. Say in one line what will be done.\n3. Do the smallest version that answers the request.\n4. Check it, and show the check.\n\n## Not for\n\nQuestions that only need an answer in words.\n\n## Files\n\n- references/examples.md\n- scripts/check.sh\n"
    ))
}

fn listed_skill(device_id: &str, params: &Value) -> Option<String> {
    let path = params["path"].as_str()?;
    page_skills(device_id, params["harness"].as_str()?)
        .into_iter()
        .find(|s| s["path"] == path)
        .and_then(|s| s["name"].as_str().map(str::to_owned))
}

/// The demo computer's answer to a Plugins page call; `None` for any other call.
pub(crate) fn answer(device_id: &str, method: &str, params: &Value) -> Option<Result<Value>> {
    let id = params["id"].as_str().unwrap_or_default().to_owned();
    if matches!(
        method,
        m::UPSERT_MCP_SERVER
            | m::SET_MCP_SERVER_ENABLED
            | m::DELETE_MCP_SERVER
            | m::START_MCP_AUTH
            | m::POLL_MCP_AUTH
    ) {
        servers(device_id);
    }
    let reply = match method {
        m::LIST_PLUGINS => json!({ "plugins": plugins(device_id) }),
        m::SET_PLUGIN_OFF => {
            let mut state = lock(&STATE);
            if params["off"] == true {
                state.off.insert(id);
            } else {
                state.off.remove(&id);
            }
            json!({})
        }
        m::INSTALL_PLUGIN => {
            let url = params["url"].as_str().unwrap_or_default();
            if !url.starts_with("https://") {
                return refused(method, "Give a link that starts with https://");
            }
            lock(&STATE).installed.push(url.to_owned());
            json!({ "waiting": true })
        }
        m::CHECK_PLUGIN_UPDATES => json!({ "updates": [], "errors": [] }),
        m::UPDATE_PLUGIN => return refused(method, "There's no newer version"),
        m::REMOVE_PLUGIN => {
            if matches!(id.as_str(), "git" | "github" | "parallax-scenes") {
                return refused(
                    method,
                    "Built-in plugins can be turned off, but not removed",
                );
            }
            lock(&STATE).removed.insert(id);
            json!({})
        }
        m::REVIEW_PLUGIN => json!({ "review": "demo-review" }),
        m::DECIDE_PLUGIN => {
            let mut state = lock(&STATE);
            if params["allow"] == true {
                state.allowed.insert(id);
            } else {
                state.allowed.remove(&id);
                state.off.insert(id);
            }
            json!({})
        }
        m::LIST_MCP_SERVERS => return Some(Ok(snapshot(device_id))),
        m::UPSERT_MCP_SERVER => {
            if device_id != MAC {
                return refused(method, "Add it on this computer, in Settings → MCP");
            }
            let name = params["name"].as_str().unwrap_or("Server").to_owned();
            let preset = params["preset"].as_str().map(str::to_owned);
            let id = preset.clone().unwrap_or_else(|| slug(&name));
            let mut added = server(
                &id,
                &name,
                if params["authKind"] == "oauth" {
                    "needsAuth"
                } else {
                    "connected"
                },
            );
            added["preset"] = json!(preset);
            lock(&STATE)
                .servers
                .get_or_insert_with(Vec::new)
                .push(added);
            changed();
            return Some(Ok(snapshot(device_id)));
        }
        m::SET_MCP_SERVER_ENABLED => {
            let on = params["enabled"] == true;
            set_server(&id, |s| {
                s["enabled"] = json!(on);
                s["status"] = json!(if on { "connected" } else { "disabled" });
            });
            changed();
            return Some(Ok(snapshot(device_id)));
        }
        m::DELETE_MCP_SERVER => {
            if let Some(servers) = lock(&STATE).servers.as_mut() {
                servers.retain(|s| s["id"] != id.as_str());
            }
            changed();
            return Some(Ok(snapshot(device_id)));
        }
        m::START_MCP_AUTH => {
            set_server(&id, |s| s["status"] = json!("authorizing"));
            changed();
            json!({ "flowId": format!("demo-flow-{id}"), "authUrl": format!("https://mcp.{id}.example/authorize"), "callbackPort": 0 })
        }
        m::POLL_MCP_AUTH => {
            let server = params["flowId"]
                .as_str()
                .unwrap_or_default()
                .trim_start_matches("demo-flow-")
                .to_owned();
            set_server(&server, |s| {
                s["status"] = json!("connected");
                s.as_object_mut().map(|o| o.remove("lastError"));
            });
            changed();
            json!({ "status": "completed" })
        }
        m::CANCEL_MCP_AUTH => json!({ "cancelled": true }),
        m::READ_SKILL => match listed_skill(device_id, params).and_then(|name| skill_text(&name)) {
            Some(text) => json!({ "text": text }),
            None => {
                return refused(
                    method,
                    "That skill isn't in its agent's list any more. Look again.",
                );
            }
        },
        m::UNINSTALL_SKILL => match params["copies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|copy| listed_skill(device_id, copy))
            .collect::<Option<Vec<_>>>()
        {
            Some(names) => {
                lock(&STATE).uninstalled.extend(names);
                json!({})
            }
            None => {
                return refused(
                    method,
                    "That skill isn't in its agent's list any more. Look again.",
                );
            }
        },
        _ => return None,
    };
    if matches!(
        method,
        m::SET_PLUGIN_OFF
            | m::INSTALL_PLUGIN
            | m::REMOVE_PLUGIN
            | m::DECIDE_PLUGIN
            | m::START_MCP_AUTH
            | m::POLL_MCP_AUTH
    ) {
        changed();
    }
    Some(Ok(reply))
}
