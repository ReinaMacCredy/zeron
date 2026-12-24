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

/// How much smaller than what is asked for a picture's first look is.
const GLANCE: u32 = 3;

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
#[derive(Clone, Copy)]
enum For<'a> {
    /// Nobody yet: it leaves the way free for what the chat says.
    Later,
    Row,
    /// Until it closes.
    Viewer(&'a CancellationToken),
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

pub(super) async fn read_ahead(client: &Client, file: &Remote) {
    if kept(client, file).await.is_none() {
        let _ = download(client, file, None, For::Later).await;
    }
}

/// What the file holds now, if that is something else.
async fn newer(client: &Client, file: &Remote, known: &HostFile, who: For<'_>) -> Option<HostFile> {
    if !matches!(known.revision, Revision::At(_)) || !client.may_have_changed(file, known).await {
        return None;
    }
    let now = download(client, file, Some(&known.revision), who).await;
    now.ok().filter(|now| now.bytes != known.bytes)
}

async fn download(
    client: &Client,
    file: &Remote,
    outdated: Option<&Revision>,
    who: For<'_>,
) -> Result<HostFile> {
    let key = file.key();
    let cache = &client.inner.attachment_cache;
    let (mut outcome, arrived) = {
        let mut files = lock(&cache.downloads.0);
        if !files.running.contains_key(&key) {
            // The last download ended since the caller looked.
            let held = cache.held(&key.0, &key.1);
            let held = held.filter(|held| Some(&held.revision) != outdated);
            let whole = || cache.held(&key.0, &file.whole().key().1);
            if let Some(held) = held.or_else(|| outdated.is_none().then(whole).flatten()) {
                return Ok(held);
            }
            let started = start(client, file, &key, &mut files);
            started.arrived.set_ahead(true);
            files.running.insert(key.clone(), started);
        }
        let running = files.running.get_mut(&key).expect("just started");
        match who {
            For::Viewer(_) => running.viewers += 1,
            For::Row | For::Later => running.goes_on = true,
        }
        if !matches!(who, For::Later) {
            running.arrived.set_ahead(false);
        }
        (running.outcome.clone(), running.arrived.clone())
    };
    let left = async {
        match who {
            For::Viewer(closed) => closed.cancelled().await,
            For::Row | For::Later => std::future::pending().await,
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
        if let Ok(came) = &result {
            if came.reduced || file.fit.is_none() {
                cache.keep(&key.0, &key.1, came).await;
            } else {
                cache.forget(&key.0, &key.1).await;
                cache.keep(&key.0, &file.whole().key().1, came).await;
            }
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

#[derive(Default)]
struct Shown {
    file: Option<HostFile>,
    then: Then,
}

#[derive(Default)]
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

    fn who(&self) -> For<'_> {
        self.closed.as_ref().map_or(For::Row, For::Viewer)
    }

    /// A picture's first look: a fraction of the bytes, so it is there in one answer.
    fn glance(&self) -> Option<Remote> {
        let [width, height] = self.file.fit?;
        Some(Remote {
            fit: Some([width / GLANCE, height / GLANCE]),
            ..self.file.clone()
        })
    }

    /// What there is to show next: the copy from before, then what the file holds now if that is something else;
    /// or a first look at a picture, then one that fits. `None` once there is nothing better. After an error it can
    /// be asked again and goes on from there.
    pub async fn next(&self) -> Result<Option<Arc<Vec<u8>>>> {
        let mut shown = self.shown.lock().await;
        let (client, who) = (&self.client, self.who());
        let (next, then) = match (&shown.then, &shown.file) {
            (Then::First, _) => match (kept(client, &self.file).await, self.glance()) {
                (Some(kept), _) => (Some(kept), Then::Newer),
                (None, Some(glance)) => {
                    let first = download(client, &glance, None, who).await?;
                    let then = if first.reduced {
                        Then::Sharper
                    } else {
                        Then::Nothing
                    };
                    (Some(first), then)
                }
                (None, None) => (
                    Some(download(client, &self.file, None, who).await?),
                    Then::Nothing,
                ),
            },
            (Then::Sharper, _) => (
                Some(download(client, &self.file, None, who).await?),
                Then::Nothing,
            ),
            (Then::Newer, Some(kept)) => {
                (newer(client, &self.file, kept, who).await, Then::Nothing)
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
        let mut shown = self.shown.lock().await;
        if let Some(file) = shown.file.as_ref().filter(|file| !file.reduced) {
            return Ok(file.bytes.clone());
        }
        let whole = self.file.whole();
        let kept = kept(&self.client, &whole).await;
        let seen = shown.file.as_ref().map(|file| &file.revision);
        let file = match kept {
            Some(kept)
                if Some(&kept.revision) == seen
                    || !self.client.may_have_changed(&whole, &kept).await =>
            {
                kept
            }
            kept => {
                let outdated = kept.map(|kept| kept.revision);
                download(&self.client, &whole, outdated.as_ref(), self.who()).await?
            }
        };
        let bytes = file.bytes.clone();
        *shown = Shown {
            file: Some(file),
            then: Then::Nothing,
        };
        Ok(bytes)
    }

    /// How much of it has come, from 0 to 1, while that is known.
    pub fn progress(&self) -> Option<f64> {
        let files = lock(&self.client.inner.attachment_cache.downloads.0);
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
