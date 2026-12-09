use serde_json::{Value, json};
use zeron_proto::{AgentProfile, AgentProfileDraft, Bot, BotAvatar, BotPatch, ChatConfig};
use zeron_rpc::{Caller, RpcError, RpcReply, methods};

use super::EngineRpc;
use super::tasks::failed;
use crate::agent_profiles::normalize_draft;
use crate::plugins::bots;

fn draft_of(name: String, config: &ChatConfig) -> AgentProfileDraft {
    AgentProfileDraft {
        name,
        harness: config.harness.clone(),
        model: config.model.clone(),
        reasoning: config.reasoning,
        access: Some(config.access),
        model_options: config.model_options.clone(),
        notes: String::new(),
        instructions: config.instructions.clone(),
        disabled_tools: config.disabled_tools.clone(),
    }
}

fn away(device: &str, err: RpcError) -> RpcError {
    match err {
        RpcError::Failed(said) if !said.starts_with("cannot reach device") => {
            RpcError::Failed(said)
        }
        other => RpcError::Failed(format!(
            "{} {device}, which can't be reached right now ({other}).",
            methods::BOT_AWAY
        )),
    }
}

impl EngineRpc {
    fn bot_asked(&self, params: &Value) -> Result<Bot, RpcError> {
        let named = |key: &str| {
            params[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let caller = zeron_rpc::caller();
        let chat = match &caller {
            Caller::Agent { chat: Some(chat) } => Some(chat.clone()),
            _ => named("chat"),
        };
        let bots = self.workspace.read_bots().map_err(failed)?;
        let bot = match chat {
            Some(chat) => self
                .workspace
                .chat(&chat)
                .map_err(failed)?
                .and_then(|chat| bots.into_iter().find(|bot| bot.owns(&chat))),
            None if matches!(caller, Caller::Agent { .. }) => None,
            None => named("botId").and_then(|id| bots.into_iter().find(|bot| bot.profile.id == id)),
        };
        bot.ok_or_else(|| RpcError::Failed(methods::NOT_A_BOT.into()))
    }

    pub(super) async fn bot_files(
        &self,
        method: &str,
        mut params: Value,
    ) -> Result<RpcReply, RpcError> {
        if params.is_null() {
            params = json!({});
        }
        let bot = self.bot_asked(&params)?;
        if method == methods::BOT_SCHEDULE
            && params["action"].as_str().unwrap_or("list") != "list"
            && let Caller::Agent { chat: Some(chat) } = zeron_rpc::caller()
            && self
                .workspace
                .chat(&chat)
                .map_err(failed)?
                .and_then(|chat| chat.config)
                .is_some_and(|config| config.access < bot.profile.access.unwrap_or_default())
        {
            return Err(RpcError::Failed(
                "This chat runs below its Bot's access, so it cannot change the Bot's schedules"
                    .into(),
            ));
        }
        let (on, off) = match method {
            methods::BOT_MEMORY => (bot.memory, "Memory is off for this Bot"),
            _ => (bot.schedules, "Schedules are off for this Bot"),
        };
        if !on {
            return Err(RpcError::Failed(off.into()));
        }
        let Some(sent) = params.as_object_mut() else {
            return Err(RpcError::BadParams("expected an object".into()));
        };
        sent.remove("chat");
        sent.insert("botId".into(), json!(bot.files_key()));
        if let Some(home) = self.bot_home(&bot) {
            // Presence beats every 15 s; a device silent this long would cost a 10 s probe a call.
            if home
                .last_seen_at
                .is_some_and(|at| chrono::Utc::now() - at > chrono::Duration::minutes(3))
            {
                return Err(RpcError::Failed(format!(
                    "{} {}, which is offline.",
                    methods::BOT_AWAY,
                    home.name
                )));
            }
            let asked = json!({ "method": method, "params": params });
            return self
                .ask_home(home.id, asked)
                .await
                .map_err(|err| away(&home.name, err));
        }
        self.answer_bot_files(method.to_owned(), params).await
    }

    // Not async: the relay's future is built here, not inside the caller's.
    fn ask_home(
        &self,
        home: String,
        asked: Value,
    ) -> impl Future<Output = Result<RpcReply, RpcError>> + Send + 'static {
        let rpc = self.clone();
        super::work::fresh(async move { rpc.forward(&home, methods::BOT_FILES_AT, asked).await })
    }

    async fn answer_bot_files(&self, method: String, params: Value) -> Result<RpcReply, RpcError> {
        let data_dir = self.repos.data_dir().to_path_buf();
        let reply = tokio::task::spawn_blocking(move || bots::answer(&data_dir, &method, &params))
            .await
            .map_err(|_| RpcError::Failed("Couldn't reach the Bot's files".into()))?
            .map_err(RpcError::Failed)?;
        RpcReply::value(&reply)
    }

    fn bot_home(&self, bot: &Bot) -> Option<zeron_proto::Device> {
        let home = bot
            .home_device_id
            .as_deref()
            .filter(|home| *home != self.doc_host.device_id())?;
        self.workspace
            .read_devices()
            .ok()?
            .into_iter()
            .find(|device| device.id == home)
    }

    fn set_bot_home(&self, bot: &Bot, device_id: &str) -> Result<(), RpcError> {
        let patch = BotPatch {
            home_device_id: Some(device_id.to_owned()),
            ..Default::default()
        };
        self.workspace
            .update_bot(&bot.profile.id, &patch)
            .map_err(failed)
            .map(drop)
    }

    pub(super) async fn bot_files_at(&self, params: Value) -> Result<RpcReply, RpcError> {
        let method = params["method"]
            .as_str()
            .filter(|method| bots::handles(method))
            .ok_or_else(|| RpcError::BadParams("`method`: BotMemory or BotSchedule".into()))?
            .to_owned();
        let asked = params["params"].clone();
        let own = self.doc_host.device_id();
        let key = asked["botId"].as_str().unwrap_or_default();
        let kept = self
            .workspace
            .read_bots()
            .map_err(failed)?
            .iter()
            .any(|bot| bot.files_key() == key && bot.lives_on(own));
        if !kept {
            return Err(RpcError::Failed(format!(
                "{} doesn't keep that Bot's memory and schedules.",
                self.device_named(own)
            )));
        }
        self.answer_bot_files(method, asked).await
    }

    pub(super) async fn move_bot(&self, params: Value, peer: bool) -> Result<RpcReply, RpcError> {
        let (Some(bot_id), Some(to)) = (params["botId"].as_str(), params["toDeviceId"].as_str())
        else {
            return Err(RpcError::BadParams("expected botId and toDeviceId".into()));
        };
        let bot = self
            .workspace
            .bot(bot_id)
            .ok_or_else(|| RpcError::Failed("Bot no longer exists".into()))?;
        self.carry_bot(&bot, to, peer).await?;
        RpcReply::value(&json!({ "homeDeviceId": to }))
    }

    pub(super) async fn carry_bot(&self, bot: &Bot, to: &str, peer: bool) -> Result<(), RpcError> {
        let own = self.doc_host.device_id();
        if let Some(home) = self.bot_home(bot) {
            if home.id == to {
                return Ok(());
            }
            if peer {
                return Err(RpcError::Failed(
                    "This Bot's home just changed. Try again in a moment.".into(),
                ));
            }
            return self
                .forward(
                    &home.id,
                    methods::MOVE_BOT,
                    json!({ "botId": bot.profile.id, "toDeviceId": to }),
                )
                .await
                .map(drop)
                .map_err(|err| away(&home.name, err));
        }
        if to == own {
            if bot.home_device_id.as_deref() != Some(own) {
                self.set_bot_home(bot, own)?;
            }
            return Ok(());
        }
        let device = self.work_device(to)?;
        let key = bot.files_key().to_owned();
        let _moving = bots::Moving::claim(&key)
            .ok_or_else(|| RpcError::Failed("This Bot is already moving.".into()))?;
        let data_dir = self.repos.data_dir().to_path_buf();
        let files = tokio::task::spawn_blocking({
            let (data_dir, key) = (data_dir.clone(), key.clone());
            move || bots::export(&data_dir, &key)
        })
        .await
        .map_err(|err| RpcError::Failed(err.to_string()))?
        .map_err(RpcError::Failed)?;
        let batches = bots::batches(files.notes);
        let last = batches.len() - 1;
        for (at, notes) in batches.into_iter().enumerate() {
            let mut sent =
                json!({ "botId": bot.profile.id, "key": key, "first": at == 0, "notes": notes });
            if at == last {
                sent["schedules"] = json!(files.schedules);
            }
            self.forward(&device.id, methods::ADOPT_BOT_FILES, sent)
                .await?;
        }
        let aside = tokio::task::spawn_blocking({
            let key = key.clone();
            move || bots::set_aside(&data_dir, &key, "moved")
        })
        .await;
        if !matches!(aside, Ok(Ok(()))) {
            tracing::warn!(bot = %bot.profile.id, "a moved Bot's files stay in place on this device");
        }
        self.set_bot_home(bot, to)
    }

    pub(super) async fn adopt_bot_files(&self, params: Value) -> Result<RpcReply, RpcError> {
        if let Some(why) = self.work_refused() {
            return Err(RpcError::Failed(why));
        }
        let (Some(bot_id), Some(key)) = (params["botId"].as_str(), params["key"].as_str()) else {
            return Err(RpcError::BadParams("expected botId and key".into()));
        };
        let bot = self
            .workspace
            .bot(bot_id)
            .filter(|bot| bot.files_key() == key)
            .ok_or_else(|| {
                RpcError::Failed(format!(
                    "{} doesn't know that Bot yet. Try again once it has synced.",
                    self.device_named(self.doc_host.device_id())
                ))
            })?;
        let (data_dir, key) = (self.repos.data_dir().to_path_buf(), key.to_owned());
        let first = params["first"] == true;
        let notes = params["notes"].as_array().cloned().unwrap_or_default();
        let schedules = params["schedules"].as_array().cloned();
        let adopted = schedules.is_some();
        tokio::task::spawn_blocking(move || {
            bots::stage(&data_dir, &key, first, &notes)?;
            match schedules {
                Some(schedules) => bots::adopt(&data_dir, &key, &schedules),
                None => Ok(()),
            }
        })
        .await
        .map_err(|err| RpcError::Failed(err.to_string()))?
        .map_err(RpcError::Failed)?;
        if adopted {
            self.set_bot_home(&bot, self.doc_host.device_id())?;
        }
        RpcReply::value(&json!({ "adopted": adopted }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_bot(
        &self,
        bot_id: String,
        name: String,
        config: ChatConfig,
        avatar: BotAvatar,
        template: Option<String>,
        space_id: Option<String>,
        pinned: bool,
        draft: bool,
        schedules: bool,
        memory: bool,
    ) -> Result<(), RpcError> {
        if self.workspace.bot(&bot_id).is_some() {
            return Ok(());
        }
        let draft_profile = normalize_draft(draft_of(name, &config)).map_err(failed)?;
        let avatar = avatar
            .normalized()
            .map_err(|part| RpcError::BadParams(format!("invalid avatar: {part}")))?;
        let now = chrono::Utc::now();
        let bot = Bot {
            profile: AgentProfile {
                id: bot_id,
                name: draft_profile.name,
                harness: draft_profile.harness,
                model: draft_profile.model,
                reasoning: draft_profile.reasoning,
                access: draft_profile.access,
                model_options: draft_profile.model_options,
                notes: draft_profile.notes,
                instructions: draft_profile.instructions,
                disabled_tools: draft_profile.disabled_tools,
                by_agent: false,
            },
            avatar,
            chat_id: String::new(),
            pinned,
            order_key: String::new(),
            archived: false,
            unread: false,
            template,
            draft,
            space_id: space_id.filter(|space| !space.is_empty()),
            schedules,
            memory,
            home_device_id: Some(self.doc_host.device_id().to_owned()),
            created_at: now,
            updated_at: now,
        };
        zeron_doc::check_bot_syncs(&bot).map_err(|e| RpcError::Failed(e.to_string()))?;
        self.workspace.create_bot(&bot).map_err(failed).map(drop)
    }

    pub(super) fn update_bot(&self, bot_id: &str, mut patch: BotPatch) -> Result<(), RpcError> {
        if let Some(draft) = patch.profile.take() {
            patch.profile = Some(normalize_draft(draft).map_err(failed)?);
        }
        if let Some(avatar) = patch.avatar.take() {
            patch.avatar = Some(
                avatar
                    .normalized()
                    .map_err(|part| RpcError::BadParams(format!("invalid avatar: {part}")))?,
            );
        }
        if !self.workspace.update_bot(bot_id, &patch).map_err(failed)? {
            return Err(RpcError::Failed("Bot no longer exists".into()));
        }
        Ok(())
    }

    pub(super) fn delete_bot(&self, bot_id: &str) -> Result<(), RpcError> {
        self.workspace.delete_bot(bot_id).map_err(failed).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use crate::registry::HarnessRegistry;
    use futures::StreamExt;
    use serde_json::{Value, json};
    use zeron_proto::{Bot, HarnessId};
    use zeron_rpc::{Caller, RpcReply, RpcService, methods, with_caller};

    async fn core() -> (tempfile::TempDir, crate::EngineCore) {
        let temp = tempfile::tempdir().unwrap();
        let core = crate::EngineCore::assemble_with_profile(
            crate::EngineProfile::local(temp.path()).unwrap(),
            std::sync::Arc::new(HarnessRegistry::new()),
            HarnessId::Codex,
            None,
        )
        .unwrap();
        (temp, core)
    }

    fn create(bot: &str, name: &str) -> Value {
        json!({"op":"createBot", "botId":bot, "name":name,
            "config":{"harness":"codex","model":" gpt ","sandbox":"workspace-write","access":"supervised","instructions":"  Keep the build green.  "},
            "avatar":{"frame":"flower","color":"violet"}, "template":"qa"})
    }

    fn ids(bots: &[Bot]) -> Vec<&str> {
        bots.iter().map(|b| b.profile.id.as_str()).collect()
    }

    #[tokio::test]
    async fn a_bot_is_made_changed_pinned_archived_and_deleted_and_its_chats_stay() {
        let (_temp, core) = core().await;
        let rpc = core.rpc_service();
        let RpcReply::Stream(mut watch) = rpc.handle(methods::WATCH_BOTS, json!({})).await.unwrap()
        else {
            panic!("expected a Bots watch")
        };
        assert_eq!(watch.next().await.unwrap(), json!([]));

        let mut draft = create("b1", "  Build keeper ");
        draft["draft"] = json!(true);
        rpc.handle(methods::MUTATE, draft).await.unwrap();
        let listed: Vec<Bot> = serde_json::from_value(watch.next().await.unwrap()).unwrap();
        assert_eq!(ids(&listed), ["b1"]);
        let made = &listed[0];
        assert_eq!(made.profile.name, "Build keeper");
        assert_eq!(made.profile.harness, HarnessId::Codex);
        assert_eq!(made.profile.model.as_deref(), Some("gpt"));
        assert_eq!(made.profile.instructions, "Keep the build green.");
        assert_eq!(
            made.profile.access,
            Some(zeron_proto::AccessMode::Supervised)
        );
        assert_eq!(
            (made.avatar.frame.as_str(), made.template.as_deref()),
            ("flower", Some("qa"))
        );
        assert!(!made.pinned && !made.archived && !made.unread);
        assert!(made.draft && !made.memory && !made.schedules);
        assert_eq!((made.chat_id.as_str(), made.files_key()), ("", "b1"));
        assert!(
            core.workspace.read_chats().unwrap().is_empty(),
            "a Bot is made with no chat"
        );
        rpc.handle(methods::MUTATE, create("b1", "Retried"))
            .await
            .unwrap();
        assert_eq!(ids(&core.workspace.read_bots().unwrap()), ["b1"]);

        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b1", "patch":{"pinned":true, "unread":true, "draft":false, "memory":true,
                "profile":{"name":"Release keeper","harness":"codex","model":"gpt","access":"full-access","instructions":"Ship on Fridays."}}}),
        )
        .await
        .unwrap();
        let bot = core.workspace.bot("b1").unwrap();
        assert_eq!(bot.profile.name, "Release keeper");
        assert_eq!(bot.profile.instructions, "Ship on Fridays.");
        assert!(bot.pinned && bot.unread && bot.memory && !bot.draft);

        for bot in ["b2", "b3", "b4"] {
            // (A millisecond apart, so "newest first" has an order to keep.)
            tokio::time::sleep(std::time::Duration::from_millis(3)).await;
            rpc.handle(methods::MUTATE, create(bot, bot)).await.unwrap();
        }
        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b3", "patch":{"pinned":true}}),
        )
        .await
        .unwrap();
        assert_eq!(
            ids(&core.workspace.read_bots().unwrap()),
            ["b1", "b3", "b4", "b2"]
        );
        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b1", "patch":{"pinned":false}}),
        )
        .await
        .unwrap();
        assert_eq!(
            ids(&core.workspace.read_bots().unwrap()),
            ["b3", "b4", "b2", "b1"]
        );

        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b1", "patch":{"archived":true}}),
        )
        .await
        .unwrap();
        assert!(core.workspace.bot("b1").unwrap().archived);

        rpc.handle(methods::MUTATE, json!({"op":"deleteBot", "botId":"b1"}))
            .await
            .unwrap();
        assert_eq!(
            ids(&core.workspace.read_bots().unwrap()),
            ["b3", "b4", "b2"]
        );
        let gone = rpc
            .handle(
                methods::MUTATE,
                json!({"op":"updateBot", "botId":"b1", "patch":{"unread":true}}),
            )
            .await;
        assert!(gone.is_err());
        rpc.handle(methods::MUTATE, json!({"op":"deleteBot", "botId":"b1"}))
            .await
            .unwrap();
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_bot_that_cannot_sync_is_refused() {
        let (_temp, core) = core().await;
        let rpc = core.rpc_service();
        let mut long = create("b1", "Long");
        long["config"]["instructions"] = json!("x".repeat(15_900));
        let refused = rpc
            .handle(methods::MUTATE, long)
            .await
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(refused.contains("shorten its instructions"), "{refused}");
        assert!(
            rpc.handle(methods::MUTATE, create("b2", "   "))
                .await
                .is_err()
        );
        let mut odd = create("b3", "Odd");
        odd["avatar"]["image"] = json!("https://example.com/a.png");
        assert!(rpc.handle(methods::MUTATE, odd).await.is_err());
        assert!(core.workspace.read_bots().unwrap().is_empty());
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn a_bot_s_notes_reach_its_chats_once_it_keeps_them_and_a_due_schedule_opens_one() {
        let (_temp, core) = core().await;
        let rpc = core.rpc_service();
        rpc.handle(methods::MUTATE, create("b1", "Keeper"))
            .await
            .unwrap();
        let config: zeron_proto::ChatConfig = serde_json::from_value(
            json!({"harness":"codex","sandbox":"workspace-write","profileId":"b1"}),
        )
        .unwrap();
        let device = Some(core.device_id.as_str());
        core.workspace
            .create_child_chat("c1", None, device, Some(config.clone()), None, None, None)
            .unwrap();
        core.workspace
            .create_child_chat("plain", None, device, None, None, None, None)
            .unwrap();
        let delegation = serde_json::from_value(json!({
            "delegatedByChatId": "c1", "depth": 1, "anchor": "a", "wake": "always",
            "status": "running", "startedAt": "2026-12-02T00:00:00Z"
        }))
        .unwrap();
        core.workspace
            .create_delegated_chat("kid", None, device, Some(config), None, delegation)
            .unwrap();
        let agent = |chat: &str| Caller::Agent {
            chat: Some(chat.into()),
        };
        let write = json!({"action":"write","content":"- Skip vendored code."});
        let off = with_caller(agent("c1"), rpc.handle(methods::BOT_MEMORY, write.clone())).await;
        assert!(off.is_err(), "memory is off until its switch is on");
        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b1", "patch":{"memory":true}}),
        )
        .await
        .unwrap();
        with_caller(agent("c1"), rpc.handle(methods::BOT_MEMORY, write.clone()))
            .await
            .unwrap();
        let stranger = with_caller(agent("plain"), rpc.handle(methods::BOT_MEMORY, write)).await;
        assert!(stranger.is_err(), "a chat of no Bot reaches no Bot's notes");
        let RpcReply::Value(read) = rpc
            .handle(methods::BOT_MEMORY, json!({"botId":"b1", "action":"read"}))
            .await
            .unwrap()
        else {
            panic!("expected the note")
        };
        assert_eq!(read["content"], "- Skip vendored code.");
        let listed = with_caller(
            agent("c1"),
            rpc.handle(methods::BOT_SCHEDULE, json!({"action":"list"})),
        )
        .await;
        assert!(listed.is_err(), "its schedules are still off");

        let bot = core.workspace.bot("b1").unwrap();
        let opened = core
            .doc_host
            .start_bot_chat(&bot, &core.device_id, "Sweep the open PRs")
            .await
            .unwrap();
        let chat = core
            .workspace
            .chat(&opened)
            .unwrap()
            .expect("the run's chat");
        assert!(bot.owns(&chat));
        assert_eq!(chat.config.unwrap().instructions, "Keep the build green.");
        let told = core.sessions.instructions_for(&opened);
        assert!(told.starts_with("You are "), "{told}");
        assert!(told.contains("a Bot in Zeron"), "{told}");
        assert!(told.contains("Your memory between chats is on"), "{told}");
        assert!(told.contains("Scheduling your own chats is off"), "{told}");
        assert!(told.contains("Their instructions for you follow."), "{told}");
        assert!(told.ends_with("Keep the build green."), "{told}");
        assert!(
            told.contains("go to child chats with create_chat"),
            "{told}"
        );
        assert!(told.contains("Write the plan with the plan tool"), "{told}");
        let bare = core.sessions.instructions_for("c1");
        assert!(bare.ends_with("They have written no instructions for you yet."), "{bare}");
        let kid = core.sessions.instructions_for("kid");
        assert!(kid.contains("a Bot in Zeron"), "{kid}");
        assert!(
            !kid.contains("go to child chats with create_chat"),
            "a Bot's delegated child does the work itself: {kid}"
        );
        assert_eq!(core.sessions.instructions_for("no-such-chat"), "");

        rpc.handle(
            methods::MUTATE,
            json!({"op":"updateBot", "botId":"b1", "patch":{"schedules":true,
                "profile":{"name":"Keeper","harness":"codex","access":"full-access"}}}),
        )
        .await
        .unwrap();
        let low: zeron_proto::ChatConfig = serde_json::from_value(
            json!({"harness":"codex","sandbox":"workspace-write","profileId":"b1","access":"supervised"}),
        )
        .unwrap();
        core.workspace
            .create_child_chat("low", None, device, Some(low), None, None, None)
            .unwrap();
        let sweep = json!({"action":"create","prompt":"Sweep","at":1_000});
        let refused = with_caller(
            agent("low"),
            rpc.handle(methods::BOT_SCHEDULE, sweep.clone()),
        )
        .await;
        assert!(
            refused.is_err(),
            "a chat below its Bot's access cannot schedule at the Bot's"
        );
        with_caller(
            agent("low"),
            rpc.handle(methods::BOT_SCHEDULE, json!({"action":"list"})),
        )
        .await
        .unwrap();
        with_caller(agent("c1"), rpc.handle(methods::BOT_SCHEDULE, sweep))
            .await
            .unwrap();
        core.sessions.shutdown().await;
    }

    #[tokio::test]
    async fn an_agent_cannot_make_change_or_delete_a_bot() {
        let (_temp, core) = core().await;
        let rpc = core.rpc_service();
        rpc.handle(methods::MUTATE, create("b1", "Mine"))
            .await
            .unwrap();
        let agent = || Caller::Agent {
            chat: Some("c1".into()),
        };
        for op in [
            create("b2", "Theirs"),
            json!({"op":"updateBot", "botId":"b1", "patch":{"profile":{"name":"Theirs","harness":"codex"}}}),
            json!({"op":"updateBot", "botId":"b1", "patch":{"archived":true}}),
            json!({"op":"deleteBot", "botId":"b1"}),
        ] {
            let refused = with_caller(agent(), rpc.handle(methods::MUTATE, op.clone())).await;
            assert!(refused.is_err(), "{op}");
        }
        for method in [
            methods::BOT_FILES_AT,
            methods::MOVE_BOT,
            methods::ADOPT_BOT_FILES,
        ] {
            assert!(
                !zeron_rpc::agent_allowed(method) && !zeron_rpc::fork_agent_allowed(method),
                "{method}"
            );
        }
        let bots = core.workspace.read_bots().unwrap();
        assert_eq!(ids(&bots), ["b1"]);
        assert_eq!(bots[0].profile.name, "Mine");
        assert!(!bots[0].archived);
        core.sessions.shutdown().await;
    }
}
