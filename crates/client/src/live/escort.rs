use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::client::ClientInner;
use crate::{lock, now_ms};

/// As long as a host waits for them; past it a hand retry starts over with the bytes still here.
const ESCORT_MAX_MS: i64 = 15 * 60_000;
const STASH_KEPT_MS: i64 = zeron_doc::COMMAND_DEFAULT_TTL_MS;
const BACKOFF_BASE: Duration = Duration::from_secs(1);
const BACKOFF_CAP: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StashMeta {
    pub upload_id: String,
    pub chat_id: String,
    pub host_device_id: String,
    pub name: String,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default)]
    pub via_store: bool,
}

pub(crate) struct Escorts {
    dir: PathBuf,
    active: Mutex<HashMap<String, tokio_util::sync::CancellationToken>>,
    progress: Mutex<HashMap<String, HashMap<String, (usize, f64)>>>,
}

impl Escorts {
    pub(crate) fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("uploads"),
            active: Mutex::new(HashMap::new()),
            progress: Mutex::new(HashMap::new()),
        }
    }

    fn bin(&self, upload_id: &str) -> PathBuf {
        self.dir.join(format!("{upload_id}.bin"))
    }

    fn meta(&self, upload_id: &str) -> PathBuf {
        self.dir.join(format!("{upload_id}.json"))
    }

    pub(crate) fn stash(&self, meta: &StashMeta, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.bin(&meta.upload_id), bytes)?;
        self.save_meta(meta)
    }

    /// Replaced in one step: a reader, or a launch after a kill, never finds it half written.
    fn save_meta(&self, meta: &StashMeta) -> std::io::Result<()> {
        let path = self.meta(&meta.upload_id);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(meta).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    pub(crate) fn remove(&self, upload_id: &str) {
        let _ = std::fs::remove_file(self.bin(upload_id));
        let _ = std::fs::remove_file(self.meta(upload_id));
    }

    pub(crate) fn load(&self, upload_id: &str) -> Option<(StashMeta, Vec<u8>)> {
        let meta: StashMeta =
            serde_json::from_slice(&std::fs::read(self.meta(upload_id)).ok()?).ok()?;
        let bytes = std::fs::read(self.bin(upload_id)).ok()?;
        Some((meta, bytes))
    }

    fn load_meta(&self, upload_id: &str) -> Option<StashMeta> {
        serde_json::from_slice(&std::fs::read(self.meta(upload_id)).ok()?).ok()
    }

    pub(crate) fn keep_for(&self, upload_id: &str, message_id: &str) {
        let Some(mut meta) = self.load_meta(upload_id) else {
            return;
        };
        meta.message_id = Some(message_id.to_owned());
        if let Err(err) = self.save_meta(&meta) {
            tracing::warn!(upload = %upload_id, %err, "attachment stash not updated");
        }
    }

    pub(crate) fn kept_for_chat(&self, chat_id: &str) -> Vec<(String, String)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".json")?.to_owned();
                let meta = self.load_meta(&id)?;
                (meta.chat_id == chat_id && meta.via_store)
                    .then_some(meta.message_id)
                    .flatten()
                    .map(|message| (message, id))
            })
            .collect()
    }

    pub(crate) fn remove_stored(&self, upload_id: &str) {
        if self.load_meta(upload_id).is_some_and(|meta| meta.via_store) {
            self.remove(upload_id);
        }
    }

    pub(crate) fn stored(&self, upload_id: &str) -> bool {
        self.load_meta(upload_id).is_some_and(|meta| meta.via_store)
    }

    pub(crate) fn send_by_peer(&self, inner: &Arc<ClientInner>, upload_id: &str) {
        let Some(mut meta) = self.load_meta(upload_id) else {
            return;
        };
        meta.via_store = false;
        meta.created_at_ms = now_ms();
        if let Err(err) = self.save_meta(&meta) {
            tracing::warn!(upload = %upload_id, %err, "attachment stash not updated");
            return;
        }
        self.spawn(inner, upload_id);
    }

    fn alone(&self, upload_id: &str) -> bool {
        lock(&self.active).keys().all(|id| id == upload_id)
    }

    /// The person tapped retry on the message that names it.
    pub(crate) fn send_again(&self, inner: &Arc<ClientInner>, upload_id: &str) {
        if !self.stored(upload_id) {
            self.send_by_peer(inner, upload_id);
        }
    }

    pub(crate) fn pending_for(&self, chat_id: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".json")?.to_owned();
                let meta: StashMeta =
                    serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
                (meta.chat_id == chat_id && !meta.via_store).then_some(id)
            })
            .collect()
    }

    pub(crate) fn respawn(&self, inner: &Arc<ClientInner>) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".json")
                && self.load_meta(id).is_some_and(|meta| !meta.via_store)
            {
                self.spawn(inner, id);
            }
        }
    }

    pub(crate) fn respawn_chat(&self, inner: &Arc<ClientInner>, chat_id: &str) {
        for id in self.pending_for(chat_id) {
            self.spawn(inner, &id);
        }
    }

    fn report(&self, chat_id: &str, upload_id: &str, bytes: usize, fraction: f64) -> Option<f64> {
        let stopped = lock(&self.active)
            .get(upload_id)
            .is_none_or(|stop| stop.is_cancelled());
        let mut progress = lock(&self.progress);
        if stopped {
            return progress.get(chat_id).map(overall);
        }
        let chat = progress.entry(chat_id.to_owned()).or_default();
        chat.insert(upload_id.to_owned(), (bytes, fraction));
        Some(overall(chat))
    }

    pub(crate) fn discard(&self, chat_id: &str, upload_id: &str) -> Option<f64> {
        self.remove(upload_id);
        if let Some(stop) = lock(&self.active).get(upload_id) {
            stop.cancel();
        }
        self.settle(chat_id, upload_id, false)
    }

    fn settle(&self, chat_id: &str, upload_id: &str, landed: bool) -> Option<f64> {
        let mut progress = lock(&self.progress);
        let chat = progress.get_mut(chat_id)?;
        if landed {
            if let Some(entry) = chat.get_mut(upload_id) {
                entry.1 = 1.0;
            }
        } else {
            chat.remove(upload_id);
        }
        if chat.values().all(|(_, fraction)| *fraction >= 1.0) {
            progress.remove(chat_id);
            return None;
        }
        Some(overall(chat))
    }

    pub(crate) fn spawn(&self, inner: &Arc<ClientInner>, upload_id: &str) {
        let cancel = inner.cancel.child_token();
        {
            let mut active = lock(&self.active);
            if active.contains_key(upload_id) {
                return;
            }
            active.insert(upload_id.to_owned(), cancel.clone());
        }
        let weak: Weak<ClientInner> = Arc::downgrade(inner);
        let upload_id = upload_id.to_owned();
        crate::runtime::shared().spawn(async move {
            run(weak.clone(), &upload_id, cancel).await;
            if let Some(inner) = weak.upgrade()
                && let Some(live) = inner.live()
            {
                lock(&live.escorts.active).remove(&upload_id);
            }
        });
    }
}

fn overall(chat: &HashMap<String, (usize, f64)>) -> f64 {
    let total: usize = chat.values().map(|(bytes, _)| *bytes).sum();
    if total == 0 {
        return 0.0;
    }
    chat.values()
        .map(|(bytes, fraction)| *bytes as f64 * fraction)
        .sum::<f64>()
        / total as f64
}

async fn run(
    weak: Weak<ClientInner>,
    upload_id: &str,
    cancel: tokio_util::sync::CancellationToken,
) {
    let mut backoff = BACKOFF_BASE;
    let landed = super::relay::Landed::default();
    loop {
        let Some(inner) = weak.upgrade() else { return };
        let Some(live) = inner.live() else { return };
        let Some((meta, bytes)) = live.escorts.load(upload_id) else {
            return;
        };
        let core = inner.session_core(&meta.chat_id);
        let age = now_ms() - meta.created_at_ms;
        if age > ESCORT_MAX_MS {
            tracing::warn!(upload = %upload_id, chat = %meta.chat_id, "attachment escort expired");
            if age > STASH_KEPT_MS {
                live.escorts.remove(upload_id);
            }
            let left = live.escorts.settle(&meta.chat_id, upload_id, false);
            if let Some(core) = &core {
                core.set_transfer_progress(left);
            }
            return;
        }
        let progress: Option<crate::rpc::ProgressFn> = core.as_ref().map(|core| {
            let core = Arc::downgrade(core);
            let (weak, chat, upload, bytes) = (
                weak.clone(),
                meta.chat_id.clone(),
                upload_id.to_owned(),
                bytes.len(),
            );
            Arc::new(move |fraction: f64| {
                let (Some(core), Some(inner)) = (core.upgrade(), weak.upgrade()) else {
                    return;
                };
                let Some(live) = inner.live() else { return };
                core.set_transfer_progress(live.escorts.report(&chat, &upload, bytes, fraction));
            }) as crate::rpc::ProgressFn
        });
        let direct = live
            .direct()
            .filter(|_| !zeron_proto::is_cloud_device(&meta.host_device_id, ""))
            .map(|peers| {
                peers.warm(&meta.host_device_id);
                Arc::new(peers.clone()) as Arc<dyn zeron_term_link::remote::Direct>
            });
        let upload = live.relay.upload(
            &meta.host_device_id,
            upload_id,
            &meta.name,
            &bytes,
            &landed,
            direct,
            progress,
        );
        let relay_result = tokio::select! {
            result = upload => result,
            () = cancel.cancelled() => return,
        };
        match relay_result {
            Ok(path) => {
                let left = live.escorts.settle(&meta.chat_id, upload_id, true);
                if let Some(core) = &core {
                    core.set_transfer_progress(left);
                }
                tracing::info!(upload = %upload_id, %path, "attachment escorted");
                live.escorts.remove(upload_id);
                if live.escorts.alone(upload_id)
                    && let Some(peers) = live.direct()
                {
                    peers.release_if_idle(&meta.host_device_id);
                }
                inner.nudge_host(&meta.chat_id);
                return;
            }
            Err(err) => {
                tracing::warn!(upload = %upload_id, error = %err, "attachment escort failed; retrying");
            }
        }
        let mut link_ups = live.relay.link_ups();
        drop(inner);
        tokio::select! {
            waited = super::wait_backoff(&cancel, backoff) => if !waited {
                return;
            },
            _ = link_ups.changed() => {}
        }
        backoff = (backoff * 2).min(BACKOFF_CAP);
    }
}
