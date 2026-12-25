//! One download per file: whoever asks while it runs waits for the same one, and one a row asked for goes on without
//! it. Otherwise it ends with the last who waits: a viewer that closed, or a chat that was left before its pages were
//! needed.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::{HostFile, Revision};
use crate::client::{Client, ClientInner};
use crate::error::{ClientError, Result};
use crate::live::relay::Arrived;
use crate::lock;

/// Files that stopped half way and wait to be asked for again.
const MAX_WAITING: usize = 8;

/// How much smaller than what is asked for a picture's first look is.
const GLANCE: u32 = 3;

/// How long a host that does not answer is asked again whether a copy from before is still right.
const CHECK_FOR: Duration = Duration::from_secs(5);
const CHECK_AGAIN: Duration = Duration::from_secs(1);

type Key = (String, String);
type Outcome = watch::Receiver<Option<Result<HostFile>>>;

/// A file of another device, and how its host is asked for it.
#[derive(Debug, Clone)]
pub(crate) struct Remote {
    pub device: String,
    pub place: Place,
    /// A picture no wider and no higher than this will do. An older host sends the file itself, and so does every
    /// host when a copy would not be much lighter.
    pub fit: Option<[u32; 2]>,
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
        let mut name = match &self.place {
            Place::Whole(path) => path.clone(),
            Place::Chat { chat_id, path } => format!("chat {chat_id}\n{path}"),
            Place::Project { space_id, path } => format!("project {space_id}\n{path}"),
        };
        if let Some([width, height]) = self.fit {
            name += &format!("\n{width}x{height}");
        }
        (self.device.clone(), name)
    }

    fn whole(&self) -> Self {
        Self {
            fit: None,
            ..self.clone()
        }
    }
}

/// Who a download is for.
#[derive(Clone, Copy, PartialEq)]
enum For {
    /// Nobody yet.
    Later,
    Row,
    Viewer,
}

#[derive(Default)]
pub(super) struct Downloads {
    files: Mutex<Files>,
    /// Somebody came or left, or a download ended.
    changed: Notify,
    /// Held by the one file that is loaded before anybody asks.
    ahead: tokio::sync::Mutex<()>,
}

impl Downloads {
    fn a_person_waits(&self) -> bool {
        lock(&self.files).running.values().any(Running::asked_for)
    }
}

#[derive(Default)]
struct Files {
    running: HashMap<Key, Running>,
    waiting: VecDeque<(Key, Arc<Arrived>)>,
}

struct Running {
    outcome: Outcome,
    arrived: Arc<Arrived>,
    stop: CancellationToken,
    later: usize,
    viewers: usize,
    /// A row asked for it.
    goes_on: bool,
}

impl Running {
    fn asked_for(&self) -> bool {
        self.goes_on || self.viewers > 0
    }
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

/// One who waits for a download, until it is dropped.
struct Waiting<'a> {
    downloads: &'a Downloads,
    key: Key,
    arrived: Arc<Arrived>,
    who: For,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut files = lock(&self.downloads.files);
        let this = |running: &&mut Running| Arc::ptr_eq(&running.arrived, &self.arrived);
        let Some(running) = files.running.get_mut(&self.key).filter(this) else {
            return;
        };
        match self.who {
            For::Later => running.later -= 1,
            For::Viewer => running.viewers -= 1,
            For::Row => {}
        }
        running.arrived.set_ahead(!running.asked_for());
        if !running.asked_for() && running.later == 0 {
            running.stop.cancel();
            files.ends(self.key.clone(), &self.arrived, false);
        }
        drop(files);
        self.downloads.changed.notify_waiters();
    }
}

async fn kept(client: &Client, file: &Remote) -> Option<HostFile> {
    let cache = &client.inner.attachment_cache;
    let (device, name) = file.key();
    let mut kept = cache.find(&device, &name).await;
    if kept.is_none() && file.fit.is_some() {
        kept = cache.find(&device, &file.whole().key().1).await;
    }
    kept
}

/// One read before shows as it was then; a change is looked for after.
pub(crate) async fn read(client: &Client, file: &Remote) -> Result<HostFile> {
    let Some(kept) = kept(client, file).await else {
        return download(client, file, None, For::Row).await;
    };
    let (client, file, known) = (client.clone(), file.clone(), kept.clone());
    crate::runtime::shared().spawn(async move { newer(&client, &file, &known, For::Row).await });
    Ok(kept)
}

/// One file after the other, until it is dropped, and only from a host that sends as little at a time as it is asked
/// for: what a person taps would wait long behind an older one's pieces.
pub(super) async fn read_ahead(client: &Client, file: &Remote) {
    let _turn = client.inner.attachment_cache.downloads.ahead.lock().await;
    if kept(client, file).await.is_none() && client.sends_small_pieces(file).await {
        let _ = download(client, file, None, For::Later).await;
    }
}

/// What the file holds now, if that is something else.
async fn newer(
    client: &Client,
    file: &Remote,
    known: &HostFile,
    who: For,
) -> Result<Option<HostFile>> {
    let began = tokio::time::Instant::now();
    loop {
        let now = match client.may_have_changed(file, known).await {
            Ok(false) => return Ok(None),
            Ok(true) => download(client, file, Some(&known.revision), who).await,
            Err(err) => Err(err),
        };
        match now {
            Err(ClientError::HostUnavailable(_)) if began.elapsed() < CHECK_FOR => {
                tokio::time::sleep(CHECK_AGAIN).await;
            }
            now => return now.map(|now| Some(now).filter(|now| now.bytes != known.bytes)),
        }
    }
}

async fn download(
    client: &Client,
    file: &Remote,
    outdated: Option<&Revision>,
    who: For,
) -> Result<HostFile> {
    let key = file.key();
    let cache = &client.inner.attachment_cache;
    let downloads = &cache.downloads;
    let (mut outcome, _waiting) = {
        let mut files = lock(&downloads.files);
        if !files.running.contains_key(&key) {
            // The last download ended since the caller looked.
            let held = cache.held(&key.0, &key.1);
            let held = held.filter(|held| Some(&held.revision) != outdated);
            let whole = || cache.held(&key.0, &file.whole().key().1);
            if let Some(held) = held.or_else(|| outdated.is_none().then(whole).flatten()) {
                return Ok(held);
            }
            let started = start(client, file, &key, &mut files, who == For::Later);
            files.running.insert(key.clone(), started);
        }
        let running = files.running.get_mut(&key).expect("just started");
        match who {
            For::Later => running.later += 1,
            For::Row => running.goes_on = true,
            For::Viewer => running.viewers += 1,
        }
        let arrived = running.arrived.clone();
        arrived.set_ahead(!running.asked_for());
        let waiting = Waiting {
            downloads,
            key,
            arrived,
            who,
        };
        (running.outcome.clone(), waiting)
    };
    downloads.changed.notify_waiters();
    let outcome = outcome.wait_for(Option::is_some).await;
    let outcome = outcome.ok().and_then(|outcome| outcome.clone());
    outcome.unwrap_or(Err(ClientError::Closed))
}

fn start(client: &Client, file: &Remote, key: &Key, files: &mut Files, ahead: bool) -> Running {
    let waited = files.waiting.iter().position(|(of, _)| of == key);
    let waited = waited.and_then(|at| files.waiting.remove(at));
    let arrived = waited.map_or_else(Default::default, |(_, arrived)| Arc::new(arrived.take()));
    arrived.set_ahead(ahead);
    let stop = client.inner.cancel.child_token();
    let (done, outcome) = watch::channel(None);
    let running = Running {
        outcome,
        arrived: arrived.clone(),
        stop: stop.clone(),
        later: 0,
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
        if let Ok(came) = &result {
            if came.reduced || file.fit.is_none() {
                cache.keep(&key.0, &key.1, came).await;
            } else {
                cache.forget(&key.0, &key.1).await;
                cache.keep(&key.0, &file.whole().key().1, came).await;
            }
        }
        lock(&cache.downloads.files).ends(key, &arrived, result.is_ok());
        cache.downloads.changed.notify_waiters();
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

/// Resolves when a download may ask for more: not in the background, and while nobody waits for it, not before what a
/// person asked for is there.
pub(crate) async fn may_ask(inner: &ClientInner, have: &Arrived) {
    let downloads = &inner.attachment_cache.downloads;
    loop {
        let changed = downloads.changed.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        if !have.is_ahead() || !downloads.a_person_waits() {
            break;
        }
        changed.await;
    }
    in_foreground(inner).await;
}

/// A file on its way to a screen that shows it as it comes.
pub struct FileLoad {
    client: Client,
    file: Remote,
    /// Set when the download is only for who looks at it now.
    closed: Option<CancellationToken>,
    shown: tokio::sync::Mutex<Shown>,
}

#[derive(Default)]
struct Shown {
    file: Option<HostFile>,
    then: Then,
}

#[derive(Clone, Copy, Default)]
enum Then {
    #[default]
    First,
    /// The copy shown is there only until this one comes.
    Sharper,
    /// The copy shown is from before.
    Newer,
    Nothing,
}

impl FileLoad {
    pub(crate) fn new(client: &Client, file: Remote, viewer: bool) -> Self {
        Self {
            client: client.clone(),
            file,
            closed: viewer.then(CancellationToken::new),
            shown: tokio::sync::Mutex::default(),
        }
    }

    /// The same file for a screen of another size.
    pub fn fitting(&self, fit: [u32; 2]) -> Self {
        let file = Remote {
            fit: Some(fit),
            ..self.file.clone()
        };
        Self::new(&self.client, file, self.closed.is_some())
    }

    fn who(&self) -> For {
        self.closed.as_ref().map_or(For::Row, |_| For::Viewer)
    }

    async fn until_closed<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let Some(closed) = &self.closed else {
            return work.await;
        };
        let done = closed.run_until_cancelled(work).await;
        done.unwrap_or(Err(ClientError::Closed))
    }

    /// A picture's first look: a fraction of the bytes, so it is there in one answer.
    fn glance(&self) -> Option<Remote> {
        let [width, height] = self.file.fit?;
        Some(Remote {
            fit: Some([width / GLANCE, height / GLANCE]),
            ..self.file.clone()
        })
    }

    /// The copy from when the phone was held the other way.
    async fn turned(&self) -> Option<HostFile> {
        let [width, height] = self.file.fit?;
        let turned = Remote {
            fit: Some([height, width]),
            ..self.file.clone()
        };
        let (device, name) = turned.key();
        let cache = &self.client.inner.attachment_cache;
        cache.find(&device, &name).await
    }

    /// What there is to show next: the copy from before, then what the file holds now if that is something else;
    /// or a first look at a picture, then one that fits. `None` once there is nothing better. After an error it can
    /// be asked again and goes on from there; what is shown by then may be out of date.
    pub async fn next(&self) -> Result<Option<Arc<Vec<u8>>>> {
        self.until_closed(self.step()).await
    }

    async fn step(&self) -> Result<Option<Arc<Vec<u8>>>> {
        let mut shown = self.shown.lock().await;
        let (client, who) = (&self.client, self.who());
        let (next, then) = match (shown.then, shown.file.clone()) {
            (Then::First, _) => {
                if let Some(kept) = kept(client, &self.file).await {
                    (Some(kept), Then::Newer)
                } else if let Some(turned) = self.turned().await {
                    (Some(turned), Then::Sharper)
                } else if let Some(glance) = self.glance() {
                    let first = download(client, &glance, None, who).await?;
                    let then = if first.reduced {
                        Then::Sharper
                    } else {
                        Then::Nothing
                    };
                    (Some(first), then)
                } else {
                    let file = download(client, &self.file, None, who).await?;
                    (Some(file), Then::Nothing)
                }
            }
            (Then::Sharper, _) => (
                Some(download(client, &self.file, None, who).await?),
                Then::Nothing,
            ),
            (Then::Newer, Some(kept)) => {
                // A closer look at the copy shown does not wait for this.
                drop(shown);
                let now = newer(client, &self.file, &kept, who).await?;
                shown = self.shown.lock().await;
                let closer = shown.file.as_ref().filter(|file| !file.reduced);
                let closer = closer.map(|file| &file.revision);
                let now = now.filter(|now| Some(&now.revision) != closer);
                (now, Then::Nothing)
            }
            _ => (None, Then::Nothing),
        };
        shown.then = then;
        let bytes = next.as_ref().map(|file| file.bytes.clone());
        shown.file = next.or(shown.file.take());
        Ok(bytes)
    }

    /// The file itself, for who looks closer than the copy shows or takes it along.
    pub async fn original(&self) -> Result<Arc<Vec<u8>>> {
        self.until_closed(self.whole()).await
    }

    async fn whole(&self) -> Result<Arc<Vec<u8>>> {
        let mut shown = self.shown.lock().await;
        if let Some(file) = shown.file.as_ref().filter(|file| !file.reduced) {
            return Ok(file.bytes.clone());
        }
        let whole = self.file.whole();
        let kept = kept(&self.client, &whole).await;
        let seen = shown.file.as_ref().map(|file| &file.revision);
        // Only a file named by its whole path has one revision for itself and its copies.
        let other = matches!(whole.place, Place::Whole(_));
        let file = match kept {
            Some(kept)
                if Some(&kept.revision) == seen
                    || !(self.client.may_have_changed(&whole, &kept).await).unwrap_or(other) =>
            {
                kept
            }
            kept => {
                let outdated = kept.map(|kept| kept.revision);
                download(&self.client, &whole, outdated.as_ref(), self.who()).await?
            }
        };
        let bytes = file.bytes.clone();
        shown.file = Some(file);
        if !matches!(shown.then, Then::Newer) {
            shown.then = Then::Nothing;
        }
        Ok(bytes)
    }

    /// How much of it has come, from 0 to 1, while that is known.
    pub fn progress(&self) -> Option<f64> {
        let files = lock(&self.client.inner.attachment_cache.downloads.files);
        let of = |file: Remote| files.running.get(&file.key())?.arrived.fraction();
        of(self.file.whole())
            .or_else(|| of(self.glance()?))
            .or_else(|| of(self.file.clone()))
    }

    /// The viewer is gone.
    pub fn close(&self) {
        if let Some(closed) = &self.closed {
            closed.cancel();
        }
    }
}
