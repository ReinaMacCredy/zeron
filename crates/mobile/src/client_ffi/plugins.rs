//! The Plugins page's bridge: one computer's plugins, MCP servers and skills, and confirming this
//! phone so that computer lets it change what its own window can.

use std::sync::Arc;

use zeron_client as zc;
use zeron_client::plugins as zp;

use super::{CoreClient, CoreResult, on_runtime};

/// Where the platform keeps this phone's private key, by account: on iOS a Keychain item
/// readable on this device only, after first unlock, never synced or backed up.
#[uniffi::export(with_foreign)]
pub trait DeviceKeyStore: Send + Sync {
    fn load(&self, account: String) -> Option<Vec<u8>>;
    fn save(&self, account: String, pkcs8: Vec<u8>) -> bool;
    fn clear(&self, account: String);
}

struct KeyStoreBridge(Arc<dyn DeviceKeyStore>);

impl zc::device_key::DeviceKeyStore for KeyStoreBridge {
    fn load(&self, account: &str) -> Option<Vec<u8>> {
        self.0.load(account.to_owned())
    }

    fn save(&self, account: &str, pkcs8: &[u8]) -> bool {
        self.0.save(account.to_owned(), pkcs8.to_vec())
    }

    fn clear(&self, account: &str) {
        self.0.clear(account.to_owned());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceKeyState {
    Confirmed,
    /// A fresh sign-in confirms it: open [`device_confirm_url`], then [`CoreClient::confirm_device`].
    NeedsSignIn,
}

impl From<zc::device_key::DeviceKeyState> for DeviceKeyState {
    fn from(state: zc::device_key::DeviceKeyState) -> Self {
        match state {
            zc::device_key::DeviceKeyState::Confirmed => Self::Confirmed,
            zc::device_key::DeviceKeyState::NeedsSignIn => Self::NeedsSignIn,
        }
    }
}

/// The fresh sign-in that confirms this phone, opened the way the phone signs in.
#[uniffi::export]
pub fn device_confirm_url(state: String) -> String {
    zc::auth::device_confirm_url(&state)
}

/// What a page call ran into, as the person can act on it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ManageProblem {
    /// This phone isn't confirmed yet.
    ConfirmPhone,
    OlderZeron {
        device: String,
    },
    Offline {
        device: String,
    },
    /// The computer said no, in its own words.
    Refused {
        message: String,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ManageFailure {
    #[error("confirm this phone first")]
    ConfirmPhone,
    #[error("{device} runs an older Zeron")]
    OlderZeron { device: String },
    #[error("{device} is offline")]
    Offline { device: String },
    #[error("{message}")]
    Refused { message: String },
    #[error("{message}")]
    Failed { message: String },
}

fn problem(client: &zc::Client, device_id: &str, error: zp::ManageError) -> ManageProblem {
    let device = || {
        client
            .workspace()
            .devices
            .iter()
            .find(|d| d.id == device_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| device_id.to_owned())
    };
    match error {
        zp::ManageError::ConfirmPhone => ManageProblem::ConfirmPhone,
        zp::ManageError::OlderZeron => ManageProblem::OlderZeron { device: device() },
        zp::ManageError::Offline => ManageProblem::Offline { device: device() },
        zp::ManageError::Refused(message) => ManageProblem::Refused { message },
        zp::ManageError::Failed(message) => ManageProblem::Failed { message },
    }
}

impl From<ManageProblem> for ManageFailure {
    fn from(problem: ManageProblem) -> Self {
        match problem {
            ManageProblem::ConfirmPhone => Self::ConfirmPhone,
            ManageProblem::OlderZeron { device } => Self::OlderZeron { device },
            ManageProblem::Offline { device } => Self::Offline { device },
            ManageProblem::Refused { message } => Self::Refused { message },
            ManageProblem::Failed { message } => Self::Failed { message },
        }
    }
}

type Managed<T> = Result<T, ManageFailure>;

async fn managed<T, F>(client: &zc::Client, device_id: &str, fut: F) -> Managed<T>
where
    F: std::future::Future<Output = zp::Managed<T>> + Send + 'static,
    T: Send + 'static,
{
    match zc::runtime::run(async move { Ok::<_, zc::ClientError>(fut.await) }).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(problem(client, device_id, error).into()),
        Err(error) => Err(ManageFailure::Failed {
            message: error.to_string(),
        }),
    }
}

// Plugins.

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PluginStatus {
    On,
    Off,
    Waiting,
    Changed,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginAsk {
    pub permission: String,
    pub title: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub status: PluginStatus,
    pub builtin: bool,
    pub own: bool,
    pub asks: Vec<PluginAsk>,
    pub icon_svg: Option<String>,
    pub error: Option<String>,
    pub update: Option<String>,
    /// Passed back to allow or decline it, so it's this version that's decided.
    pub hash: String,
}

fn plugin(p: zp::PluginInfo) -> PluginInfo {
    PluginInfo {
        id: p.id,
        name: p.name,
        version: p.version,
        description: p.description,
        author: p.author,
        status: match p.status {
            zp::PluginStatus::On => PluginStatus::On,
            zp::PluginStatus::Off => PluginStatus::Off,
            zp::PluginStatus::Waiting => PluginStatus::Waiting,
            zp::PluginStatus::Changed => PluginStatus::Changed,
            zp::PluginStatus::Broken => PluginStatus::Broken,
        },
        builtin: p.builtin,
        own: p.own,
        asks: p
            .asks
            .into_iter()
            .map(|a| PluginAsk {
                permission: a.permission,
                title: a.title,
                detail: a.detail,
            })
            .collect(),
        icon_svg: p.icon_svg,
        error: p.error,
        update: p.update,
        hash: p.hash,
    }
}

fn plugins(list: Vec<zp::PluginInfo>) -> Vec<PluginInfo> {
    list.into_iter().map(plugin).collect()
}

#[uniffi::export(with_foreign)]
pub trait PluginsListener: Send + Sync {
    fn plugins(&self, plugins: Vec<PluginInfo>);
    fn failed(&self, problem: ManageProblem);
}

// MCP servers.

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum McpStatus {
    Connected,
    NeedsSignIn,
    SigningIn,
    SignInAgain,
    Error,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpServerInfo {
    pub id: String,
    pub name: String,
    pub preset: Option<String>,
    pub status: McpStatus,
    pub enabled: bool,
    /// It runs a command on the computer: switched or removed from here, never changed.
    pub runs_command: bool,
    pub address: Option<String>,
    pub synced: bool,
    pub signs_in: bool,
    pub account: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpPresetInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub signs_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpServers {
    pub servers: Vec<McpServerInfo>,
    /// The built-in services not added yet.
    pub presets: Vec<McpPresetInfo>,
    pub vault: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct McpSignIn {
    pub flow_id: String,
    /// Opened in the browser; it comes back to this phone, which hands it to the computer.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum McpSignInStatus {
    Waiting,
    Done,
    Failed { message: String },
    Cancelled,
}

fn servers(s: zp::McpServers) -> McpServers {
    McpServers {
        servers: s
            .servers
            .into_iter()
            .map(|s| McpServerInfo {
                id: s.id,
                name: s.name,
                preset: s.preset,
                status: match s.status {
                    zp::McpStatus::Connected => McpStatus::Connected,
                    zp::McpStatus::NeedsSignIn => McpStatus::NeedsSignIn,
                    zp::McpStatus::SigningIn => McpStatus::SigningIn,
                    zp::McpStatus::SignInAgain => McpStatus::SignInAgain,
                    zp::McpStatus::Error => McpStatus::Error,
                    zp::McpStatus::Off => McpStatus::Off,
                },
                enabled: s.enabled,
                runs_command: s.runs_command,
                address: s.address,
                synced: s.synced,
                signs_in: s.signs_in,
                account: s.account,
                error: s.error,
            })
            .collect(),
        presets: s
            .presets
            .into_iter()
            .map(|p| McpPresetInfo {
                id: p.id,
                name: p.name,
                description: p.description,
                signs_in: p.signs_in,
            })
            .collect(),
        vault: s.vault,
    }
}

#[uniffi::export(with_foreign)]
pub trait McpServersListener: Send + Sync {
    fn servers(&self, servers: McpServers);
    fn failed(&self, problem: ManageProblem);
}

// Skills.

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillAgent {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillCopy {
    pub harness: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SkillInfo {
    pub name: String,
    pub title: String,
    pub description: String,
    pub folder: String,
    /// The agents that have it, by id.
    pub agents: Vec<String>,
    pub removable: bool,
    /// Where each agent lists it; passed back to read or uninstall it.
    pub copies: Vec<SkillCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Skills {
    pub agents: Vec<SkillAgent>,
    pub skills: Vec<SkillInfo>,
}

impl From<zp::SkillInfo> for SkillInfo {
    fn from(s: zp::SkillInfo) -> Self {
        Self {
            name: s.name,
            title: s.title,
            description: s.description,
            folder: s.folder,
            agents: s.agents,
            removable: s.removable,
            copies: s
                .copies
                .into_iter()
                .map(|c| SkillCopy {
                    harness: c.harness,
                    path: c.path,
                })
                .collect(),
        }
    }
}

impl From<SkillInfo> for zp::SkillInfo {
    fn from(s: SkillInfo) -> Self {
        Self {
            name: s.name,
            title: s.title,
            description: s.description,
            folder: s.folder,
            agents: s.agents,
            removable: s.removable,
            copies: s
                .copies
                .into_iter()
                .map(|c| zp::SkillCopy {
                    harness: c.harness,
                    path: c.path,
                })
                .collect(),
        }
    }
}

fn skills(s: zp::Skills) -> Skills {
    Skills {
        agents: s
            .agents
            .into_iter()
            .map(|a| SkillAgent {
                id: a.id,
                name: a.name,
            })
            .collect(),
        skills: s.skills.into_iter().map(Into::into).collect(),
    }
}

/// A page's live list; dropping it stops following.
#[derive(uniffi::Object)]
pub struct ManageWatch(#[allow(dead_code)] zp::ManageWatch);

struct PluginsBridge(zc::Client, String, Arc<dyn PluginsListener>);

impl zp::PluginsSink for PluginsBridge {
    fn plugins(&self, list: Vec<zp::PluginInfo>) {
        self.2.plugins(plugins(list));
    }

    fn failed(&self, error: zp::ManageError) {
        self.2.failed(problem(&self.0, &self.1, error));
    }
}

struct McpBridge(zc::Client, String, Arc<dyn McpServersListener>);

impl zp::McpServersSink for McpBridge {
    fn servers(&self, list: zp::McpServers) {
        self.2.servers(servers(list));
    }

    fn failed(&self, error: zp::ManageError) {
        self.2.failed(problem(&self.0, &self.1, error));
    }
}

#[uniffi::export]
impl CoreClient {
    /// Set once after sign-in, before the page: a sign-in just made registers this phone at once.
    pub async fn set_device_key_store(
        &self,
        store: Arc<dyn DeviceKeyStore>,
    ) -> CoreResult<DeviceKeyState> {
        let client = self.client.clone();
        on_runtime(async move {
            client
                .set_device_key_store(Arc::new(KeyStoreBridge(store)))
                .await
        })
        .await
        .map(Into::into)
    }

    pub fn device_key_state(&self) -> DeviceKeyState {
        self.client.device_key_state().into()
    }

    /// Whether this phone's key still stands with the edge (one revoked elsewhere needs confirming again).
    pub async fn refresh_device_key(&self) -> CoreResult<DeviceKeyState> {
        let client = self.client.clone();
        on_runtime(async move { client.refresh_device_key().await })
            .await
            .map(Into::into)
    }

    /// Finishes confirming this phone with the code [`device_confirm_url`]'s sign-in came back with.
    pub async fn confirm_device(&self, code: String) -> CoreResult<DeviceKeyState> {
        let client = self.client.clone();
        on_runtime(async move { client.confirm_device(&code).await })
            .await
            .map(Into::into)
    }

    /// Before signing out: revokes this phone's key where it can and forgets it.
    pub async fn retire_device_key(&self) {
        let client = self.client.clone();
        let _ = on_runtime(async move {
            client.retire_device_key().await;
            Ok(())
        })
        .await;
    }

    pub async fn plugins(&self, device_id: String) -> Managed<Vec<PluginInfo>> {
        let client = self.client.clone();
        let device = device_id.clone();
        managed(&self.client, &device_id, async move {
            client.plugins(&device).await
        })
        .await
        .map(plugins)
    }

    pub fn watch_plugins(
        &self,
        device_id: String,
        listener: Arc<dyn PluginsListener>,
    ) -> Arc<ManageWatch> {
        let sink = Arc::new(PluginsBridge(
            self.client.clone(),
            device_id.clone(),
            listener,
        ));
        Arc::new(ManageWatch(self.client.watch_plugins(&device_id, sink)))
    }

    pub async fn set_plugin_on(
        &self,
        device_id: String,
        id: String,
        on: bool,
    ) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.set_plugin_on(&device, &id, on).await
        })
        .await
        .map(plugins)
    }

    pub async fn install_plugin(&self, device_id: String, url: String) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.install_plugin(&device, &url).await
        })
        .await
        .map(plugins)
    }

    pub async fn check_plugin_updates(&self, device_id: String) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.check_plugin_updates(&device).await
        })
        .await
        .map(plugins)
    }

    pub async fn update_plugin(&self, device_id: String, id: String) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.update_plugin(&device, &id).await
        })
        .await
        .map(plugins)
    }

    pub async fn remove_plugin(&self, device_id: String, id: String) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.remove_plugin(&device, &id).await
        })
        .await
        .map(plugins)
    }

    pub async fn allow_plugin(
        &self,
        device_id: String,
        id: String,
        hash: String,
    ) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.allow_plugin(&device, &id, &hash).await
        })
        .await
        .map(plugins)
    }

    pub async fn decline_plugin(
        &self,
        device_id: String,
        id: String,
        hash: String,
    ) -> Managed<Vec<PluginInfo>> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.decline_plugin(&device, &id, &hash).await
        })
        .await
        .map(plugins)
    }

    pub async fn mcp_servers(&self, device_id: String) -> Managed<McpServers> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.mcp_servers(&device).await
        })
        .await
        .map(servers)
    }

    pub fn watch_mcp_servers(
        &self,
        device_id: String,
        listener: Arc<dyn McpServersListener>,
    ) -> Arc<ManageWatch> {
        let sink = Arc::new(McpBridge(self.client.clone(), device_id.clone(), listener));
        Arc::new(ManageWatch(self.client.watch_mcp_servers(&device_id, sink)))
    }

    pub async fn add_mcp_preset(&self, device_id: String, preset: String) -> Managed<McpServers> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.add_mcp_preset(&device, &preset).await
        })
        .await
        .map(servers)
    }

    /// A server by its https address; one that runs a command is added on the computer itself.
    pub async fn add_mcp_server(
        &self,
        device_id: String,
        name: String,
        url: String,
        signs_in: bool,
    ) -> Managed<McpServers> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.add_mcp_server(&device, &name, &url, signs_in).await
        })
        .await
        .map(servers)
    }

    pub async fn set_mcp_server_enabled(
        &self,
        device_id: String,
        id: String,
        enabled: bool,
    ) -> Managed<McpServers> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.set_mcp_server_enabled(&device, &id, enabled).await
        })
        .await
        .map(servers)
    }

    pub async fn remove_mcp_server(&self, device_id: String, id: String) -> Managed<McpServers> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.remove_mcp_server(&device, &id).await
        })
        .await
        .map(servers)
    }

    /// `done_url` is where the browser goes once the computer took the sign-in (the app's own link).
    pub async fn sign_in_mcp_server(
        &self,
        device_id: String,
        id: String,
        done_url: String,
    ) -> Managed<McpSignIn> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.sign_in_mcp_server(&device, &id, &done_url).await
        })
        .await
        .map(|s| McpSignIn {
            flow_id: s.flow_id,
            url: s.url,
        })
    }

    pub async fn poll_mcp_sign_in(
        &self,
        device_id: String,
        flow_id: String,
    ) -> Managed<McpSignInStatus> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.poll_mcp_sign_in(&device, &flow_id).await
        })
        .await
        .map(|status| match status {
            zp::McpSignInStatus::Waiting => McpSignInStatus::Waiting,
            zp::McpSignInStatus::Done => McpSignInStatus::Done,
            zp::McpSignInStatus::Failed(message) => McpSignInStatus::Failed { message },
            zp::McpSignInStatus::Cancelled => McpSignInStatus::Cancelled,
        })
    }

    pub async fn cancel_mcp_sign_in(&self, device_id: String, flow_id: String) {
        let client = self.client.clone();
        let _ = on_runtime(async move {
            client.cancel_mcp_sign_in(&device_id, &flow_id).await;
            Ok(())
        })
        .await;
    }

    pub async fn skills(&self, device_id: String) -> Managed<Skills> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.skills(&device).await
        })
        .await
        .map(skills)
    }

    pub async fn read_skill(&self, device_id: String, skill: SkillInfo) -> Managed<String> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.read_skill(&device, &skill.into()).await
        })
        .await
    }

    pub async fn uninstall_skill(&self, device_id: String, skill: SkillInfo) -> Managed<Skills> {
        let (client, device) = (self.client.clone(), device_id.clone());
        managed(&self.client, &device_id, async move {
            client.uninstall_skill(&device, &skill.into()).await
        })
        .await
        .map(skills)
    }
}
