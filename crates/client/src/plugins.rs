//! A phone's Plugins page for one of the person's computers: its plugins, MCP servers and skills,
//! managed as far as that computer's own window can. Every call names the computer.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use zeron_rpc::methods;

use crate::Client;
use crate::client::{Backend, ClientInner};
use crate::error::ClientError;

/// What went wrong, as the person can act on it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManageError {
    /// This phone isn't confirmed yet: [`Client::confirm_device`].
    #[error("confirm this phone first")]
    ConfirmPhone,
    #[error("the computer runs an older Zeron")]
    OlderZeron,
    #[error("the computer is offline")]
    Offline,
    /// The computer said no, in its own words.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}

pub type Managed<T> = std::result::Result<T, ManageError>;

/// What an engine from before these calls says to one of them over the relay.
const OLD_RELAY_REFUSAL: &str = "is only answered over this device's local IPC";

fn classify(method: &str, error: ClientError) -> ManageError {
    match error {
        ClientError::Unsupported(_) => ManageError::OlderZeron,
        ClientError::HostUnavailable(_) => ManageError::Offline,
        ClientError::HostError(message) => {
            let said = message
                .strip_prefix(&format!("{method}: "))
                .unwrap_or(&message);
            if said == zeron_rpc::DEVICE_UNPROVEN || said.starts_with("review: ") {
                ManageError::ConfirmPhone
            } else if said.contains(OLD_RELAY_REFUSAL) {
                ManageError::OlderZeron
            } else {
                ManageError::Refused(said.to_owned())
            }
        }
        other => ManageError::Failed(other.to_string()),
    }
}

impl Client {
    async fn manage(&self, device_id: &str, method: &str, params: Value) -> Managed<Value> {
        self.inner
            .host_rpc(device_id, method, params)
            .await
            .map_err(|error| classify(method, error))
    }
}

/// Something a page watches until it's dropped.
pub struct ManageWatch {
    cancel: CancellationToken,
}

impl Drop for ManageWatch {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

const WATCH_RETRY: Duration = Duration::from_secs(2);
const WATCH_RETRY_MAX: Duration = Duration::from_secs(30);

/// Follows `method`'s stream on the computer, each item read by `read`; the demo, which has no
/// streams, lists again whenever it changes.
fn follow<T: Send + 'static>(
    client: &Client,
    device_id: &str,
    method: &'static str,
    list: &'static str,
    read: impl Fn(&ClientInner, &str, Value) -> T + Send + Sync + 'static,
    deliver: impl Fn(Managed<T>) + Send + Sync + 'static,
) -> ManageWatch {
    let cancel = CancellationToken::new();
    let (weak, device_id, stop) = (
        Arc::downgrade(&client.inner),
        device_id.to_owned(),
        cancel.clone(),
    );
    crate::runtime::shared().spawn(async move {
        let mut backoff = WATCH_RETRY;
        loop {
            let Some(inner) = weak.upgrade() else { return };
            if inner.is_demo() {
                let mut changes = crate::demo::plugins::changes();
                drop(inner);
                loop {
                    let Some(inner) = weak.upgrade() else { return };
                    let listed = inner.host_rpc(&device_id, list, json!({})).await;
                    deliver(
                        listed
                            .map(|v| read(&inner, &device_id, v))
                            .map_err(|e| classify(list, e)),
                    );
                    drop(inner);
                    tokio::select! {
                        _ = stop.cancelled() => return,
                        changed = changes.changed() => if changed.is_err() { return },
                    }
                }
            }
            let subscribe = inner.host_subscribe(&device_id, method, json!({}));
            let stream = tokio::select! {
                _ = stop.cancelled() => return,
                stream = subscribe => stream,
            };
            drop(inner);
            match stream {
                Ok(mut stream) => loop {
                    let item = tokio::select! {
                        _ = stop.cancelled() => return,
                        item = stream.recv() => item,
                    };
                    let Some(item) = item else { break };
                    let Some(inner) = weak.upgrade() else { return };
                    backoff = WATCH_RETRY;
                    deliver(Ok(read(&inner, &device_id, item)));
                },
                Err(error) => deliver(Err(classify(method, error))),
            }
            tokio::select! {
                _ = stop.cancelled() => return,
                _ = tokio::time::sleep(backoff) => {}
            }
            backoff = (backoff * 2).min(WATCH_RETRY_MAX);
        }
    });
    ManageWatch { cancel }
}

// Plugins.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginStatus {
    On,
    Off,
    /// Waiting for the person to allow what it asks.
    Waiting,
    /// Its files changed since it was allowed.
    Changed,
    /// It can't load.
    Broken,
}

/// One thing a plugin asks for or may do, in the desktop's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginAsk {
    pub permission: String,
    pub title: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub status: PluginStatus,
    /// Part of Zeron: it turns off, but isn't removed.
    pub builtin: bool,
    /// Signed by the person.
    pub own: bool,
    /// What the person allows, when it waits; what it may do otherwise.
    pub asks: Vec<PluginAsk>,
    pub icon_svg: Option<String>,
    pub error: Option<String>,
    /// The version an update would bring.
    pub update: Option<String>,
    /// What allowing or declining it names, so it's this version that's decided.
    pub hash: String,
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn author(item: &Value) -> String {
    let author = &item["author"];
    match author["kind"].as_str().unwrap_or_default() {
        "you" => "by you".into(),
        "zeron" if item["builtin"] == true => "by Zeron · Built-in".into(),
        "zeron" => "by Zeron".into(),
        "verified" => match author["username"].as_str() {
            Some(name) => format!("by @{name}"),
            None => "Unknown author".into(),
        },
        _ => "Unknown author".into(),
    }
}

/// The desktop's titles for what a plugin asks (apps/zgx/ui/locales/en.json, plugins.words.permission).
fn ask(permission: &str, item: &Value, device: &str) -> PluginAsk {
    let list = |items: Vec<String>| items.join(", ");
    let (title, detail): (String, Option<&str>) = match permission {
        "ui_add" => ("Add things to Zeron's interface".into(), None),
        "ui_change" => (
            "Change how Zeron shows".into(),
            Some("It can hide, reorder, relabel or redraw what's there."),
        ),
        "ui_replace" => (
            "Replace parts of Zeron with its own".into(),
            Some("Its code runs as part of Zeron: it can do anything you can."),
        ),
        "profile_read" => ("See your name, username and picture".into(), None),
        "sessions_read" => ("See your sessions' titles and status".into(), None),
        "messages_read" => ("Read messages in the open chat".into(), None),
        "account_email" => ("See your email address".into(), None),
        "files_read" => ("See file names and paths in your projects".into(), None),
        "panel_tabs" => ("Open tabs in your chats' panels".into(), None),
        "pages_add" => ("Add pages to the sidebar".into(), None),
        "github" => (
            "See your pull requests on GitHub".into(),
            Some(
                "Through the GitHub CLI you're signed in to (gh). The plugin never sees your login.",
            ),
        ),
        "github_write" => ("Comment on pull requests as you".into(), None),
        "source_control_ai" => (
            "Write commit messages with a model".into(),
            Some("It runs a model on a checkout's changes, which uses your plan's usage."),
        ),
        "notifications" => (
            "Send you notifications".into(),
            Some("Like any other notification, set in Settings → Notifications."),
        ),
        "usage_read" => (
            "See how much of your agents' plans you've used".into(),
            Some("Each account's usage, its plan and when it resets. Not who the account is."),
        ),
        "accounts_read" => (
            "See your agents' saved accounts".into(),
            Some("Which is active, and each one's email and name. Never a password or a sign-in."),
        ),
        "accounts_switch" => (
            "Switch which account your agents use".into(),
            Some(
                "It can make another saved account the active one. It can't sign in or remove an account.",
            ),
        ),
        "accounts_pin" => (
            "Run chats on other saved accounts".into(),
            Some(
                "It can run a chat on a saved account instead of the active one, and decide the account a new chat starts on. The active account stays as it is. It can't sign in or remove an account.",
            ),
        ),
        "models_read" => (
            "See your agents' models".into(),
            Some("The models, efforts and options each offers, and what a chat uses."),
        ),
        "models_set" => (
            "Change the model your chats use".into(),
            Some(
                "A chat's model, effort and options for its next turn, and what new chats start with.",
            ),
        ),
        "messages_send" => (
            "Send messages to your agents as you".into(),
            Some(
                "It can send any chat a message, start new chats and answer their questions, as if you'd typed it. Your agents then do what it says.",
            ),
        ),
        "links_open" => (
            "Open links".into(),
            Some("Where you open links: Settings → Links."),
        ),
        "navigate" => ("Open chats and pages".into(), None),
        "compose" => (
            "Put text in the message box".into(),
            Some("It can add to what you've written or replace it. You still send it."),
        ),
        "draft" => (
            "Read what you type in the message box, and set it aside".into(),
            Some(
                "It sees your words in any chat before you send them, and can take the draft away and put it back later. It never sends it.",
            ),
        ),
        "network" => {
            let hosts = strings(&item["network_hosts"]);
            if hosts.iter().any(|h| h == "*") {
                ("Connect to any site on the internet".into(), None)
            } else if hosts.is_empty() {
                ("Connect to the internet".into(), None)
            } else {
                (format!("Connect to these places: {}", list(hosts)), None)
            }
        }
        "clipboard" => ("Read and change your clipboard".into(), None),
        "files" => ("Open and save files you choose".into(), None),
        "web" => ("Show web pages".into(), None),
        "windows" => ("Open windows of its own".into(), None),
        "scene3d" => ("Draw 3D scenes".into(), None),
        "tools" => ("Give your agents tools".into(), None),
        "devices" => ("Send data between your own devices".into(), None),
        "commands" => {
            let programs = list(strings(&item["commands"]));
            let programs = if programs.is_empty() {
                "programs".to_owned()
            } else {
                programs
            };
            (
                format!("Run {programs} on {device} as you"),
                Some("They run as you, with your sign-ins."),
            )
        }
        "native" => (
            format!("Run its own program on {device} for your agents"),
            Some("It can do anything you can."),
        ),
        "service" => (
            format!("Run in the background on {device}"),
            Some(
                "So its windows and your agents can use it from any of your devices. It does only what else you allow it.",
            ),
        ),
        "projects_create" => (
            "Create projects from folders on this device".into(),
            Some(
                "It can add an existing folder as a project and choose its name. A folder already added keeps its project.",
            ),
        ),
        other => (other.replace('_', " "), None),
    };
    PluginAsk {
        permission: permission.to_owned(),
        title,
        detail: detail.map(str::to_owned),
    }
}

fn device_name(inner: &ClientInner, device_id: &str) -> String {
    inner
        .workspace
        .state()
        .0
        .devices
        .iter()
        .find(|d| d.id == device_id)
        .map(|d| d.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "the computer".into())
}

fn plugins_from(inner: &ClientInner, device_id: &str, list: Value) -> Vec<PluginInfo> {
    let device = device_name(inner, device_id);
    list["plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let status = match item["status"].as_str().unwrap_or_default() {
                "on" => PluginStatus::On,
                "pending" => PluginStatus::Waiting,
                "tampered" => PluginStatus::Changed,
                "broken" => PluginStatus::Broken,
                _ => PluginStatus::Off,
            };
            let asked = match status {
                PluginStatus::Waiting | PluginStatus::Changed => strings(&item["ask"]),
                _ => strings(&item["allowed"]),
            };
            let asked = if asked.is_empty() {
                strings(&item["permissions"])
            } else {
                asked
            };
            PluginInfo {
                id: item["id"].as_str().unwrap_or_default().to_owned(),
                name: item["name"].as_str().unwrap_or_default().to_owned(),
                version: item["version"].as_str().unwrap_or_default().to_owned(),
                description: item["description"].as_str().unwrap_or_default().to_owned(),
                author: author(item),
                status,
                builtin: item["builtin"] == true,
                own: item["own"] == true,
                asks: asked.iter().map(|p| ask(p, item, &device)).collect(),
                icon_svg: item["icon_svg"].as_str().map(str::to_owned),
                error: item["error"].as_str().map(str::to_owned),
                update: item["update"]["version"].as_str().map(str::to_owned),
                hash: item["hash"].as_str().unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

pub trait PluginsSink: Send + Sync {
    fn plugins(&self, plugins: Vec<PluginInfo>);
    fn failed(&self, error: ManageError);
}

impl Client {
    pub async fn plugins(&self, device_id: &str) -> Managed<Vec<PluginInfo>> {
        let list = self
            .manage(device_id, methods::LIST_PLUGINS, json!({}))
            .await?;
        Ok(plugins_from(&self.inner, device_id, list))
    }

    pub fn watch_plugins(&self, device_id: &str, sink: Arc<dyn PluginsSink>) -> ManageWatch {
        follow(
            self,
            device_id,
            methods::WATCH_PLUGINS,
            methods::LIST_PLUGINS,
            plugins_from,
            move |listed| match listed {
                Ok(plugins) => sink.plugins(plugins),
                Err(error) => sink.failed(error),
            },
        )
    }

    pub async fn set_plugin_on(
        &self,
        device_id: &str,
        id: &str,
        on: bool,
    ) -> Managed<Vec<PluginInfo>> {
        self.manage(
            device_id,
            methods::SET_PLUGIN_OFF,
            json!({ "id": id, "off": !on }),
        )
        .await?;
        self.plugins(device_id).await
    }

    /// From a link to a `.zeron-plugin` file, a GitHub release or a repository. It then waits to be allowed.
    pub async fn install_plugin(&self, device_id: &str, url: &str) -> Managed<Vec<PluginInfo>> {
        self.manage(
            device_id,
            methods::INSTALL_PLUGIN,
            json!({ "url": url.trim() }),
        )
        .await?;
        self.plugins(device_id).await
    }

    /// Looks for newer versions of every plugin installed from a link; what it finds shows as `update`.
    pub async fn check_plugin_updates(&self, device_id: &str) -> Managed<Vec<PluginInfo>> {
        self.manage(device_id, methods::CHECK_PLUGIN_UPDATES, json!({}))
            .await?;
        self.plugins(device_id).await
    }

    pub async fn update_plugin(&self, device_id: &str, id: &str) -> Managed<Vec<PluginInfo>> {
        self.manage(device_id, methods::UPDATE_PLUGIN, json!({ "id": id }))
            .await?;
        self.plugins(device_id).await
    }

    pub async fn remove_plugin(&self, device_id: &str, id: &str) -> Managed<Vec<PluginInfo>> {
        self.manage(device_id, methods::REMOVE_PLUGIN, json!({ "id": id }))
            .await?;
        self.plugins(device_id).await
    }

    /// Allows what it asks, as the person saw it (`hash`): the computer holds it to a review minted
    /// for this phone, which needs the phone confirmed.
    pub async fn allow_plugin(
        &self,
        device_id: &str,
        id: &str,
        hash: &str,
    ) -> Managed<Vec<PluginInfo>> {
        let review = self
            .manage(
                device_id,
                methods::REVIEW_PLUGIN,
                json!({ "id": id, "hash": hash }),
            )
            .await?;
        self.manage(
            device_id,
            methods::DECIDE_PLUGIN,
            json!({ "id": id, "allow": true, "hash": hash, "review": review["review"] }),
        )
        .await?;
        self.plugins(device_id).await
    }

    pub async fn decline_plugin(
        &self,
        device_id: &str,
        id: &str,
        hash: &str,
    ) -> Managed<Vec<PluginInfo>> {
        self.manage(
            device_id,
            methods::DECIDE_PLUGIN,
            json!({ "id": id, "allow": false, "hash": hash }),
        )
        .await?;
        self.plugins(device_id).await
    }
}

// MCP servers.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpStatus {
    Connected,
    NeedsSignIn,
    SigningIn,
    SignInAgain,
    Error,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerInfo {
    pub id: String,
    pub name: String,
    pub preset: Option<String>,
    pub status: McpStatus,
    pub enabled: bool,
    /// It runs a command on the computer: only switched or removed from here.
    pub runs_command: bool,
    /// Where it is, its origin alone.
    pub address: Option<String>,
    /// It syncs to the person's devices with Zeron Vault.
    pub synced: bool,
    pub signs_in: bool,
    pub account: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPresetInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub signs_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServers {
    pub servers: Vec<McpServerInfo>,
    /// The built-in services not added yet.
    pub presets: Vec<McpPresetInfo>,
    pub vault: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSignIn {
    pub flow_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpSignInStatus {
    Waiting,
    Done,
    Failed(String),
    Cancelled,
}

fn mcp_from(_: &ClientInner, _: &str, snapshot: Value) -> McpServers {
    let servers: Vec<McpServerInfo> = snapshot["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| McpServerInfo {
            id: s["id"].as_str().unwrap_or_default().to_owned(),
            name: s["name"].as_str().unwrap_or_default().to_owned(),
            preset: s["preset"].as_str().map(str::to_owned),
            status: match s["status"].as_str().unwrap_or_default() {
                "connected" => McpStatus::Connected,
                "authorizing" => McpStatus::SigningIn,
                "reauthRequired" => McpStatus::SignInAgain,
                "error" => McpStatus::Error,
                "disabled" => McpStatus::Off,
                _ => McpStatus::NeedsSignIn,
            },
            enabled: s["enabled"] != false,
            runs_command: s["transport"] == "stdio",
            address: s["url"].as_str().map(str::to_owned),
            synced: s["storage"] == "vault",
            signs_in: s["authKind"] == "oauth",
            account: s["accountLabel"].as_str().map(str::to_owned),
            error: s["lastError"].as_str().map(str::to_owned),
        })
        .collect();
    let added: BTreeSet<&str> = servers.iter().filter_map(|s| s.preset.as_deref()).collect();
    let presets = snapshot["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            !added.contains(p["id"].as_str().unwrap_or_default()) && p["clientRequired"] != true
        })
        .map(|p| McpPresetInfo {
            id: p["id"].as_str().unwrap_or_default().to_owned(),
            name: p["name"].as_str().unwrap_or_default().to_owned(),
            description: p["description"].as_str().unwrap_or_default().to_owned(),
            signs_in: p["authKind"] == "oauth",
        })
        .collect();
    McpServers {
        servers,
        presets,
        vault: snapshot["vaultAvailable"] == true,
    }
}

pub trait McpServersSink: Send + Sync {
    fn servers(&self, servers: McpServers);
    fn failed(&self, error: ManageError);
}

impl Client {
    pub async fn mcp_servers(&self, device_id: &str) -> Managed<McpServers> {
        let snapshot = self
            .manage(device_id, methods::LIST_MCP_SERVERS, json!({}))
            .await?;
        Ok(mcp_from(&self.inner, device_id, snapshot))
    }

    pub fn watch_mcp_servers(&self, device_id: &str, sink: Arc<dyn McpServersSink>) -> ManageWatch {
        follow(
            self,
            device_id,
            methods::WATCH_MCP_SERVERS,
            methods::LIST_MCP_SERVERS,
            mcp_from,
            move |listed| match listed {
                Ok(servers) => sink.servers(servers),
                Err(error) => sink.failed(error),
            },
        )
    }

    /// One of the built-in services, as the computer lists it.
    pub async fn add_mcp_preset(&self, device_id: &str, preset: &str) -> Managed<McpServers> {
        let snapshot = self
            .manage(device_id, methods::LIST_MCP_SERVERS, json!({}))
            .await?;
        let found = snapshot["presets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == preset)
            .cloned()
            .ok_or_else(|| {
                ManageError::Refused(format!("{preset} isn't a service this computer knows"))
            })?;
        let reply = self
            .manage(
                device_id,
                methods::UPSERT_MCP_SERVER,
                json!({
                    "name": found["name"],
                    "preset": preset,
                    "transport": found["transport"],
                    "url": found["url"],
                    "authKind": found["authKind"],
                }),
            )
            .await?;
        Ok(mcp_from(&self.inner, device_id, reply))
    }

    /// A server by its https address; `signs_in` when it asks for a sign-in in the browser.
    pub async fn add_mcp_server(
        &self,
        device_id: &str,
        name: &str,
        url: &str,
        signs_in: bool,
    ) -> Managed<McpServers> {
        let reply = self
            .manage(
                device_id,
                methods::UPSERT_MCP_SERVER,
                json!({
                    "name": name.trim(),
                    "transport": "http",
                    "url": url.trim(),
                    "authKind": if signs_in { "oauth" } else { "none" },
                }),
            )
            .await?;
        Ok(mcp_from(&self.inner, device_id, reply))
    }

    pub async fn set_mcp_server_enabled(
        &self,
        device_id: &str,
        id: &str,
        enabled: bool,
    ) -> Managed<McpServers> {
        let reply = self
            .manage(
                device_id,
                methods::SET_MCP_SERVER_ENABLED,
                json!({ "id": id, "enabled": enabled }),
            )
            .await?;
        Ok(mcp_from(&self.inner, device_id, reply))
    }

    pub async fn remove_mcp_server(&self, device_id: &str, id: &str) -> Managed<McpServers> {
        let reply = self
            .manage(device_id, methods::DELETE_MCP_SERVER, json!({ "id": id }))
            .await?;
        Ok(mcp_from(&self.inner, device_id, reply))
    }

    /// Starts the server's sign-in on the computer and listens on this phone where it comes back,
    /// relaying it there; the browser then goes to `done_url`. Open `url` in the browser.
    pub async fn sign_in_mcp_server(
        &self,
        device_id: &str,
        id: &str,
        done_url: &str,
    ) -> Managed<McpSignIn> {
        let started = self
            .manage(device_id, methods::START_MCP_AUTH, json!({ "id": id }))
            .await?;
        let flow_id = started["flowId"].as_str().unwrap_or_default().to_owned();
        let url = started["authUrl"].as_str().unwrap_or_default().to_owned();
        let port = started["callbackPort"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(0);
        if port != 0 && matches!(self.inner.backend(), Backend::Live(_)) {
            let (client, device, flow) = (self.clone(), device_id.to_owned(), flow_id.clone());
            let listening =
                crate::providers::relay_callbacks(&flow_id, port, done_url, move |path| {
                    let (client, device, flow) = (client.clone(), device.clone(), flow.clone());
                    async move {
                        client
                            .inner
                            .host_rpc(
                                &device,
                                methods::RELAY_MCP_AUTH_CALLBACK,
                                json!({ "flowId": flow, "path": path }),
                            )
                            .await
                            .ok()
                            .and_then(|v| v["status"].as_u64())
                            .unwrap_or(0)
                    }
                })
                .await;
            if let Err(error) = listening {
                self.cancel_mcp_sign_in(device_id, &flow_id).await;
                return Err(ManageError::Failed(
                    error
                        .to_string()
                        .trim_start_matches("host error: ")
                        .to_owned(),
                ));
            }
        }
        Ok(McpSignIn { flow_id, url })
    }

    pub async fn poll_mcp_sign_in(
        &self,
        device_id: &str,
        flow_id: &str,
    ) -> Managed<McpSignInStatus> {
        let poll = self
            .manage(
                device_id,
                methods::POLL_MCP_AUTH,
                json!({ "flowId": flow_id }),
            )
            .await?;
        let status = match poll["status"].as_str().unwrap_or_default() {
            "completed" => McpSignInStatus::Done,
            "failed" => McpSignInStatus::Failed(
                poll["error"]
                    .as_str()
                    .unwrap_or("The sign-in didn't finish")
                    .to_owned(),
            ),
            "cancelled" => McpSignInStatus::Cancelled,
            _ => return Ok(McpSignInStatus::Waiting),
        };
        crate::providers::stop_relay(flow_id);
        Ok(status)
    }

    pub async fn cancel_mcp_sign_in(&self, device_id: &str, flow_id: &str) {
        crate::providers::stop_relay(flow_id);
        let _ = self
            .manage(
                device_id,
                methods::CANCEL_MCP_AUTH,
                json!({ "flowId": flow_id }),
            )
            .await;
    }
}

// Skills.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillAgent {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCopy {
    pub harness: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub title: String,
    pub description: String,
    /// Its folder as the desktop shows it, home as `~`.
    pub folder: String,
    pub agents: Vec<String>,
    /// The person's own, on disk: it can be uninstalled.
    pub removable: bool,
    pub copies: Vec<SkillCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skills {
    pub agents: Vec<SkillAgent>,
    pub skills: Vec<SkillInfo>,
}

/// The computer's home isn't known here: a user folder is read as one.
fn shown_folder(path: &str) -> String {
    let folder = path
        .strip_suffix("/SKILL.md")
        .or_else(|| path.strip_suffix("\\SKILL.md"))
        .unwrap_or(path);
    let parts: Vec<&str> = folder.splitn(4, ['/', '\\']).collect();
    match parts.as_slice() {
        ["", "Users" | "home", _, rest] => format!("~/{rest}"),
        [drive, "Users", _, rest] if drive.ends_with(':') => {
            format!("~/{}", rest.replace('\\', "/"))
        }
        _ => folder.to_owned(),
    }
}

impl Client {
    /// Every agent's skills on the computer, byte-equal copies under one name as one skill.
    pub async fn skills(&self, device_id: &str) -> Managed<Skills> {
        let offered: Vec<crate::catalog::HarnessInfo> = self
            .list_harnesses(device_id)
            .await
            .into_iter()
            .filter(|h| h.installed && h.enabled != Some(false))
            .collect();
        let lists = futures::future::join_all(offered.iter().map(|harness| async move {
            match self.inner.demo() {
                Some(_) => Ok(Value::Array(crate::demo::plugins::page_skills(
                    device_id,
                    &harness.id,
                ))),
                None => {
                    self.manage(
                        device_id,
                        methods::LIST_SKILLS,
                        json!({ "harness": harness.id }),
                    )
                    .await
                }
            }
        }))
        .await;
        let mut per_harness = Vec::new();
        let mut first_error = None;
        for (harness, listed) in offered.iter().zip(lists) {
            match listed {
                Ok(Value::Array(skills)) if !skills.is_empty() => {
                    per_harness.push((harness.id.clone(), skills))
                }
                Ok(_) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        if per_harness.is_empty()
            && let Some(error @ (ManageError::Offline | ManageError::ConfirmPhone)) = first_error
        {
            return Err(error);
        }
        let agents = offered
            .iter()
            .filter(|h| per_harness.iter().any(|(id, _)| *id == h.id))
            .map(|h| SkillAgent {
                id: h.id.clone(),
                name: h.label.clone(),
            })
            .collect();
        let groups = zeron_proto::skills::group(per_harness, &|skill| {
            skill["digest"].as_str().map(str::to_owned)
        });
        let skills = groups
            .into_iter()
            .map(|g| SkillInfo {
                title: zeron_proto::command_catalog::skill_display_name(&g.name),
                description: g.description,
                folder: shown_folder(&g.path),
                agents: g.harnesses,
                removable: zeron_proto::skills::owner(&g.path)
                    == zeron_proto::skills::Owner::Person,
                copies: g
                    .copies
                    .into_iter()
                    .map(|(harness, path)| SkillCopy { harness, path })
                    .collect(),
                name: g.name,
            })
            .collect();
        Ok(Skills { agents, skills })
    }

    pub async fn read_skill(&self, device_id: &str, skill: &SkillInfo) -> Managed<String> {
        let copy = skill
            .copies
            .first()
            .ok_or_else(|| ManageError::Refused("That skill has no file".into()))?;
        let read = self
            .manage(
                device_id,
                methods::READ_SKILL,
                json!({ "harness": copy.harness, "path": copy.path }),
            )
            .await?;
        Ok(read["text"].as_str().unwrap_or_default().to_owned())
    }

    /// Each of its folders to the Trash on the computer, as the desktop does.
    pub async fn uninstall_skill(&self, device_id: &str, skill: &SkillInfo) -> Managed<Skills> {
        let mut paths = BTreeSet::new();
        let copies: Vec<Value> = skill
            .copies
            .iter()
            .filter(|copy| paths.insert(copy.path.as_str()))
            .map(|copy| json!({ "harness": copy.harness, "path": copy.path }))
            .collect();
        self.manage(
            device_id,
            methods::UNINSTALL_SKILL,
            json!({ "copies": copies }),
        )
        .await?;
        self.skills(device_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_computer_says_becomes_what_the_person_can_do() {
        let method = methods::UPSERT_MCP_SERVER;
        let host = |said: &str| ClientError::HostError(format!("{method}: {said}"));
        assert_eq!(
            classify(method, host(zeron_rpc::DEVICE_UNPROVEN)),
            ManageError::ConfirmPhone
        );
        assert_eq!(
            classify(methods::REVIEW_PLUGIN, ClientError::HostError("ReviewPlugin: review: A review needs Zeron's own consent window (open it there and decide again)".into())),
            ManageError::ConfirmPhone,
            "an older computer refusing an unproven phone"
        );
        assert_eq!(
            classify(
                method,
                host("UpsertMcpServer is only answered over this device's local IPC")
            ),
            ManageError::OlderZeron
        );
        assert_eq!(
            classify(
                methods::UNINSTALL_SKILL,
                ClientError::Unsupported("UninstallSkill on mac".into())
            ),
            ManageError::OlderZeron
        );
        assert_eq!(
            classify(
                method,
                ClientError::HostUnavailable("mac: timed out".into())
            ),
            ManageError::Offline
        );
        assert_eq!(
            classify(
                method,
                host("Another device can't set an MCP server's arguments or environment.")
            ),
            ManageError::Refused(
                "Another device can't set an MCP server's arguments or environment.".into()
            )
        );
    }

    #[test]
    fn a_skill_folder_reads_home_as_a_tilde() {
        assert_eq!(
            shown_folder("/Users/ada/.claude/skills/review/SKILL.md"),
            "~/.claude/skills/review"
        );
        assert_eq!(
            shown_folder("/home/ada/.agents/skills/x/SKILL.md"),
            "~/.agents/skills/x"
        );
        assert_eq!(
            shown_folder("C:\\Users\\ada\\.codex\\skills\\x\\SKILL.md"),
            "~/.codex/skills/x"
        );
        assert_eq!(shown_folder("/srv/skills/x/SKILL.md"), "/srv/skills/x");
    }
}
