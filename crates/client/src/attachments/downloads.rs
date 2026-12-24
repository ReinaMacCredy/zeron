//! One download per file: whoever asks while it runs waits for the same one, and it goes on when they leave.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use super::{HostFile, Revision};
use crate::client::{Backend, ClientInner};
use crate::error::{ClientError, Result};
use crate::live::relay::Arrived;
use crate::lock;

/// Files that stopped half way and wait to be asked for again.
const MAX_WAITING: usize = 8;

type Key = (String, String);
type Outcome = watch::Receiver<Option<Result<HostFile>>>;

#[derive(Default)]
pub(super) struct Downloads(Mutex<Files>);

#[derive(Default)]
struct Files {
    running: HashMap<Key, Outcome>,
    waiting: VecDeque<(Key, Arc<Arrived>)>,
}

/// One read before shows as it was then; a change is looked for after.
pub(crate) async fn read(inner: &Arc<ClientInner>, device: &str, path: &str) -> Result<HostFile> {
    let Some(file) = inner.attachment_cache.find(device, path).await else {
        return download(inner, device, path, None).await;
    };
    if let Revision::At(known) = file.revision.clone() {
        let (inner, device, path) = (inner.clone(), device.to_owned(), path.to_owned());
        let size = file.bytes.len() as u64;
        crate::runtime::shared().spawn(async move {
            if let Some(live) = inner.live()
                && let Ok(now) = live.relay.attachment_revision(&device, &path, size).await
                && now != Revision::At(known.clone())
            {
                let _ = download(&inner, &device, &path, Some(Revision::At(known))).await;
            }
        });
    }
    Ok(file)
}

async fn download(
    inner: &Arc<ClientInner>,
    device: &str,
    path: &str,
    outdated: Option<Revision>,
) -> Result<HostFile> {
    let key = (device.to_owned(), path.to_owned());
    let cache = &inner.attachment_cache;
    let mut outcome = {
        let mut files = lock(&cache.downloads.0);
        if let Some(outcome) = files.running.get(&key) {
            outcome.clone()
        } else if let Some(file) = cache.held(device, path)
            && Some(&file.revision) != outdated.as_ref()
        {
            // The last download ended since the caller looked.
            return Ok(file);
        } else {
            let (done, outcome) = watch::channel(None);
            files.running.insert(key.clone(), outcome.clone());
            let waited = files.waiting.iter().position(|(of, _)| *of == key);
            let waited = waited.and_then(|at| files.waiting.remove(at));
            let arrived = waited.map_or_else(Default::default, |(_, arrived)| arrived);
            let inner = inner.clone();
            crate::runtime::shared().spawn(async move {
                let result = tokio::select! {
                    result = fetch(&inner, &key.0, &key.1, &arrived) => result,
                    _ = inner.cancel.cancelled() => Err(ClientError::Closed),
                };
                let mut files = lock(&inner.attachment_cache.downloads.0);
                files.running.remove(&key);
                if result.is_err() && arrived.can_wait() {
                    files.waiting.push_back((key, arrived));
                    if files.waiting.len() > MAX_WAITING {
                        files.waiting.pop_front();
                    }
                }
                drop(files);
                done.send_replace(Some(result));
            });
            outcome
        }
    };
    let outcome = outcome.wait_for(Option::is_some).await;
    let outcome = outcome.ok().and_then(|outcome| outcome.clone());
    outcome.unwrap_or(Err(ClientError::Closed))
}

async fn fetch(
    inner: &ClientInner,
    device: &str,
    path: &str,
    arrived: &Arrived,
) -> Result<HostFile> {
    let file = match inner.backend() {
        Backend::Demo(demo) => HostFile::lasting(demo.read_attachment(path).await?),
        Backend::Live(live) => {
            live.relay
                .read_attachment(inner, device, path, arrived)
                .await?
        }
    };
    inner.attachment_cache.keep(device, path, &file).await;
    Ok(file)
}

/// In the background nothing more is asked for; a download goes on once the app is back.
pub(crate) async fn in_foreground(inner: &ClientInner) {
    loop {
        let back = inner.terminals_wake.notified();
        tokio::pin!(back);
        back.as_mut().enable();
        if inner.is_foreground() {
            return;
        }
        back.await;
    }
}
