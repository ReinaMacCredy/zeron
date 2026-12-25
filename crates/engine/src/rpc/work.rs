use std::path::{Path, PathBuf};

use serde::Serialize;
use tokio::io::AsyncWriteExt;

use zeron_proto::HarnessId;
use zeron_proto::capabilities::{DEVICE_WORK_OFF_V1, DEVICE_WORK_V1};

use super::chat_move::{Bundle, bundles};
use super::*;
use crate::chat_move::{self, WorkPackage};
use crate::work::{self, Back, Job, Landed, Sent, Source};
use crate::workspace_host::linked_worktree_root;

pub(super) const WORK_OFF: &str =
    "isn't accepting work from other devices. Turn it on there in Settings > Devices.";
const OUT_KEEP: std::time::Duration = std::time::Duration::from_secs(60 * 60);

fn failed(err: impl std::fmt::Display) -> RpcError {
    RpcError::Failed(err.to_string())
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WorkOfferParams {
    source: Option<Source>,
    ensure: bool,
    harness: Option<HarnessId>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WorkOffer {
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    space_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    haves: Vec<String>,
    cloned: bool,
    empty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Land {
    Check,
    None,
    Job,
    Keep,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReceiveWorkParams {
    work_id: String,
    from_device_id: String,
    space_id: String,
    package: WorkPackage,
    land: Land,
    #[serde(default)]
    checkout: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendWorkParams {
    to_device_id: String,
    land: Land,
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    harness: Option<HarnessId>,
    #[serde(default)]
    for_chat_id: Option<String>,
    #[serde(default)]
    reuse: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackWorkParams {
    work_id: String,
    cwd: String,
    #[serde(default)]
    haves: Vec<String>,
    #[serde(default)]
    job_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Packed {
    package: WorkPackage,
    tree: String,
    changed: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseWorkParams {
    work_id: String,
    #[serde(default)]
    job_id: Option<String>,
    #[serde(default)]
    release: bool,
    /// The work that came back. An older device leaves it out: the last pack counts then.
    #[serde(default)]
    tree: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FetchWorkParams {
    key: String,
    #[serde(default)]
    release: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkProgressParams {
    chat_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetAcceptWorkParams {
    accept: bool,
}

// Its own task: the git and relay futures here are too deep for the dispatcher's stack.
pub(super) fn fresh<T: Send + 'static>(
    work: impl Future<Output = Result<T, RpcError>> + Send + 'static,
) -> impl Future<Output = Result<T, RpcError>> + Send + 'static {
    let task = tokio::spawn(work);
    async move {
        task.await
            .map_err(|err| RpcError::Failed(err.to_string()))?
    }
}

static LANDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const SETTLE_FETCH: std::time::Duration = std::time::Duration::from_secs(3 * 60);
const SWEEP_PAUSE: std::time::Duration = std::time::Duration::from_secs(5);
const SWEEP_RETRY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

const READ_STALL: std::time::Duration = std::time::Duration::from_secs(3 * 60);
const LAND_LIMIT: std::time::Duration = std::time::Duration::from_secs(20 * 60);

// The receiver pulls the bundle read by read: a slow link is fine while reads keep coming.
async fn while_read(
    receive: impl Future<Output = Result<RpcReply, RpcError>>,
    device: &str,
    work_id: &str,
    bytes: u64,
) -> Result<RpcReply, RpcError> {
    tokio::pin!(receive);
    loop {
        tokio::select! {
            reply = &mut receive => return reply,
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {
                let Some((read_to, read_at)) = bundles()
                    .get(work_id)
                    .map(|bundle| (bundle.read_to, bundle.read_at))
                else {
                    continue;
                };
                if read_to < bytes && read_at.elapsed() > READ_STALL {
                    return Err(failed(format!(
                        "{device} stopped fetching the code from this device, {} of {} KB in. Try again in a minute.",
                        read_to / 1024,
                        bytes.div_ceil(1024)
                    )));
                }
                if read_to >= bytes && read_at.elapsed() > LAND_LIMIT {
                    return Err(failed(format!("{device} took the code but didn't finish setting it up.")));
                }
            }
        }
    }
}

pub(super) fn keep_key(device_id: &str, checkout: &str) -> String {
    format!("keep:{device_id}:{checkout}")
}

impl EngineRpc {
    // One future for all of these, built outside the dispatcher: a future per match arm there overflowed a test thread's stack in Windows debug builds.
    #[inline(never)]
    pub(super) fn deep(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> futures::future::BoxFuture<'static, Result<RpcReply, RpcError>> {
        let peer = matches!(zeron_rpc::caller(), zeron_rpc::Caller::Peer { .. });
        Box::pin(fresh(self.clone().deep_call(
            method.to_owned(),
            params,
            peer,
        )))
    }

    async fn deep_call(
        self,
        method: String,
        params: serde_json::Value,
        peer: bool,
    ) -> Result<RpcReply, RpcError> {
        match method.as_str() {
            methods::ADOPT_MOVED_CHAT => self.adopt_moved_chat(params).await,
            methods::WORK_OFFER => self.work_offer(params).await,
            methods::RECEIVE_WORK => self.receive_work(params).await,
            methods::PACK_WORK => self.pack_work(params).await,
            methods::RELEASE_WORK => self.release_work(params).await,
            methods::SEND_WORK => self.send_work(params).await,
            methods::FETCH_WORK => self.fetch_work(params).await,
            methods::DEVICE_PROFILE => self.device_profile().await,
            methods::FORGET_PROJECT => self.forget_project(params).await,
            methods::MOVE_BOT => self.move_bot(params, peer).await,
            methods::ADOPT_BOT_FILES => self.adopt_bot_files(params).await,
            methods::PUBLISH_HTML_RENDER => self.publish_html_render(params).await,
            methods::PAGE_NEWS => self.page_news(params).await,
            _ => Err(RpcError::UnknownMethod(method)),
        }
    }

    fn data_dir(&self) -> &Path {
        self.repos.data_dir()
    }

    pub(super) fn device_named(&self, device_id: &str) -> String {
        self.workspace
            .read_devices()
            .ok()
            .and_then(|devices| devices.into_iter().find(|d| d.id == device_id))
            .map(|device| device.name)
            .unwrap_or_else(|| "That device".to_string())
    }

    fn link_broke(&self, from: &str, to: &str, doing: &str, cause: &str, next: &str) -> RpcError {
        let (from, named) = (self.device_named(from), self.device_named(to));
        let cause = cause
            .strip_prefix("transport: ")
            .unwrap_or(cause)
            .replace(&format!("peer {to}: "), "")
            .replace(to, &named);
        failed(format!(
            "{from} could not reach {named} to {doing} ({cause}). {next}"
        ))
    }

    /// This device's own call to that one never got an answer.
    pub(super) fn unreached(
        &self,
        err: RpcError,
        device_id: &str,
        doing: &str,
        next: &str,
    ) -> RpcError {
        match err {
            RpcError::Transport(_) | RpcError::Closed => self.link_broke(
                self.doc_host.device_id(),
                device_id,
                doing,
                &err.to_string(),
                next,
            ),
            err => err,
        }
    }

    /// A link error that device answered with is about its own call back here.
    pub(super) fn called_back(&self, err: RpcError, device_id: &str, next: &str) -> RpcError {
        match err {
            RpcError::Failed(cause)
                if cause.starts_with("transport: ") || cause == "connection closed" =>
            {
                self.link_broke(
                    device_id,
                    self.doc_host.device_id(),
                    "fetch the code",
                    &cause,
                    next,
                )
            }
            err => err,
        }
    }

    pub(super) fn work_refused(&self) -> Option<String> {
        (!work::accepts(self.data_dir())).then(|| {
            format!(
                "{} {WORK_OFF}",
                self.device_named(self.doc_host.device_id())
            )
        })
    }

    pub(super) fn refuse_peer_work(&self) -> Result<(), RpcError> {
        match (zeron_rpc::caller(), self.work_refused()) {
            (zeron_rpc::Caller::Peer { .. }, Some(why)) => Err(RpcError::Failed(why)),
            _ => Ok(()),
        }
    }

    pub(crate) fn publish_work_switch(&self) {
        let own = self.doc_host.device_id();
        let Some(mut device) = self
            .workspace
            .read_devices()
            .ok()
            .and_then(|devices| devices.into_iter().find(|d| d.id == own))
        else {
            return;
        };
        let off = !work::accepts(self.data_dir());
        if device.supports(DEVICE_WORK_OFF_V1) == off {
            return;
        }
        device.capabilities.retain(|c| c != DEVICE_WORK_OFF_V1);
        if off {
            device.capabilities.push(DEVICE_WORK_OFF_V1.to_string());
        }
        self.workspace.upsert_device_row(&device);
    }

    pub(super) fn set_accept_work(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: SetAcceptWorkParams = parse_params(params)?;
        work::set_accepts(self.data_dir(), p.accept).map_err(failed)?;
        self.publish_work_switch();
        RpcReply::value(&serde_json::json!({ "accept": p.accept }))
    }

    async fn agent_refusal(&self, harness: HarnessId) -> Option<String> {
        let here = self.device_named(self.doc_host.device_id());
        let descriptor = self
            .registry
            .descriptors()
            .into_iter()
            .find(|d| d.id == harness);
        let name = descriptor
            .as_ref()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| format!("{harness:?}"));
        if !descriptor.is_some_and(|d| d.installed) {
            return Some(format!(
                "{name} isn't installed on {here}. Install it there first."
            ));
        }
        let snapshot = self.agent_accounts.list_quietly().await.ok();
        warm_signed_out(snapshot.as_ref(), harness, |name| {
            std::env::var_os(name).is_some_and(|value| !value.is_empty())
        })
        .then(|| format!("{name} isn't signed in on {here}. Sign in there first."))
    }

    async fn project_for(&self, source: &Source) -> Option<(zeron_proto::Space, PathBuf)> {
        let own = self.doc_host.device_id();
        let spaces: Vec<_> = self
            .workspace
            .read_spaces()
            .unwrap_or_default()
            .into_iter()
            .filter(|space| space.device_id == own && space.git_detected)
            .collect();
        let repo_of = |space: &zeron_proto::Space| {
            PathBuf::from(
                linked_worktree_root(Path::new(&space.path)).unwrap_or(space.path.clone()),
            )
        };
        let same = spaces.iter().find(|space| {
            !source.repository_id.starts_with("local:")
                && space.repository_id.as_deref() == Some(source.repository_id.as_str())
        });
        if let Some(space) = same {
            return Some((space.clone(), repo_of(space)));
        }
        for space in spaces.iter().take(64) {
            let repo = repo_of(space);
            if repo.is_dir() && !work::known(&repo, &source.ancestry).await.is_empty() {
                return Some((space.clone(), repo));
            }
        }
        None
    }

    pub(super) async fn work_offer(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: WorkOfferParams = parse_params(params)?;
        let refuse = |refusal: String| {
            RpcReply::value(&WorkOffer {
                refusal: Some(refusal),
                ..WorkOffer::default()
            })
        };
        if let Some(why) = self.work_refused() {
            return refuse(why);
        }
        if let Some(harness) = p.harness
            && let Some(why) = self.agent_refusal(harness).await
        {
            return refuse(why);
        }
        let Some(source) = p.source else {
            return RpcReply::value(&WorkOffer::default());
        };
        let (space, repo, cloned, empty) = match self.project_for(&source).await {
            Some((space, repo)) => (space, repo, false, false),
            None if p.ensure => {
                let (dir, cloned) = Box::pin(work::clone_project(self.data_dir(), &source))
                    .await
                    .map_err(failed)?;
                let (space, _) = self
                    .workspace
                    .create_space_resolved(
                        &crate::new_id(),
                        self.doc_host.device_id(),
                        &dir.to_string_lossy(),
                        None,
                        true,
                    )
                    .map_err(failed)?;
                (space, dir, cloned, !cloned)
            }
            None => return RpcReply::value(&WorkOffer::default()),
        };
        RpcReply::value(&WorkOffer {
            refusal: None,
            haves: work::haves_for(&repo, &source, !cloned && !empty).await,
            space_id: Some(space.id),
            path: Some(space.path),
            cloned,
            empty,
        })
    }

    pub(super) async fn pull_bundle(
        &self,
        from_device_id: &str,
        id: &str,
        bytes: u64,
        into: &Path,
    ) -> Result<(), RpcError> {
        let mut file = tokio::fs::File::create(into).await.map_err(failed)?;
        let read = |offset: u64| async move {
            let params = serde_json::json!({ "moveId": id, "offset": offset });
            match self
                .forward(from_device_id, methods::READ_MOVE_BUNDLE, params)
                .await?
            {
                RpcReply::Value(value) => Ok(value),
                RpcReply::Stream(_) => Ok(serde_json::Value::Null),
            }
        };
        if !crate::direct_uploads::read_in_order(bytes, &mut file, read).await? {
            return Err(failed(format!(
                "{} stopped sending the code.",
                self.device_named(from_device_id)
            )));
        }
        file.flush().await.map_err(failed)
    }

    fn folder_busy(&self, repo: &Path) -> bool {
        let own = self.doc_host.device_id();
        let lent = work::ledger(self.data_dir())
            .jobs
            .values()
            .any(|job| Path::new(&job.path) == repo);
        lent || self
            .workspace
            .read_chats()
            .unwrap_or_default()
            .iter()
            .filter(|chat| chat.device_id == own && !chat.archived)
            .filter(|chat| chat.work_path().is_some_and(|path| Path::new(path) == repo))
            .any(|chat| {
                self.sessions.turn_in_flight(&chat.id)
                    || self
                        .sessions
                        .session_status(&chat.id)
                        .is_some_and(|session| {
                            session.waiting.is_some() || session.running_subagents > 0
                        })
            })
    }

    pub(super) async fn receive_work(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: ReceiveWorkParams = parse_params(params)?;
        if let Some(why) = self.work_refused() {
            return Err(RpcError::Failed(why));
        }
        let space = self
            .workspace
            .space(&p.space_id)
            .map_err(failed)?
            .filter(|space| space.device_id == self.doc_host.device_id())
            .ok_or_else(|| failed("That project isn't on this device."))?;
        let repo = PathBuf::from(
            linked_worktree_root(Path::new(&space.path)).unwrap_or(space.path.clone()),
        );
        if p.package.bundle_bytes > work::MAX_WORK_BYTES {
            return Err(failed(
                "That work is larger than Zeron carries between devices.",
            ));
        }
        let staging = tempfile::Builder::new()
            .prefix("zeron-work-")
            .tempdir()
            .map_err(failed)?;
        let bundle = staging.path().join("work.bundle");
        Box::pin(self.pull_bundle(
            &p.from_device_id,
            &p.work_id,
            p.package.bundle_bytes,
            &bundle,
        ))
        .await?;
        let data_dir = self.data_dir().to_path_buf();
        let _landing = LANDING.lock().await;
        let landed = match p.land {
            Land::Check => return Err(RpcError::BadParams("land".into())),
            Land::None => {
                Box::pin(work::land_project(&self.repos, &repo, &bundle, &p.package)).await
            }
            Land::Job => {
                let busy = self.folder_busy(&repo);
                Box::pin(work::land_job(
                    &self.repos,
                    &repo,
                    &bundle,
                    &p.package,
                    busy,
                ))
                .await
            }
            Land::Keep => {
                let key = work::kept_key(&p.from_device_id, p.checkout.as_deref().unwrap_or(""));
                let dir = work::ledger(&data_dir)
                    .kept
                    .get(&key)
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        let name = repo.file_name().map(|n| n.to_string_lossy().to_string());
                        work::kept_root(&data_dir).join(format!(
                            "{}-{key}",
                            name.unwrap_or_else(|| "project".into())
                        ))
                    });
                let landed = Box::pin(work::land_keep(
                    &self.repos,
                    &repo,
                    &bundle,
                    &p.package,
                    &dir,
                    &key,
                ))
                .await;
                if landed.is_ok() {
                    work::ledger_update(&data_dir, |ledger| {
                        ledger.kept.insert(key, dir.to_string_lossy().to_string());
                    })
                    .map_err(failed)?;
                }
                landed
            }
        }
        .map_err(failed)?;
        if p.land == Land::Job {
            work::ledger_update(&data_dir, |ledger| {
                ledger.jobs.insert(
                    p.work_id.clone(),
                    Job {
                        repo: repo.to_string_lossy().to_string(),
                        path: landed.path.clone(),
                        place: landed.place.clone(),
                        from_device_id: p.from_device_id.clone(),
                        packed_tree: None,
                    },
                );
            })
            .map_err(failed)?;
        }
        let mut reply = serde_json::to_value(&landed).map_err(failed)?;
        reply["spaceId"] = serde_json::json!(space.id);
        RpcReply::value(&reply)
    }

    fn holds_work(&self, cwd: &Path) -> bool {
        let own = self.doc_host.device_id();
        let ledger = work::ledger(self.data_dir());
        ledger.jobs.values().any(|job| Path::new(&job.path) == cwd)
            || ledger.kept.values().any(|path| Path::new(path) == cwd)
            || self
                .workspace
                .read_chats()
                .unwrap_or_default()
                .iter()
                .any(|chat| {
                    chat.device_id == own
                        && chat.work_path().is_some_and(|path| Path::new(path) == cwd)
                })
            || self
                .workspace
                .read_spaces()
                .unwrap_or_default()
                .iter()
                .any(|space| space.device_id == own && Path::new(&space.path) == cwd)
    }

    pub(super) async fn pack_work(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: PackWorkParams = parse_params(params)?;
        let cwd = PathBuf::from(&p.cwd);
        if !cwd.is_dir() || !self.holds_work(&cwd) {
            return Err(failed("That folder isn't work this device holds."));
        }
        if !p
            .work_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || p.work_id.is_empty()
        {
            return Err(RpcError::BadParams("workId".into()));
        }
        let out = work::kept_root(self.data_dir()).join("out");
        tokio::fs::create_dir_all(&out).await.map_err(failed)?;
        if let Ok(mut entries) = tokio::fs::read_dir(&out).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                let stale = entry
                    .metadata()
                    .await
                    .ok()
                    .and_then(|meta| meta.modified().ok())
                    .and_then(|at| at.elapsed().ok())
                    .is_some_and(|age| age > OUT_KEEP);
                if stale {
                    let _ = tokio::fs::remove_file(entry.path()).await;
                }
            }
        }
        let bundle = out.join(format!("{}.bundle", p.work_id));
        let haves = work::known(&cwd, &p.haves).await;
        let changed = work::changed(&cwd).await.map_err(failed)?;
        let package = Box::pin(chat_move::pack(
            &cwd,
            &bundle,
            &p.work_id,
            Some(&haves),
            work::MAX_WORK_BYTES,
        ))
        .await
        .map_err(failed)?;
        let tree = chat_move::git(
            &cwd,
            &["rev-parse", &format!("{}^{{tree}}", package.snapshot)],
            &[],
        )
        .await
        .map_err(failed)?;
        if let Some(job) = &p.job_id {
            work::ledger_update(self.data_dir(), |ledger| {
                if let Some(job) = ledger.jobs.get_mut(job) {
                    job.packed_tree = Some(tree.clone());
                }
            })
            .map_err(failed)?;
        }
        bundles().insert(p.work_id.clone(), Bundle::new(bundle));
        RpcReply::value(&Packed {
            package,
            tree,
            changed,
        })
    }

    pub(super) async fn release_work(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: ReleaseWorkParams = parse_params(params)?;
        let bundle = bundles().remove(&p.work_id);
        if let Some(bundle) = bundle {
            let _ = tokio::fs::remove_file(bundle.path).await;
        }
        let mut released = false;
        if p.release
            && let Some(id) = &p.job_id
            && let Some(job) = work::ledger(self.data_dir()).jobs.get(id).cloned()
            && let Some(tree) = p.tree.as_ref().or(job.packed_tree.as_ref())
        {
            let scratch = work::kept_root(self.data_dir()).join(format!("{id}.index"));
            Box::pin(work::release(
                &self.repos,
                Path::new(&job.repo),
                Path::new(&job.path),
                &job.place,
                tree,
                &scratch,
            ))
            .await
            .map_err(failed)?;
            work::ledger_update(self.data_dir(), |ledger| {
                ledger.jobs.remove(id);
            })
            .map_err(failed)?;
            released = true;
        }
        RpcReply::value(&serde_json::json!({ "released": released }))
    }

    pub(super) fn work_progress(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: WorkProgressParams = parse_params(params)?;
        let progress = bundles()
            .values()
            .find(|bundle| bundle.chat.as_deref() == Some(p.chat_id.as_str()))
            .map(|bundle| serde_json::json!({ "sent": bundle.read_to, "total": bundle.size }));
        RpcReply::value(&progress)
    }

    pub(super) fn sent_work(&self) -> Result<RpcReply, RpcError> {
        let sent: Vec<serde_json::Value> = work::ledger(self.data_dir())
            .sent
            .into_iter()
            .map(|(key, sent)| {
                serde_json::json!({
                    "key": key,
                    "deviceId": sent.device_id,
                    "device": sent.device,
                    "branch": sent.branch,
                    "back": sent.back,
                })
            })
            .collect();
        RpcReply::value(&serde_json::json!({ "sent": sent }))
    }

    pub(super) fn work_device(&self, device_id: &str) -> Result<zeron_proto::Device, RpcError> {
        let device = self
            .workspace
            .read_devices()
            .map_err(failed)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| failed("That device isn't one of yours."))?;
        if !device.supports(DEVICE_WORK_V1) {
            return Err(failed(format!(
                "{}'s Zeron is too old to take work from another device. Update it there.",
                device.name
            )));
        }
        if device.supports(DEVICE_WORK_OFF_V1) {
            return Err(failed(format!("{} {WORK_OFF}", device.name)));
        }
        Ok(device)
    }

    pub(crate) async fn offer_work(
        &self,
        device_id: &str,
        source: Option<&Source>,
        ensure: bool,
        harness: Option<HarnessId>,
    ) -> Result<(Vec<String>, Option<String>, Option<String>, bool), RpcError> {
        self.work_device(device_id)?;
        if let Some(previews) = &self.previews {
            previews.warm_peer(device_id);
        }
        let offer = serde_json::to_value(WorkOfferParams {
            source: source.cloned(),
            ensure,
            harness,
        })
        .map_err(failed)?;
        let reply = Box::pin(self.forward(device_id, methods::WORK_OFFER, offer)).await?;
        let RpcReply::Value(value) = reply else {
            return Err(failed("That device answered the offer with a stream."));
        };
        let offer: WorkOffer = serde_json::from_value(value).map_err(failed)?;
        match offer.refusal {
            Some(why) => Err(RpcError::Failed(why)),
            None => Ok((offer.haves, offer.space_id, offer.path, offer.empty)),
        }
    }

    async fn ship(
        &self,
        cwd: &Path,
        to_device_id: &str,
        space_id: &str,
        land: Land,
        haves: &[String],
        for_chat: Option<&str>,
    ) -> Result<(serde_json::Value, WorkPackage, String, Option<String>), RpcError> {
        let staging = tempfile::Builder::new()
            .prefix("zeron-work-")
            .tempdir()
            .map_err(failed)?;
        let bundle = staging.path().join("work.bundle");
        let work_id = crate::new_id();
        let package = Box::pin(chat_move::pack(
            cwd,
            &bundle,
            &work_id,
            Some(haves),
            work::MAX_WORK_BYTES,
        ))
        .await
        .map_err(failed)?;
        let checkout = self.repos.checkout_identity(cwd).await.ok().map(|c| c.id);
        bundles().insert(
            work_id.clone(),
            Bundle {
                chat: for_chat.map(str::to_owned),
                size: package.bundle_bytes,
                ..Bundle::new(bundle)
            },
        );
        let receive = serde_json::to_value(ReceiveWorkParams {
            work_id: work_id.clone(),
            from_device_id: self.doc_host.device_id().to_string(),
            space_id: space_id.to_string(),
            package: package.clone(),
            land,
            checkout: checkout.clone(),
        })
        .map_err(failed)?;
        let reply = while_read(
            Box::pin(self.forward(to_device_id, methods::RECEIVE_WORK, receive)),
            &self.device_named(to_device_id),
            &work_id,
            package.bundle_bytes,
        )
        .await;
        bundles().remove(&work_id);
        let next = match land {
            Land::Keep => {
                "The command did not run. That device still answers, so `sync: false` runs it on the code synced there last."
            }
            _ => "Try again in a minute.",
        };
        match reply.map_err(|err| self.called_back(err, to_device_id, next))? {
            RpcReply::Value(value) => Ok((value, package, work_id, checkout)),
            _ => Err(failed("That device answered the work with a stream.")),
        }
    }

    async fn place_on(
        &self,
        to_device_id: &str,
        cwd: &Path,
        harness: Option<HarnessId>,
        for_chat: Option<&str>,
    ) -> Result<(String, Option<String>, Vec<String>), RpcError> {
        let source = work::describe(&self.repos, cwd).await.map_err(failed)?;
        let (haves, space_id, path, empty) =
            Box::pin(self.offer_work(to_device_id, Some(&source), true, harness)).await?;
        let space_id =
            space_id.ok_or_else(|| failed("That device has no place for this project."))?;
        if !empty {
            return Ok((space_id, path, haves));
        }
        let (_, package, ..) =
            Box::pin(self.ship(cwd, to_device_id, &space_id, Land::None, &[], for_chat)).await?;
        Ok((space_id, path, vec![package.tip]))
    }

    pub(super) async fn move_place(
        &self,
        to_device_id: &str,
        cwd: &Path,
        known_space: Option<String>,
    ) -> Result<(String, Option<Vec<String>>), RpcError> {
        let works = self
            .workspace
            .read_devices()
            .map_err(failed)?
            .iter()
            .any(|device| device.id == to_device_id && device.supports(DEVICE_WORK_V1));
        if !works {
            return known_space
                .map(|space| (space, None))
                .ok_or_else(|| failed("That device can no longer take this chat."));
        }
        let (space_id, _, haves) = Box::pin(self.place_on(to_device_id, cwd, None, None)).await?;
        Ok((space_id, (!haves.is_empty()).then_some(haves)))
    }

    /// Asks the device whether it takes work, and with a source, which of
    /// its projects is that one's own copy there.
    async fn check_device(
        &self,
        device_id: &str,
        harness: Option<HarnessId>,
        source: Option<&Source>,
    ) -> Result<RpcReply, RpcError> {
        let device = self
            .workspace
            .read_devices()
            .map_err(failed)?
            .into_iter()
            .find(|device| device.id == device_id)
            .ok_or_else(|| failed("That device isn't one of yours."))?;
        let own = if device.supports(DEVICE_WORK_V1) {
            let (_, space_id, path, _) =
                Box::pin(self.offer_work(device_id, source, false, harness))
                    .await
                    .map_err(|err| {
                        self.unreached(
                            err,
                            device_id,
                            "ask about this project",
                            "Try again in a minute.",
                        )
                    })?;
            space_id.zip(path)
        } else {
            source
                .filter(|source| !source.repository_id.starts_with("local:"))
                .and_then(|source| {
                    let spaces = self.workspace.read_spaces().unwrap_or_default();
                    spaces.into_iter().find(|space| {
                        space.device_id == device_id
                            && space.repository_id.as_deref() == Some(source.repository_id.as_str())
                    })
                })
                .map(|space| (space.id, space.path))
        };
        let mut reply = serde_json::json!({ "device": device.name });
        if let Some((space_id, path)) = own {
            reply["spaceId"] = serde_json::json!(space_id);
            reply["path"] = serde_json::json!(path);
        }
        RpcReply::value(&reply)
    }

    pub(super) async fn send_work(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: SendWorkParams = parse_params(params)?;
        let chat = match &p.chat_id {
            Some(id) => self.workspace.chat(id).map_err(failed)?,
            None => None,
        };
        let cwd = p
            .cwd
            .clone()
            .or_else(|| {
                chat.as_ref()
                    .and_then(|chat| chat.work_path().map(str::to_string))
            })
            .filter(|cwd| Path::new(cwd).is_dir())
            .map(PathBuf::from);
        let repository = match &cwd {
            Some(cwd) => chat_move::git(
                cwd,
                &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
                &[],
            )
            .await
            .is_ok(),
            None => false,
        };
        if p.land == Land::Check {
            let source = match &cwd {
                Some(cwd) if repository => {
                    Some(work::describe(&self.repos, cwd).await.map_err(failed)?)
                }
                _ => None,
            };
            return Box::pin(self.check_device(&p.to_device_id, p.harness, source.as_ref())).await;
        }
        if p.land == Land::Job && !repository {
            return Box::pin(self.check_device(&p.to_device_id, p.harness, None)).await;
        }
        let cwd = cwd.ok_or_else(|| failed("There is no folder on this device to send."))?;
        let device = self.work_device(&p.to_device_id)?;
        if p.land == Land::Keep && p.reuse {
            let checkout = self.repos.checkout_identity(&cwd).await.ok().map(|c| c.id);
            let key = keep_key(&p.to_device_id, checkout.as_deref().unwrap_or(""));
            // With no copy there yet, a sync has nothing to overwrite, so go on to send one.
            if let Some(sent) = work::ledger(self.data_dir()).sent.get(&key) {
                return RpcReply::value(&serde_json::json!({
                    "path": sent.remote_cwd, "key": key, "device": device.name,
                }));
            }
        }
        let next = match p.land {
            Land::Keep => {
                "The command did not run. Run it on this device, or try again in a minute if that one is online."
            }
            _ => "Try again in a minute, or once Zeron is open there.",
        };
        let unreached = |err| self.unreached(err, &p.to_device_id, "send it the code", next);
        let (space_id, path, haves) =
            Box::pin(self.place_on(&p.to_device_id, &cwd, p.harness, p.for_chat_id.as_deref()))
                .await
                .map_err(unreached)?;
        if p.land == Land::None {
            return RpcReply::value(&serde_json::json!({
                "spaceId": space_id, "path": path, "device": device.name,
            }));
        }
        let (mut value, package, work_id, checkout) = Box::pin(self.ship(
            &cwd,
            &p.to_device_id,
            &space_id,
            p.land,
            &haves,
            p.for_chat_id.as_deref(),
        ))
        .await
        .map_err(unreached)?;
        let landed: Landed = serde_json::from_value(value.clone()).map_err(failed)?;
        let key = match (p.land, &p.for_chat_id) {
            (Land::Keep, _) => Some(keep_key(&p.to_device_id, checkout.as_deref().unwrap_or(""))),
            (_, Some(chat)) => Some(chat.clone()),
            _ => None,
        };
        if let Some(key) = key {
            let tree = chat_move::git(
                &cwd,
                &["rev-parse", &format!("{}^{{tree}}", package.snapshot)],
                &[],
            )
            .await
            .map_err(failed)?;
            value["tree"] = serde_json::json!(tree);
            work::ledger_update(self.data_dir(), |ledger| {
                ledger.sent.insert(
                    key.clone(),
                    Sent {
                        work_id: work_id.clone(),
                        device_id: p.to_device_id.clone(),
                        device: device.name.clone(),
                        remote_cwd: landed.path.clone(),
                        repo: cwd.to_string_lossy().to_string(),
                        branch: package.branch.clone(),
                        tip: package.tip.clone(),
                        snapshot: package.snapshot.clone(),
                        tree,
                        place: landed.place.clone(),
                        back: None,
                        back_tree: None,
                    },
                );
            })
            .map_err(failed)?;
            value["key"] = serde_json::json!(key);
        }
        value["device"] = serde_json::json!(device.name);
        RpcReply::value(&value)
    }

    async fn release_sent(&self, key: &str, sent: &Sent, pack_id: &str, tree: &str, release: bool) {
        let job = &sent.work_id;
        let params = serde_json::json!({
            "workId": pack_id, "jobId": job, "release": release, "tree": tree,
        });
        let reply = Box::pin(self.forward(&sent.device_id, methods::RELEASE_WORK, params)).await;
        if matches!(&reply, Ok(RpcReply::Value(value)) if value["released"] == true) {
            let _ = work::ledger_update(self.data_dir(), |ledger| ledger.sent.remove(key));
        }
    }

    pub(crate) async fn fetch_work_back(
        &self,
        key: &str,
        release: bool,
    ) -> Result<Option<Back>, RpcError> {
        let sent = work::ledger(self.data_dir())
            .sent
            .get(key)
            .cloned()
            .ok_or_else(|| failed("No code went to another device with that chat."))?;
        let repo = PathBuf::from(&sent.repo);
        if !repo.is_dir() {
            return Err(failed(
                "The folder that work came from is gone on this device.",
            ));
        }
        let source = work::describe(&self.repos, &repo).await.map_err(failed)?;
        let mut haves = source.ancestry;
        haves.insert(0, sent.tip.clone());
        let id = crate::new_id();
        let pack = serde_json::to_value(PackWorkParams {
            work_id: id.clone(),
            cwd: sent.remote_cwd.clone(),
            haves,
            job_id: Some(sent.work_id.clone()),
        })
        .map_err(failed)?;
        let unreached = |err| {
            self.unreached(
                err,
                &sent.device_id,
                "bring back its changes",
                "They are still there: fetch them again in a minute.",
            )
        };
        let reply = Box::pin(self.forward(&sent.device_id, methods::PACK_WORK, pack))
            .await
            .map_err(unreached)?;
        let RpcReply::Value(value) = reply else {
            return Err(failed("That device answered with a stream."));
        };
        let packed: Packed = serde_json::from_value(value).map_err(failed)?;
        let done = |release: bool| self.release_sent(key, &sent, &id, &packed.tree, release);
        if packed.tree == sent.tree
            && (packed.package.tip == sent.tip || packed.package.tip == sent.snapshot)
        {
            done(release).await;
            return Ok(None);
        }
        if let Some(back) = &sent.back
            && sent.back_tree.as_deref() == Some(packed.tree.as_str())
            && back.base == packed.package.tip
        {
            done(release).await;
            return Ok(Some(back.clone()));
        }
        let fetched = Box::pin(async {
            let staging = tempfile::Builder::new()
                .prefix("zeron-work-")
                .tempdir()
                .map_err(failed)?;
            let bundle = staging.path().join("back.bundle");
            self.pull_bundle(&sent.device_id, &id, packed.package.bundle_bytes, &bundle)
                .await
                .map_err(unreached)?;
            let main = work::main_checkout(&repo).await.map_err(failed)?;
            let wanted = match &sent.back {
                Some(back) => back.branch.clone(),
                None => work::back_branch(
                    &sent.device,
                    packed.package.branch.as_deref().or(sent.branch.as_deref()),
                ),
            };
            work::fetch_branch(
                &self.repos,
                &main,
                &bundle,
                &packed.package,
                &wanted,
                sent.back.as_ref().map(|back| back.commit.as_str()),
            )
            .await
            .map_err(failed)
        })
        .await;
        let back = match fetched {
            Ok(back) => back,
            Err(err) => {
                done(false).await;
                return Err(err);
            }
        };
        work::ledger_update(self.data_dir(), |ledger| {
            if let Some(sent) = ledger.sent.get_mut(key) {
                sent.back = Some(back.clone());
                sent.back_tree = Some(packed.tree.clone());
            }
        })
        .map_err(failed)?;
        done(release).await;
        Ok(Some(back))
    }

    pub(crate) fn follow_sent_work(&self) {
        let rpc = self.clone();
        self.sessions
            .delegations()
            .set_work_back(std::sync::Arc::new(move |child: String| {
                let rpc = rpc.clone();
                Box::pin(async move {
                    let sent_at = work::ledger(rpc.data_dir())
                        .sent
                        .get(&child)?
                        .snapshot
                        .clone();
                    let fetch = fresh(async move { rpc.fetch_work_back(&child, false).await });
                    let error = match tokio::time::timeout(SETTLE_FETCH, fetch).await {
                        Ok(Ok(Some(back))) => {
                            return Some(zeron_proto::TaskWork {
                                branch: Some(back.branch),
                                commit: Some(back.commit),
                                base: Some(sent_at),
                                error: None,
                            });
                        }
                        Ok(Ok(None)) => return None,
                        Ok(Err(err)) => err.to_string(),
                        Err(_) => "That device did not answer in time.".to_string(),
                    };
                    Some(zeron_proto::TaskWork {
                        error: Some(error),
                        ..Default::default()
                    })
                })
            }));
        let rpc = self.clone();
        let mut chats = self.workspace.watch_chats();
        self.doc_host.spawn_worker(async move {
            let mut tried: std::collections::HashMap<String, tokio::time::Instant> =
                std::collections::HashMap::new();
            while chats.changed().await.is_ok() {
                tokio::time::sleep(SWEEP_PAUSE).await;
                let archived: std::collections::HashSet<String> = chats
                    .borrow_and_update()
                    .iter()
                    .filter(|chat| chat.archived)
                    .map(|chat| chat.id.clone())
                    .collect();
                if archived.is_empty() {
                    continue;
                }
                let now = tokio::time::Instant::now();
                tried.retain(|_, at| now.duration_since(*at) < SWEEP_RETRY);
                let over: Vec<String> = work::ledger(rpc.data_dir())
                    .sent
                    .into_keys()
                    .filter(|key| archived.contains(key) && !tried.contains_key(key))
                    .collect();
                for key in over {
                    tried.insert(key.clone(), now);
                    let rpc = rpc.clone();
                    let _ = fresh(async move { rpc.fetch_work_back(&key, true).await }).await;
                }
            }
        });
    }

    pub(crate) fn connect_merge_queue(&self) {
        let Ok(queue) = self.doc_host.merge_queue() else {
            return;
        };
        let rpc = self.clone();
        queue.connect(std::sync::Arc::new(move |method, params| {
            let rpc = rpc.clone();
            Box::pin(fresh(async move {
                match rpc.handle(method, params).await? {
                    RpcReply::Value(value) => Ok(value),
                    RpcReply::Stream(_) => Err(failed(format!("{method} answered with a stream"))),
                }
            }))
        }));
    }

    pub(super) async fn fetch_work(&self, params: serde_json::Value) -> Result<RpcReply, RpcError> {
        let p: FetchWorkParams = parse_params(params)?;
        match Box::pin(self.fetch_work_back(&p.key, p.release)).await? {
            Some(back) => RpcReply::value(&back),
            None => RpcReply::value(&serde_json::json!({ "unchanged": true })),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ForgetProjectParams {
    space_id: String,
}

impl EngineRpc {
    pub(super) async fn device_profile(&self) -> Result<RpcReply, RpcError> {
        let own = self.doc_host.device_id();
        let home = crate::repos::home_dir().to_string_lossy().to_string();
        let toolchains = crate::device_profile::toolchains(&self.commands, &home).await;
        let snapshot = self.agent_accounts.list_quietly().await.ok();
        let agents: Vec<_> = self
            .registry
            .descriptors()
            .into_iter()
            .filter(|d| d.id != HarnessId::Mock && (d.installed || d.can_install))
            .map(|d| {
                let signed_in = d.installed
                    && !warm_signed_out(snapshot.as_ref(), d.id, |name| {
                        std::env::var_os(name).is_some_and(|value| !value.is_empty())
                    });
                let quota = Some(self.sessions.quota().state(d.id, crate::now_ms()))
                    .filter(|quota| signed_in && quota.known);
                serde_json::json!({
                    "quota": quota,
                    "id": d.id, "name": d.name, "installed": d.installed, "signedIn": signed_in,
                })
            })
            .collect();
        let chats = self.workspace.read_chats().unwrap_or_default();
        let made = work::projects_root(self.data_dir());
        let mut projects = Vec::new();
        for space in self.workspace.read_spaces().unwrap_or_default() {
            if space.device_id != own {
                continue;
            }
            let path = Path::new(&space.path);
            let kept = path.starts_with(&made);
            let running = chats
                .iter()
                .filter(|chat| {
                    chat.device_id == own
                        && chat.space_id.as_deref() == Some(space.id.as_str())
                        && self.sessions.turn_in_flight(&chat.id)
                })
                .count();
            let name = space.name.clone().unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| space.path.clone())
            });
            let bytes = match kept {
                true => crate::device_profile::folder_bytes(path).await,
                false => None,
            };
            projects.push(serde_json::json!({
                "spaceId": space.id, "name": name, "path": space.path, "git": space.git_detected,
                "kept": kept, "bytes": bytes, "running": running,
            }));
        }
        RpcReply::value(&serde_json::json!({
            "deviceId": own,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "toolchains": toolchains,
            "agents": agents,
            "acceptsWork": work::accepts(self.data_dir()),
            "projects": projects,
        }))
    }

    pub(super) async fn forget_project(
        &self,
        params: serde_json::Value,
    ) -> Result<RpcReply, RpcError> {
        let p: ForgetProjectParams = parse_params(params)?;
        let own = self.doc_host.device_id();
        let space = self
            .workspace
            .space(&p.space_id)
            .map_err(failed)?
            .filter(|space| space.device_id == own)
            .ok_or_else(|| failed("That project isn't on this device."))?;
        let busy = self
            .workspace
            .read_chats()
            .unwrap_or_default()
            .iter()
            .any(|chat| {
                chat.device_id == own
                    && chat.space_id.as_deref() == Some(space.id.as_str())
                    && self.sessions.turn_in_flight(&chat.id)
            });
        if busy {
            return Err(failed(
                "A chat is working in that project. Stop it or wait, then forget the project.",
            ));
        }
        let path = PathBuf::from(&space.path);
        let made = work::projects_root(self.data_dir());
        let removed = path.starts_with(&made) && path != made && path.is_dir();
        if removed {
            let kept_root = work::kept_root(self.data_dir());
            let listing = chat_move::git(&path, &["worktree", "list", "--porcelain"], &[])
                .await
                .unwrap_or_default();
            let kept: Vec<PathBuf> = listing
                .lines()
                .filter_map(|line| line.strip_prefix("worktree "))
                .map(PathBuf::from)
                .filter(|dir| dir.starts_with(&kept_root))
                .collect();
            for dir in &kept {
                let _ = tokio::fs::remove_dir_all(dir).await;
            }
            work::ledger_update(self.data_dir(), |ledger| {
                ledger
                    .kept
                    .retain(|_, dir| !kept.iter().any(|gone| gone == Path::new(dir)));
                ledger.jobs.retain(|_, job| Path::new(&job.repo) != path);
            })
            .map_err(failed)?;
            tokio::fs::remove_dir_all(&path).await.map_err(failed)?;
        }
        self.mutate(MutateParams::DeleteSpace {
            space_id: space.id.clone(),
        })
        .await?;
        RpcReply::value(&serde_json::json!({ "removedFolder": removed }))
    }
}
