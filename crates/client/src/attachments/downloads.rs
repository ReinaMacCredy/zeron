//! One download per file: whoever asks while it runs waits for the same one, and it goes on when they leave.
//! A viewer is the exception: closed, it takes the download along unless somebody else wants the file.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::{HostFile, Revision};
use crate::client::{Client, ClientInner};
use crate::error::{ClientError, Result};
use crate::live::relay::Arrived;
use crate::lock;

/// Files that stopped half way and wait to be asked for again.
const MAX_WAITING: usize = 8;

type Key = (String, String);
type Outcome = watch::Receiver<Option<Result<HostFile>>>;

/// A file of another device, and how its host is asked for it.
#[derive(Debug, Clone)]
pub(crate) struct Remote {
    pub device: String,
    pub place: Place,
}

#[derive(Debug, Clone)]
pub(crate) enum Place {
    /// By its whole path: an upload, an agent's page, a picture in a chat's folder.
    Whole(String),
    Chat {
        chat_id: String,
        path: String,
    },
    Project {
        space_id: String,
        path: String,
    },
}

impl Remote {
    fn key(&self) -> Key {
        let name = match &self.place {
            Place::Whole(path) => path.clone(),
            Place::Chat { chat_id, path } => format!("chat {chat_id}\n{path}"),
            Place::Project { space_id, path } => format!("project {space_id}\n{path}"),
        };
        (self.device.clone(), name)
    }
}

#[derive(Default)]
pub(super) struct Downloads(Mutex<Files>);

#[derive(Default)]
struct Files {
    running: HashMap<Key, Running>,
    waiting: VecDeque<(Key, Arc<Arrived>)>,
}

struct Running {
    outcome: Outcome,
    arrived: Arc<Arrived>,
    stop: CancellationToken,
    viewers: usize,
    /// Asked for by more than viewers.
    goes_on: bool,
}

impl Files {
    fn ends(&mut self, key: Key, arrived: &Arc<Arrived>, whole: bool) {
        let this = |running: &Running| Arc::ptr_eq(&running.arrived, arrived);
        if !self.running.get(&key).is_some_and(this) {
            return;
        }
        self.running.remove(&key);
        if !whole && arrived.can_wait() {
            self.waiting.push_back((key, arrived.clone()));
            if self.waiting.len() > MAX_WAITING {
                self.waiting.pop_front();
            }
        }
    }
}

/// One read before shows as it was then; a change is looked for after.
pub(crate) async fn read(client: &Client, file: &Remote) -> Result<HostFile> {
    let (device, name) = file.key();
    let Some(kept) = client.inner.attachment_cache.find(&device, &name).await else {
        return download(client, file, None, None).await;
    };
    let (client, file, known) = (client.clone(), file.clone(), kept.clone());
    crate::runtime::shared().spawn(async move { newer(&client, &file, &known, None).await });
    Ok(kept)
}

/// What the file holds now, if that is something else.
async fn newer(
    client: &Client,
    file: &Remote,
    known: &HostFile,
    closed: Option<&CancellationToken>,
) -> Option<HostFile> {
    if !matches!(known.revision, Revision::At(_)) || !client.may_have_changed(file, known).await {
        return None;
    }
    let now = download(client, file, Some(&known.revision), closed).await;
    now.ok().filter(|now| now.bytes != known.bytes)
}

async fn download(
    client: &Client,
    file: &Remote,
    outdated: Option<&Revision>,
    closed: Option<&CancellationToken>,
) -> Result<HostFile> {
    let key = file.key();
    let cache = &client.inner.attachment_cache;
    let (mut outcome, arrived) = {
        let mut files = lock(&cache.downloads.0);
        if !files.running.contains_key(&key) {
            // The last download ended since the caller looked.
            if let Some(held) = cache.held(&key.0, &key.1)
                && Some(&held.revision) != outdated
            {
                return Ok(held);
            }
            let started = start(client, file, &key, &mut files);
            files.running.insert(key.clone(), started);
        }
        let running = files.running.get_mut(&key).expect("just started");
        match closed {
            Some(_) => running.viewers += 1,
            None => running.goes_on = true,
        }
        (running.outcome.clone(), running.arrived.clone())
    };
    let left = async {
        match closed {
            Some(closed) => closed.cancelled().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        outcome = outcome.wait_for(Option::is_some) => {
            let outcome = outcome.ok().and_then(|outcome| outcome.clone());
            outcome.unwrap_or(Err(ClientError::Closed))
        }
        _ = left => {
            let mut files = lock(&cache.downloads.0);
            if let Some(running) = files.running.get_mut(&key) && Arc::ptr_eq(&running.arrived, &arrived) {
                running.viewers -= 1;
                if running.viewers == 0 && !running.goes_on {
                    running.stop.cancel();
                    files.ends(key, &arrived, false);
                }
            }
            Err(ClientError::Closed)
        }
    }
}

fn start(client: &Client, file: &Remote, key: &Key, files: &mut Files) -> Running {
    let waited = files.waiting.iter().position(|(of, _)| of == key);
    let waited = waited.and_then(|at| files.waiting.remove(at));
    let arrived = waited.map_or_else(Default::default, |(_, arrived)| arrived);
    let stop = client.inner.cancel.child_token();
    let (done, outcome) = watch::channel(None);
    let running = Running {
        outcome,
        arrived: arrived.clone(),
        stop: stop.clone(),
        viewers: 0,
        goes_on: false,
    };
    let (client, file, key) = (client.clone(), file.clone(), key.clone());
    crate::runtime::shared().spawn(async move {
        let result = tokio::select! {
            result = client.fetch(&file, &arrived) => result,
            _ = stop.cancelled() => Err(ClientError::Closed),
        };
        let cache = &client.inner.attachment_cache;
        if let Ok(file) = &result {
            cache.keep(&key.0, &key.1, file).await;
        }
        lock(&cache.downloads.0).ends(key, &arrived, result.is_ok());
        done.send_replace(Some(result));
    });
    running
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

/// A file on its way to a screen that shows it as it comes.
pub struct FileLoad {
    client: Client,
    file: Remote,
    /// Set when the download is only for who looks at it now.
    closed: Option<CancellationToken>,
    shown: tokio::sync::Mutex<Shown>,
}

enum Shown {
    Nothing,
    Kept(HostFile),
    AsItIs,
}

impl FileLoad {
    pub(crate) fn new(client: &Client, file: Remote, viewer: bool) -> Self {
        Self {
            client: client.clone(),
            file,
            closed: viewer.then(CancellationToken::new),
            shown: tokio::sync::Mutex::new(Shown::Nothing),
        }
    }

    /// What there is to show next: the copy from before, then what the file holds now if that is something else.
    /// `None` once there is nothing better. After an error it can be asked again and goes on from there.
    pub async fn next(&self) -> Result<Option<Arc<Vec<u8>>>> {
        let mut shown = self.shown.lock().await;
        let closed = self.closed.as_ref();
        let next = match &*shown {
            Shown::Nothing => {
                let (device, name) = self.file.key();
                let kept = self
                    .client
                    .inner
                    .attachment_cache
                    .find(&device, &name)
                    .await;
                if let Some(kept) = kept {
                    *shown = Shown::Kept(kept.clone());
                    return Ok(Some(kept.bytes));
                }
                Some(download(&self.client, &self.file, None, closed).await?)
            }
            Shown::Kept(kept) => newer(&self.client, &self.file, kept, closed).await,
            Shown::AsItIs => None,
        };
        *shown = Shown::AsItIs;
        Ok(next.map(|file| file.bytes))
    }

    /// How much of it has come, from 0 to 1, while that is known.
    pub fn progress(&self) -> Option<f64> {
        let files = lock(&self.client.inner.attachment_cache.downloads.0);
        files.running.get(&self.file.key())?.arrived.fraction()
    }

    /// The viewer is gone.
    pub fn close(&self) {
        if let Some(closed) = &self.closed {
            closed.cancel();
        }
    }
}
