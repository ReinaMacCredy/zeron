use std::sync::{Arc, Mutex};
use std::time::Duration;

use zeron_proto::model_switch::{ModelSwitchPrompt, model_switch_prompt, provider_switch_prompt};
use zeron_proto::picker::{catalog_error_text, detach_profile, savable};
use zeron_proto::{
    AgentProfile, AgentProfilesSnapshot, ChatConfig, HarnessId, ProviderInstance,
    ProviderInstancesSnapshot,
};
use zeron_rpc::methods;

use crate::catalog::{self, HarnessInfo, ModelInfo};
use crate::client::Backend;
use crate::cloud::CLOUD_CATALOG;
use crate::error::{ClientError, Result};
use crate::{Client, lock};

/// How long a provider with nothing known may stay on "Loading models…".
const PATIENCE: Duration = Duration::from_secs(10);
pub const NOT_LOADED: &str = "Couldn't load models";

/// An agent, or one of the accounts it was given on its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProvider {
    pub harness: String,
    pub instance_id: Option<String>,
}

impl ModelProvider {
    pub fn agent(harness: &str) -> Self {
        Self {
            harness: harness.to_owned(),
            instance_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuModels {
    Loading,
    Ready(Vec<ModelInfo>),
    /// Why the device could not list them, or nothing when it has not answered.
    Failed(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuGroup {
    pub provider: ModelProvider,
    /// The account's name; an agent's own sign-in has none.
    pub account: Option<String>,
    pub models: MenuModels,
}

/// What a menu lists beside the providers it is opened with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuScope {
    pub agents: bool,
    pub accounts: bool,
}

/// The models a device offers: what it last said at once, then each provider's own answer.
pub struct ModelMenu {
    client: Client,
    shelf: Arc<Shelf>,
}

struct Shelf {
    device_id: String,
    first: Vec<ModelProvider>,
    scope: MenuScope,
    known: catalog::DeviceCatalog,
    listed: Mutex<Listed>,
    changed: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Listed {
    harnesses: Vec<HarnessInfo>,
    instances: Vec<ProviderInstance>,
    groups: Vec<MenuGroup>,
}

impl ModelMenu {
    pub fn harnesses(&self) -> Vec<HarnessInfo> {
        lock(&self.shelf.listed).harnesses.clone()
    }

    pub fn groups(&self) -> Vec<MenuGroup> {
        lock(&self.shelf.listed).groups.clone()
    }

    pub fn retry(&self, provider: &ModelProvider) {
        let answered = {
            let mut listed = lock(&self.shelf.listed);
            let Some(group) = listed.groups.iter_mut().find(|g| g.provider == *provider) else {
                return;
            };
            let answered = matches!(group.models, MenuModels::Failed(Some(_)));
            group.models = MenuModels::Loading;
            answered
        };
        (self.shelf.changed)();
        self.shelf.ask(&self.client, provider.clone(), answered);
    }
}

impl Shelf {
    /// Returns the providers it lists for the first time; one already listed keeps its place.
    fn arrange(&self, listed: &mut Listed) -> Vec<ModelProvider> {
        let mut wanted = self.first.clone();
        if self.scope.agents {
            let offered = listed.harnesses.iter().filter(|h| h.offered());
            wanted.extend(offered.map(|h| ModelProvider::agent(&h.id)));
        } else {
            wanted.extend(self.first.iter().map(|p| ModelProvider::agent(&p.harness)));
        }
        if self.scope.accounts {
            wanted.extend(listed.instances.iter().map(|instance| ModelProvider {
                harness: harness_wire(instance.driver),
                instance_id: Some(instance.id.clone()),
            }));
        }
        listed.groups.retain(|g| wanted.contains(&g.provider));
        let mut new = Vec::new();
        for provider in wanted {
            if listed.groups.iter().any(|g| g.provider == provider) {
                continue;
            }
            let known = match &provider.instance_id {
                Some(id) => self.known.instance_models.get(id),
                None => self.known.models.get(&provider.harness),
            };
            listed.groups.push(MenuGroup {
                provider: provider.clone(),
                account: None,
                models: known.map_or(MenuModels::Loading, |list| MenuModels::Ready(list.clone())),
            });
            new.push(provider);
        }
        for group in &mut listed.groups {
            let id = group.provider.instance_id.as_ref();
            let instance = listed.instances.iter().find(|i| Some(&i.id) == id);
            group.account = instance.map(|i| i.label.clone());
        }
        new
    }

    fn update(self: &Arc<Self>, client: &Client, apply: impl FnOnce(&mut Listed)) {
        let (new, changed) = {
            let mut listed = lock(&self.listed);
            let before = (listed.harnesses.clone(), listed.groups.clone());
            apply(&mut listed);
            let new = self.arrange(&mut listed);
            (
                new,
                before != (listed.harnesses.clone(), listed.groups.clone()),
            )
        };
        for provider in new {
            self.ask(client, provider, false);
        }
        if changed {
            (self.changed)();
        }
    }

    fn ask(self: &Arc<Self>, client: &Client, provider: ModelProvider, force: bool) {
        let (client, device_id, shelf) =
            (client.clone(), self.device_id.clone(), Arc::downgrade(self));
        crate::runtime::handle().spawn(async move {
            let settle = |answer| {
                if let Some(shelf) = shelf.upgrade() {
                    shelf.settle(&provider, answer);
                }
            };
            let mut call = std::pin::pin!(client.ask_models(&device_id, &provider, force));
            let answer = match tokio::time::timeout(PATIENCE, &mut call).await {
                Ok(answer) => answer,
                Err(_) => {
                    settle(Err(None));
                    call.await
                }
            };
            settle(answer.map_err(|err| {
                Some(match err {
                    ClientError::HostError(message) => catalog_error_text(&message).to_owned(),
                    err => err.to_string(),
                })
            }));
        });
    }

    fn settle(
        &self,
        provider: &ModelProvider,
        answer: std::result::Result<Vec<ModelInfo>, Option<String>>,
    ) {
        let next = match answer {
            Ok(list) => MenuModels::Ready(list),
            Err(why) => MenuModels::Failed(why),
        };
        {
            let mut listed = lock(&self.listed);
            let Some(group) = listed.groups.iter_mut().find(|g| g.provider == *provider) else {
                return;
            };
            let models =
                |models: &MenuModels| matches!(models, MenuModels::Ready(list) if !list.is_empty());
            if group.models == next || models(&group.models) && !models(&next) {
                return;
            }
            group.models = next;
        }
        (self.changed)();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileRow {
    pub id: String,
    pub name: String,
    pub line: String,
    pub active: bool,
    pub drift: Option<String>,
    pub savable: bool,
}

pub fn harness_wire(harness: HarnessId) -> String {
    serde_json::to_value(harness)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|err| ClientError::HostError(err.to_string()))
}

impl Client {
    pub async fn list_provider_instances(&self, device_id: &str) -> Result<Vec<ProviderInstance>> {
        let reply = self
            .inner
            .host_rpc(
                device_id,
                methods::LIST_PROVIDER_INSTANCES,
                serde_json::json!({}),
            )
            .await?;
        let instances = decode::<ProviderInstancesSnapshot>(reply)?.instances;
        self.catalogs().put_instances(device_id, &instances);
        Ok(instances)
    }

    pub fn open_model_menu(
        &self,
        device_id: &str,
        first: Vec<ModelProvider>,
        scope: MenuScope,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> ModelMenu {
        let mut known = self.known_catalog(device_id);
        let harnesses = scope.agents.then(|| {
            let known = known.harnesses.take();
            known.unwrap_or_else(catalog::fallback_harnesses)
        });
        let listed = Listed {
            harnesses: harnesses.unwrap_or_default(),
            instances: std::mem::take(&mut known.instances),
            groups: Vec::new(),
        };
        let shelf = Arc::new(Shelf {
            device_id: device_id.to_owned(),
            first,
            scope,
            known,
            listed: Mutex::new(listed),
            changed: Box::new(changed),
        });
        let new = shelf.arrange(&mut lock(&shelf.listed));
        for provider in new {
            shelf.ask(self, provider, false);
        }
        if scope.agents {
            let (client, open) = (self.clone(), Arc::downgrade(&shelf));
            let device_id = device_id.to_owned();
            crate::runtime::handle().spawn(async move {
                let list = client.list_harnesses(&device_id).await;
                if let Some(shelf) = open.upgrade() {
                    shelf.update(&client, |listed| listed.harnesses = list);
                }
            });
        }
        if scope.accounts {
            let (client, open) = (self.clone(), Arc::downgrade(&shelf));
            let device_id = device_id.to_owned();
            crate::runtime::handle().spawn(async move {
                if let Ok(list) = client.list_provider_instances(&device_id).await
                    && let Some(shelf) = open.upgrade()
                {
                    shelf.update(&client, |listed| listed.instances = list);
                }
            });
        }
        ModelMenu {
            client: self.clone(),
            shelf,
        }
    }

    pub fn known_models(&self, device_id: &str, harness: &str) -> Vec<ModelInfo> {
        let known = self.known_catalog(device_id).models.remove(harness);
        known.unwrap_or_default()
    }

    fn known_catalog(&self, device_id: &str) -> catalog::DeviceCatalog {
        let cloud = zeron_proto::is_cloud_device(device_id, "");
        self.catalogs()
            .load(if cloud { CLOUD_CATALOG } else { device_id })
    }

    pub(crate) fn catalogs(&self) -> catalog::DiskCatalog {
        catalog::DiskCatalog::new(&self.inner.config.data_dir)
    }

    /// `Err` when the device has not listed them, whatever is known of it.
    pub(crate) async fn ask_models(
        &self,
        device_id: &str,
        provider: &ModelProvider,
        force: bool,
    ) -> Result<Vec<ModelInfo>> {
        let harness = &provider.harness;
        match self.inner.backend() {
            Backend::Demo(demo) if provider.instance_id.is_none() => {
                return Ok(demo.list_models(harness).await);
            }
            Backend::Live(_) if zeron_proto::is_cloud_device(device_id, "") => {
                return Ok(self.cloud_models(harness).await);
            }
            _ => {}
        }
        let mut params = serde_json::json!({ "harness": harness });
        if let Some(id) = &provider.instance_id {
            params["instanceId"] = id.as_str().into();
        }
        if force {
            params["force"] = true.into();
        }
        let reply = self
            .inner
            .host_rpc(device_id, methods::LIST_MODELS, params)
            .await?;
        let list =
            catalog::decode_models(reply).map_err(|err| ClientError::HostError(err.to_string()))?;
        let list = catalog::normalize_models(harness, list);
        match &provider.instance_id {
            _ if list.is_empty() => {}
            Some(id) => self.catalogs().put_instance_models(device_id, id, &list),
            None if list == self.known_models(device_id, harness) => {}
            None => {
                self.catalogs().put_models(device_id, harness, &list);
                self.inner.recompute_workspace();
            }
        }
        Ok(list)
    }

    pub async fn list_agent_profiles(&self, device_id: &str) -> Result<Vec<AgentProfile>> {
        let reply = self
            .inner
            .host_rpc(
                device_id,
                methods::LIST_AGENT_PROFILES,
                serde_json::json!({}),
            )
            .await?;
        Ok(decode::<AgentProfilesSnapshot>(reply)?.profiles)
    }

    fn chat_device_and_config(&self, chat_id: &str) -> Result<(String, ChatConfig)> {
        let chat = self
            .inner
            .workspace
            .chat(chat_id)
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        let config = chat
            .config
            .ok_or_else(|| ClientError::NotFound(chat_id.to_owned()))?;
        Ok((chat.device_id, config))
    }

    async fn agent_profile(&self, device_id: &str, profile_id: &str) -> Result<AgentProfile> {
        self.list_agent_profiles(device_id)
            .await?
            .into_iter()
            .find(|profile| profile.id == profile_id)
            .ok_or_else(|| ClientError::NotFound(profile_id.to_owned()))
    }

    async fn chat_profile(
        &self,
        chat_id: &str,
        profile_id: &str,
    ) -> Result<(String, ChatConfig, AgentProfile)> {
        let (device_id, config) = self.chat_device_and_config(chat_id)?;
        let profile = self.agent_profile(&device_id, profile_id).await?;
        Ok((device_id, config, profile))
    }

    pub async fn profile_rows(&self, chat_id: &str) -> Result<Vec<ProfileRow>> {
        let (device_id, config) = self.chat_device_and_config(chat_id)?;
        self.draft_profile_rows(&device_id, config).await
    }

    pub async fn draft_profile_rows(
        &self,
        device_id: &str,
        mut config: ChatConfig,
    ) -> Result<Vec<ProfileRow>> {
        // Applying a profile rewrites the profile id that ties a Bot's chat to its Bot.
        if let Some(id) = config.profile_id.as_deref()
            && self.bots().iter().any(|(bot, _)| bot.profile.id == id)
        {
            return Ok(Vec::new());
        }
        let profiles = self.list_agent_profiles(device_id).await?;
        let harness = harness_wire(config.harness);
        let models = self.list_models(device_id, &harness).await;
        let options = config
            .model
            .as_deref()
            .and_then(|id| models.iter().find(|m| m.id == id))
            .map(|m| m.options.clone())
            .unwrap_or_default();
        for option in &options {
            config
                .model_options
                .entry(option.id.clone())
                .or_insert_with(|| serde_json::Value::String(option.default_choice.clone()));
        }
        Ok(profiles
            .iter()
            .map(|profile| {
                let wire = harness_wire(profile.harness);
                let label = |model: &str| catalog::model_label(&wire, model);
                let active = config.profile_id.as_deref() == Some(profile.id.as_str());
                let drift = if active {
                    profile.drift(&config)
                } else {
                    Vec::new()
                };
                ProfileRow {
                    id: profile.id.clone(),
                    name: profile.name.clone(),
                    line: profile.line(profile.model.as_deref().map(label).as_deref()),
                    active,
                    drift: (!drift.is_empty()).then(|| {
                        profile.drift_line(&drift, &config, label, |key| {
                            options
                                .iter()
                                .find(|option| option.id == key)
                                .map_or(key, |option| option.label.as_str())
                                .to_owned()
                        })
                    }),
                    savable: savable(&drift),
                }
            })
            .collect())
    }

    pub async fn profile_switch_prompt(
        &self,
        chat_id: &str,
        profile_id: &str,
    ) -> Result<Option<ModelSwitchPrompt>> {
        let (_, config, profile) = self.chat_profile(chat_id, profile_id).await?;
        let harness_changes = config.harness != profile.harness;
        let model_changes = profile
            .model
            .as_ref()
            .is_some_and(|model| config.model.as_ref() != Some(model));
        if !(harness_changes || model_changes) || !self.chat_has_history(chat_id) {
            return Ok(None);
        }
        let from_model = config
            .model
            .as_deref()
            .map(|model| catalog::model_label(&harness_wire(config.harness), model))
            .unwrap_or_default();
        let to_model = profile
            .model
            .as_deref()
            .map(|model| catalog::model_label(&harness_wire(profile.harness), model))
            .unwrap_or_else(|| profile.harness.display_name().to_owned());
        Ok(Some(if harness_changes {
            provider_switch_prompt(
                config.harness.display_name(),
                profile.harness.display_name(),
                &from_model,
                &to_model,
            )
        } else {
            model_switch_prompt(Some(config.harness), &from_model, &to_model)
        }))
    }

    pub async fn apply_agent_profile(
        &self,
        chat_id: &str,
        profile_id: &str,
        note: Option<(String, String)>,
    ) -> Result<()> {
        let (_, mut config, profile) = self.chat_profile(chat_id, profile_id).await?;
        profile.apply_to(&mut config);
        match note {
            Some((note, hint)) => {
                self.set_session_config_noted(chat_id, &config, &note, &hint)
                    .await
            }
            None => self.set_session_config(chat_id, &config),
        }
    }

    pub async fn apply_draft_profile(
        &self,
        device_id: &str,
        mut config: ChatConfig,
        profile_id: &str,
    ) -> Result<ChatConfig> {
        self.agent_profile(device_id, profile_id)
            .await?
            .apply_to(&mut config);
        Ok(config)
    }

    pub fn detach_agent_profile(&self, chat_id: &str) -> Result<()> {
        let (_, mut config) = self.chat_device_and_config(chat_id)?;
        detach_profile(&mut config);
        self.set_session_config(chat_id, &config)
    }

    pub async fn save_chat_into_profile(&self, chat_id: &str, profile_id: &str) -> Result<()> {
        let (device_id, config) = self.chat_device_and_config(chat_id)?;
        self.save_draft_into_profile(&device_id, &config, profile_id)
            .await
    }

    pub async fn save_draft_into_profile(
        &self,
        device_id: &str,
        config: &ChatConfig,
        profile_id: &str,
    ) -> Result<()> {
        let profile = self.agent_profile(device_id, profile_id).await?;
        let params =
            serde_json::json!({ "profileId": profile.id, "profile": profile.absorb(&config) });
        self.inner
            .host_rpc(device_id, methods::UPSERT_AGENT_PROFILE, params)
            .await?;
        Ok(())
    }
}
