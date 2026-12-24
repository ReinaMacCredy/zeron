use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use futures::StreamExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use zeron_proto::{CheckoutChangeRequestStatus, LimitResumes, Session, SidebarSettings};
use zeron_rpc::{LinkCache, LinkCacheConfig, PeerLiveness, RpcError, methods};
use zeron_term_link::files::{DirectDevices, left_for_the_relay};

use super::direct_upload::DirectUpload;
use super::{Bearer, b64};
use crate::attachments::{HostFile, Revision, may_ask, named_by_content};
use crate::client::ClientInner;
use crate::error::{ClientError, Result};
use crate::rpc::ProgressFn;
use crate::{lock, now_ms};

const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Only ever shrink it: a retry under a larger slice leaves an earlier try's higher seqs staged on the host.
const UPLOAD_SLICE_BYTES: usize = 30_000;
/// Slices on their way at once: two keep a slow uplink busy, and more join while they are answered quickly.
const UPLOAD_START: usize = 2;
const UPLOAD_PARALLEL: usize = 8;
const UPLOAD_QUICK: Duration = Duration::from_secs(2);
const UPLOAD_SLICE_TRIES: u32 = 3;
const UPLOAD_COMMIT_TRIES: u32 = 3;
/// A device with presence older than this reads Dark (no dial) once the
/// registry has been live long enough to have heard its beats.
const DARK_AFTER_MS: i64 = 5 * 60_000;
const LIVENESS_WARMUP_MS: i64 = 60_000;
const WATCH_RETRY_MIN: Duration = Duration::from_millis(500);

pub(crate) fn deadline(method: &str) -> Duration {
    match method {
        methods::CREATE_WORKTREE => Duration::from_secs(120),
        methods::LIST_MODELS | methods::LIST_HARNESS_TOOLS | methods::RUN_CLAUDE_LOCAL_COMMAND => {
            Duration::from_secs(100)
        }
        // A link that is dead says so by its silence; a slice that is only slow is on its way.
        methods::UPLOAD_CHUNK
        | methods::READ_ATTACHMENT_CHUNK
        | methods::READ_WORKSPACE_IMAGE
        | methods::READ_WORKSPACE_FILE => Duration::from_secs(120),
        methods::UPLOAD_COMMIT => Duration::from_secs(150),
        methods::CHECK_HARNESS_UPDATES => Duration::from_secs(4 * 60),
        methods::PREPARE_ACP_AGENT | methods::MOVE_CHAT => Duration::from_secs(15 * 60),
        methods::APPLY_HARNESS_UPDATE => Duration::from_secs(20 * 60),
        _ => CALL_TIMEOUT,
    }
}

/// The slices of one upload the host still stages, kept across its retries.
/// It drops them all once none came for a while, and an older host then
/// commits what it has: acknowledgements that old are let go.
#[derive(Default)]
pub(crate) struct Landed(Mutex<Acks>);

#[derive(Default)]
struct Acks {
    seqs: HashSet<usize>,
    last_sent_ms: i64,
}

impl Landed {
    fn waiting(&self, total: usize, now: i64) -> std::collections::VecDeque<usize> {
        let mut acks = lock(&self.0);
        if !zeron_rpc::upload_acks_fresh(acks.last_sent_ms, now) {
            acks.seqs.clear();
        }
        (0..total).filter(|seq| !acks.seqs.contains(seq)).collect()
    }

    fn add(&self, seq: usize, sent_ms: i64, now: i64) -> usize {
        let mut acks = lock(&self.0);
        if !zeron_rpc::upload_acks_fresh(acks.last_sent_ms, now) {
            acks.seqs.clear();
        }
        acks.seqs.insert(seq);
        acks.last_sent_ms = acks.last_sent_ms.max(sent_ms);
        acks.seqs.len()
    }

    fn lost(&self, missing: &[Value]) {
        let mut acks = lock(&self.0);
        for seq in missing.iter().filter_map(Value::as_u64) {
            acks.seqs.remove(&(seq as usize));
        }
    }

    fn clear(&self) {
        lock(&self.0).seqs.clear();
    }
}

/// After a failure one slice at a time, widening again while they are answered quickly.
async fn send_slices<F, Fut>(
    total: usize,
    have: &Landed,
    send: F,
    landed: impl Fn(usize),
    now: impl Fn() -> i64,
) -> Result<()>
where
    F: Fn(usize) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    use futures::stream::{FuturesUnordered, StreamExt};

    let mut waiting = have.waiting(total, now());
    landed(total - waiting.len());
    let mut flying = FuturesUnordered::new();
    let mut window = UPLOAD_START;
    let mut failures = 0;
    loop {
        while flying.len() < window {
            let Some(seq) = waiting.pop_front() else {
                break;
            };
            let (sent, began) = (now(), tokio::time::Instant::now());
            let call = send(seq);
            flying.push(async move { (seq, sent, call.await, began.elapsed()) });
        }
        let Some((seq, sent, result, took)) = flying.next().await else {
            waiting = have.waiting(total, now());
            if waiting.is_empty() {
                return Ok(());
            }
            window = 1;
            continue;
        };
        match result {
            Ok(_) => {
                landed(have.add(seq, sent, now()));
                failures = 0;
                if took <= UPLOAD_QUICK {
                    window = (window + 1).min(UPLOAD_PARALLEL);
                } else if took > 3 * UPLOAD_QUICK {
                    window = (window - 1).max(1);
                }
            }
            Err(err @ (ClientError::Unsupported(_) | ClientError::HostError(_))) => {
                return Err(err);
            }
            Err(err) => {
                let mut again = vec![seq];
                if window > 1 {
                    while let Some((seq, sent, result, _)) = flying.next().await {
                        match result {
                            Ok(_) => landed(have.add(seq, sent, now())),
                            Err(
                                err @ (ClientError::Unsupported(_) | ClientError::HostError(_)),
                            ) => return Err(err),
                            Err(_) => again.push(seq),
                        }
                    }
                } else {
                    failures += 1;
                    if failures == UPLOAD_SLICE_TRIES {
                        return Err(err);
                    }
                    tokio::time::sleep(Duration::from_millis(50 * u64::from(failures))).await;
                }
                again.sort_unstable();
                for seq in again.into_iter().rev() {
                    waiting.push_front(seq);
                }
                window = 1;
            }
        }
    }
}

/// Every slice, then the commit; the slices a host names as missing go again.
async fn send_whole<F, Fut, C, CFut>(
    total: usize,
    have: &Landed,
    send: F,
    commit: C,
    landed: impl Fn(usize),
    now: impl Fn() -> i64,
) -> Result<String>
where
    F: Fn(usize) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
    C: Fn() -> CFut,
    CFut: std::future::Future<Output = Result<Value>>,
{
    for _ in 0..UPLOAD_COMMIT_TRIES {
        send_slices(total, have, &send, &landed, &now).await?;
        // Refused, the host may have let the staged slices go: all of them again.
        let reply = commit().await.inspect_err(|err| {
            if matches!(err, ClientError::HostError(_)) {
                have.clear();
            }
        })?;
        let Some(missing) = reply["missing"].as_array() else {
            return reply["path"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| ClientError::HostError("UploadCommit returned no path".into()));
        };
        have.lost(missing);
    }
    Err(ClientError::HostUnavailable(
        "the host keeps losing slices of the upload".into(),
    ))
}

/// Waits before asking again on a link that was lost. A host whose relay socket stalls is only replaced after its
/// 45 s write lease.
const READ_RETRY_BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

/// Small enough that a cut costs little and that what a chat says does not wait behind it; a multiple of 3, as
/// hosts cut. A host of an older age sends its own size.
pub(crate) const READ_PIECE_BYTES: u64 = 48 * 1024;
/// Of a file nobody waits for yet: what a person asks for meanwhile waits behind one of these.
const READ_AHEAD_BYTES: u64 = 24 * 1024;
/// The most a host sends in one answer. One answer is of one state of the file, however often it is written.
const READ_ANSWER_BYTES: u64 = 384 * 1024;
/// Pieces on their way at once: two keep a slow link busy, and more join while they come quickly. Then they grow, or
/// each of them would wait for a host far away.
const READ_START: usize = 2;
const READ_WINDOW: usize = 4;
const READ_QUICK: Duration = Duration::from_secs(1);
/// How often a file may change while it is read.
const READ_RESTARTS: usize = 3;
const READ_MAX_PIECES: usize = 1000;

fn revision(reply: &Value) -> Revision {
    let revision = reply["revision"].as_str().or(reply["contentHash"].as_str());
    revision.map_or(Revision::Unsaid, |r| Revision::At(r.to_owned()))
}

/// What has come of one file. It outlives a lost link, and a reader that gave up.
#[derive(Default)]
pub(crate) struct Arrived(Mutex<Pieces>);

#[derive(Default)]
struct Pieces {
    /// Nobody waits for it yet.
    ahead: bool,
    by_offset: BTreeMap<u64, Vec<u8>>,
    /// How much the host sends at a time, if that is not what it is asked for.
    stride: Option<u64>,
    size: Option<u64>,
    revision: Option<Revision>,
    reduced: bool,
}

impl Pieces {
    /// Where the first byte is that neither came nor is on its way: `asked` holds where each piece starts and ends.
    fn missing(&self, asked: &[(u64, u64)]) -> Option<u64> {
        let mut at = 0;
        loop {
            if self.size.is_some_and(|size| at >= size) {
                return None;
            }
            if self.by_offset.is_empty() {
                return asked.is_empty().then_some(at);
            }
            let here = self.by_offset.range(..=at).next_back();
            let here = here.map(|(from, data)| from + data.len() as u64);
            let coming = asked.iter().filter(|(from, _)| *from <= at);
            match here.max(coming.map(|(_, to)| *to).max()) {
                Some(next) if next > at => at = next,
                _ => return Some(at),
            }
        }
    }
}

impl Arrived {
    /// What came, for a download that begins again: the one that was stopped may still be about to end, and knows
    /// that it is no longer the one that runs by this not being its own.
    pub(crate) fn take(&self) -> Self {
        Self(Mutex::new(std::mem::take(&mut *lock(&self.0))))
    }

    fn add(&self, offset: u64, limit: u64, reply: &Value) -> Result<()> {
        let refused = |why: &str| Err(ClientError::HostError(why.into()));
        let Some(data) = b64::decode(reply["data"].as_str().unwrap_or_default()) else {
            return refused("bad attachment chunk");
        };
        let done = reply["done"].as_bool().unwrap_or(true);
        if data.is_empty() && !done {
            return refused("attachment read made no progress");
        }
        let mut pieces = lock(&self.0);
        let revision = revision(reply);
        // (A copy made anew can differ from the one the first pieces are of.)
        let size = reply["size"].as_u64().or(pieces.size);
        if pieces.revision.as_ref().is_some_and(|at| *at != revision)
            || pieces.size.is_some_and(|known| Some(known) != size)
        {
            return refused("the file keeps changing");
        }
        if pieces.by_offset.len() >= READ_MAX_PIECES {
            return refused("attachment too large");
        }
        if done {
            pieces.size = reply["nextOffset"]
                .as_u64()
                .or(Some(offset + data.len() as u64));
        } else {
            pieces.stride = Some(data.len() as u64).filter(|len| *len != limit);
            pieces.size = size;
        }
        pieces.reduced = reply["reduced"].as_bool().unwrap_or_default();
        pieces.revision = Some(revision);
        pieces.by_offset.insert(offset, data);
        Ok(())
    }

    fn is_empty(&self) -> bool {
        lock(&self.0).by_offset.is_empty()
    }

    pub(crate) fn set_ahead(&self, ahead: bool) {
        lock(&self.0).ahead = ahead;
    }

    pub(crate) fn is_ahead(&self) -> bool {
        lock(&self.0).ahead
    }

    fn clear(&self) {
        let mut pieces = lock(&self.0);
        *pieces = Pieces {
            ahead: pieces.ahead,
            ..Pieces::default()
        };
    }

    /// Once every piece is there.
    fn whole(&self) -> Option<HostFile> {
        let mut pieces = lock(&self.0);
        if pieces.missing(&[]).is_some() {
            return None;
        }
        let pieces = std::mem::take(&mut *pieces);
        let mut bytes: Vec<u8> = Vec::with_capacity(pieces.size.unwrap_or_default() as usize);
        for (from, data) in pieces.by_offset {
            let known = bytes.len().checked_sub(from as usize);
            bytes.extend(
                known
                    .and_then(|known| data.get(known..))
                    .unwrap_or_default(),
            );
        }
        Some(HostFile {
            bytes: bytes.into(),
            revision: pieces.revision.unwrap_or(Revision::Unsaid),
            reduced: pieces.reduced,
        })
    }

    pub(crate) fn revision(&self) -> Option<String> {
        match &lock(&self.0).revision {
            Some(Revision::At(revision)) => Some(revision.clone()),
            _ => None,
        }
    }

    /// A host that says no revision could have another file there by now.
    pub(crate) fn can_wait(&self) -> bool {
        self.revision().is_some()
    }

    pub(crate) fn fraction(&self) -> Option<f64> {
        let pieces = lock(&self.0);
        let size = pieces.size.filter(|size| *size > 0)?;
        let held: usize = pieces.by_offset.values().map(Vec::len).sum();
        Some((held as f64 / size as f64).min(1.0))
    }
}

/// The first piece alone, to learn how large the file is and how much the host sends at a time; then what is
/// missing, a few pieces at once.
pub(crate) async fn read_chunks<F, Fut>(have: &Arrived, call: F) -> Result<HostFile>
where
    F: Fn(u64, u64) -> Fut,
    Fut: std::future::Future<Output = Result<Value>>,
{
    let mut flying = futures::stream::FuturesUnordered::new();
    let mut asked = Vec::new();
    let mut window = READ_START;
    let (mut least, mut size) = (READ_PIECE_BYTES, READ_PIECE_BYTES);
    let (mut failures, mut restarts) = (0, 0);
    let mut trouble = None;
    loop {
        if let Some(file) = have.whole() {
            return Ok(file);
        }
        let (most, limit) = match have.is_ahead() {
            true => (1, READ_AHEAD_BYTES),
            false => (window, size),
        };
        while trouble.is_none() && flying.len() < most {
            let pieces = lock(&have.0);
            let Some(offset) = pieces.missing(&asked) else {
                break;
            };
            asked.push((offset, offset + pieces.stride.unwrap_or(limit)));
            drop(pieces);
            let (began, reply) = (tokio::time::Instant::now(), call(offset, limit));
            flying.push(async move { (offset, limit, reply.await, began.elapsed()) });
        }
        if let Some((offset, limit, reply, took)) = flying.next().await {
            asked.retain(|(from, _)| *from != offset);
            match reply.and_then(|reply| have.add(offset, limit, &reply)) {
                Ok(()) if took <= READ_QUICK => {
                    failures = 0;
                    if window < READ_WINDOW {
                        window += 1;
                    } else if limit == size && took <= READ_QUICK / 2 {
                        size = (size * 2).min(READ_ANSWER_BYTES);
                    }
                }
                Ok(()) => {
                    failures = 0;
                    (window, size) = (READ_START, least);
                }
                Err(err @ ClientError::HostUnavailable(_)) => trouble = Some(err),
                Err(err @ ClientError::HostError(_)) if !have.is_empty() => trouble = Some(err),
                Err(err) => return Err(err),
            }
            continue;
        }
        (window, size) = (READ_START, least);
        match trouble.take() {
            Some(err @ ClientError::HostUnavailable(_)) => {
                let Some(wait) = READ_RETRY_BACKOFF.get(failures) else {
                    return Err(err);
                };
                tokio::time::sleep(*wait).await;
                failures += 1;
            }
            Some(err) => {
                have.clear();
                (least, size) = (READ_ANSWER_BYTES, READ_ANSWER_BYTES);
                restarts += 1;
                if restarts > READ_RESTARTS {
                    return Err(err);
                }
            }
            None => {}
        }
    }
}

fn map_rpc(device_id: &str, method: &str, err: RpcError) -> ClientError {
    match err {
        RpcError::UnknownMethod(m) => ClientError::Unsupported(format!("{m} on {device_id}")),
        RpcError::BadParams(m) | RpcError::Failed(m) | RpcError::Capability(m) => {
            ClientError::HostError(format!("{method}: {m}"))
        }
        RpcError::Transport(m) => ClientError::HostUnavailable(format!("{device_id}: {m}")),
        RpcError::Closed => ClientError::HostUnavailable(format!("{device_id}: connection closed")),
    }
}

pub(crate) struct Relay {
    links: Arc<LinkCache>,
    watches: Mutex<HashMap<WatchKey, CancellationToken>>,
    limit_watches: Mutex<HashMap<String, CancellationToken>>,
    /// Bumped whenever presence says a device came back: wakes parked watches.
    alive: tokio::sync::watch::Sender<u64>,
    unsupported: Mutex<HashSet<String>>,
    /// Folders their host no longer has.
    gone: Mutex<HashSet<WatchKey>>,
    host_sessions: Mutex<HashMap<String, CancellationToken>>,
    inner: Weak<ClientInner>,
    pub(super) direct: OnceLock<DirectDevices>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WatchKey {
    pub device_id: String,
    pub cwd: String,
    pub branch: String,
}

impl WatchKey {
    pub(crate) fn of(chat: &zeron_proto::Chat) -> Option<Self> {
        let source = chat.source_context.as_ref()?;
        let branch = source.branch.trim();
        (!branch.is_empty() && !source.repo_root.is_empty()).then(|| Self {
            device_id: chat.device_id.clone(),
            cwd: source.repo_root.clone(),
            branch: branch.to_owned(),
        })
    }
}

impl Relay {
    pub(crate) async fn voice_transport(
        &self,
        device_id: &str,
    ) -> Result<Arc<zeron_voice_session::RpcTransport>> {
        let client = self
            .links
            .client(device_id)
            .await
            .map_err(|e| map_rpc(device_id, methods::VOICE_CAPABILITIES_V2, e))?;
        Ok(Arc::new(zeron_voice_session::RpcTransport {
            client,
            host: device_id.into(),
        }))
    }

    pub(crate) fn new(inner: &Arc<ClientInner>, edge: &str, bearer: Bearer) -> Self {
        let weak = Arc::downgrade(inner);
        let started = now_ms();
        let mut config = LinkCacheConfig::new(edge, Arc::new(bearer));
        // Someone is looking at the phone while it dials; a host known to be away is not dialed at all.
        config.cooldown_base = Duration::from_secs(2);
        config.cooldown_max = Duration::from_secs(10);
        config.liveness = Some(Arc::new(move |device_id: &str| {
            let Some(inner) = weak.upgrade() else {
                return PeerLiveness::Unknown;
            };
            let now = now_ms();
            match inner.workspace.presence().get(device_id) {
                Some(at) if now - at < crate::connectivity::PRESENCE_FRESH_MS => PeerLiveness::Live,
                seen => {
                    let registry_live = inner.live().is_some_and(|l| {
                        let posture = l.registry_posture();
                        posture.connected && posture.synced
                    });
                    let stale = seen.is_none_or(|at| now - at >= DARK_AFTER_MS);
                    if registry_live && stale && now - started >= LIVENESS_WARMUP_MS {
                        PeerLiveness::Dark
                    } else {
                        PeerLiveness::Unknown
                    }
                }
            }
        }));
        let prover = Arc::downgrade(inner);
        config.caller_proof = Some(Arc::new(move |target: &str, conn_id: &str, ts: i64| {
            let inner = prover.upgrade()?;
            inner.device_keys.proof(&inner.config.device_id, target, conn_id, ts)
        }));
        let links = {
            let _runtime = crate::runtime::handle().enter();
            LinkCache::new(config)
        };
        Self {
            links,
            watches: Mutex::new(HashMap::new()),
            limit_watches: Mutex::new(HashMap::new()),
            alive: tokio::sync::watch::Sender::new(0),
            unsupported: Mutex::new(HashSet::new()),
            gone: Mutex::new(HashSet::new()),
            host_sessions: Mutex::new(HashMap::new()),
            inner: Arc::downgrade(inner),
            direct: OnceLock::new(),
        }
    }

    pub(crate) fn release(&self) {
        self.stop_watches();
        self.links.close_all();
    }

    pub(crate) fn link_ups(&self) -> tokio::sync::watch::Receiver<u64> {
        self.links.link_ups()
    }

    /// Back from the background: the sockets of before may be dead without a word, and a picture sent now would wait on them.
    pub(crate) fn redial(&self) {
        self.links.close_all();
    }

    pub(crate) fn path_changed(&self) {
        self.links.check_all();
    }

    pub(crate) fn shutdown(&self) {
        self.links.disconnect_all();
        self.stop_watches();
    }

    pub(crate) fn peer_alive(&self, device_id: &str) {
        self.links.reset_cooldown(device_id);
        self.alive.send_modify(|beats| *beats = beats.wrapping_add(1));
    }

    /// Past the edge, once the two devices reach each other. The first call has them try, so a file that starts
    /// on the relay moves over.
    async fn call_direct(
        &self,
        device_id: &str,
        method: &str,
        params: &Value,
    ) -> Option<std::result::Result<Value, RpcError>> {
        let direct = match self.direct.get() {
            Some(direct) => direct,
            None => {
                let peers = self.inner.upgrade()?.live()?.direct()?.clone();
                self.direct.get_or_init(|| DirectDevices::new(Arc::new(peers)))
            }
        };
        direct.call(device_id, method, params).await
    }

    pub(crate) async fn call(&self, device_id: &str, method: &str, params: Value) -> Result<Value> {
        let asked = tokio::time::Instant::now();
        if matches!(
            method,
            methods::READ_ATTACHMENT_CHUNK
                | methods::READ_WORKSPACE_FILE
                | methods::READ_WORKSPACE_IMAGE
        ) && let Some(answer) = self.call_direct(device_id, method, &params).await
        {
            return answer.map_err(|e| map_rpc(device_id, method, e));
        }
        let timeout = left_for_the_relay(deadline(method), asked);
        for attempt in 0..2 {
            let client = self
                .links
                .client(device_id)
                .await
                .map_err(|e| map_rpc(device_id, method, e))?;
            match tokio::time::timeout(timeout, client.call(method, params.clone())).await {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(err @ (RpcError::Closed | RpcError::Transport(_)))) => {
                    self.links.invalidate(device_id);
                    if attempt == 1 {
                        return Err(map_rpc(device_id, method, err));
                    }
                }
                Ok(Err(err)) => return Err(map_rpc(device_id, method, err)),
                Err(_) => {
                    self.links.invalidate(device_id);
                    return Err(ClientError::HostUnavailable(format!(
                        "{method} on {device_id} timed out"
                    )));
                }
            }
        }
        unreachable!("the second attempt always returns")
    }

    pub(crate) async fn first(
        &self,
        device_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        let first = async {
            let client = self.links.client(device_id).await?;
            let mut stream = client.subscribe_checked(method, params).await?;
            stream.recv().await.ok_or(RpcError::Closed)
        };
        match tokio::time::timeout(deadline(method), first).await {
            Ok(result) => result.map_err(|e| map_rpc(device_id, method, e)),
            Err(_) => Err(ClientError::HostUnavailable(format!(
                "{method} on {device_id} timed out"
            ))),
        }
    }

    /// Open a host stream (terminal output, a subagent's transcript). The
    /// subscription cancels host-side when dropped; a stale cached link is
    /// dropped so the caller's retry dials fresh.
    pub(crate) async fn subscribe(
        &self,
        device_id: &str,
        method: &str,
        params: Value,
    ) -> Result<zeron_rpc::RpcSubscription> {
        let client = self
            .links
            .client(device_id)
            .await
            .map_err(|e| map_rpc(device_id, method, e))?;
        match tokio::time::timeout(CALL_TIMEOUT, client.subscribe_checked(method, params)).await {
            Ok(Ok(subscription)) => Ok(subscription),
            Ok(Err(err)) => {
                if matches!(err, RpcError::Closed | RpcError::Transport(_)) {
                    self.links.invalidate(device_id);
                }
                Err(map_rpc(device_id, method, err))
            }
            Err(_) => {
                self.links.invalidate(device_id);
                Err(ClientError::HostUnavailable(format!(
                    "{method} on {device_id} timed out"
                )))
            }
        }
    }

    pub(crate) async fn upload(
        &self,
        device_id: &str,
        upload_id: &str,
        file_name: &str,
        data: &[u8],
        landed: &Landed,
        direct: Option<Arc<dyn zeron_term_link::remote::Direct>>,
        progress: Option<ProgressFn>,
    ) -> Result<String> {
        let direct = DirectUpload::new(direct, device_id);
        let call = |method: &'static str, params: Value| {
            let direct = &direct;
            async move {
                match direct.call(method, &params).await {
                    Some(reply) => reply,
                    None => self.call(device_id, method, params).await,
                }
            }
        };
        let slices: Vec<&[u8]> = if data.is_empty() {
            vec![&[][..]]
        } else {
            data.chunks(UPLOAD_SLICE_BYTES).collect()
        };
        let total = slices.len();
        let report = |done: usize| {
            if let Some(progress) = &progress {
                progress((done as f64 / total as f64).min(0.99));
            }
        };
        let path = send_whole(
            total,
            landed,
            |seq| {
                let params = json!({ "uploadId": upload_id, "seq": seq, "data": b64::encode(slices[seq]) });
                call(methods::UPLOAD_CHUNK, params)
            },
            || {
                call(
                    methods::UPLOAD_COMMIT,
                    json!({
                        "uploadId": upload_id,
                        "fileName": file_name,
                        "chunks": total,
                        "bytes": data.len(),
                    }),
                )
            },
            report,
            now_ms,
        )
        .await?;
        if let Some(progress) = &progress {
            progress(1.0);
        }
        Ok(path)
    }

    pub(crate) async fn read_attachment(
        &self,
        inner: &ClientInner,
        device_id: &str,
        path: &str,
        fit: Option<[u32; 2]>,
        have: &Arrived,
    ) -> Result<HostFile> {
        let mut file = read_chunks(have, |offset, limit| async move {
            may_ask(inner, have).await;
            self.read_piece(device_id, path, offset, limit, fit).await
        })
        .await?;
        if named_by_content(path, &file.bytes) {
            file.revision = Revision::Final;
        }
        Ok(file)
    }

    async fn read_piece(
        &self,
        device_id: &str,
        path: &str,
        offset: u64,
        limit: u64,
        fit: Option<[u32; 2]>,
    ) -> Result<Value> {
        self.call(
            device_id,
            methods::READ_ATTACHMENT_CHUNK,
            json!({ "path": path, "offset": offset, "limit": limit, "fit": fit }),
        )
        .await
    }

    /// Asks for what follows any file's last byte: nothing, and the revision it has now.
    pub(crate) async fn attachment_revision(
        &self,
        device_id: &str,
        path: &str,
    ) -> Result<Revision> {
        let reply = self
            .read_piece(device_id, path, u64::MAX, READ_PIECE_BYTES, None)
            .await?;
        Ok(revision(&reply))
    }

    pub(crate) fn clear_unsupported(&self) {
        lock(&self.unsupported).clear();
    }

    /// Folders said to be gone that may be back: the next reconcile watches them anew.
    pub(crate) fn watch_again(&self, back: impl Fn(&WatchKey) -> bool) {
        let mut watches = lock(&self.watches);
        lock(&self.gone).retain(|key| {
            let back = back(key);
            if back && let Some(ended) = watches.remove(key) {
                ended.cancel();
            }
            !back
        });
    }

    pub(crate) fn reconcile_watches(&self, inner: &Arc<ClientInner>, targets: HashSet<WatchKey>) {
        let unsupported = lock(&self.unsupported).clone();
        let mut watches = lock(&self.watches);
        let mut gone = lock(&self.gone);
        gone.retain(|key| targets.contains(key));
        let ended = |key: &WatchKey| unsupported.contains(&key.device_id) || gone.contains(key);
        watches.retain(|key, token| {
            let keep = targets.contains(key) && !ended(key);
            if !keep {
                token.cancel();
            }
            keep
        });
        for key in targets {
            if watches.contains_key(&key) || ended(&key) {
                continue;
            }
            let token = CancellationToken::new();
            watches.insert(key.clone(), token.clone());
            spawn_watch(Arc::downgrade(inner), key, token);
        }
    }

    pub(crate) fn reconcile_limit_watches(
        &self,
        inner: &Arc<ClientInner>,
        devices: HashSet<String>,
    ) {
        let mut watches = lock(&self.limit_watches);
        watches.retain(|device, token| {
            let keep = devices.contains(device);
            if !keep {
                token.cancel();
            }
            keep
        });
        for device in devices {
            if watches.contains_key(&device) {
                continue;
            }
            let token = CancellationToken::new();
            watches.insert(device.clone(), token.clone());
            let weak = Arc::downgrade(inner);
            let id = device.clone();
            self.follow(
                inner,
                device,
                methods::WATCH_LIMIT_RESUMES,
                json!({}),
                token,
                move |item| {
                    let Ok(limits) = serde_json::from_value::<LimitResumes>(item) else {
                        return true;
                    };
                    let Some(inner) = weak.upgrade() else {
                        return false;
                    };
                    inner.limits_changed(&id, limits);
                    true
                },
                |err| matches!(err, RpcError::UnknownMethod(_)),
            );
        }
    }

    pub(crate) fn stop_watches(&self) {
        for (_, token) in lock(&self.watches).drain() {
            token.cancel();
        }
        for (_, token) in lock(&self.limit_watches).drain() {
            token.cancel();
        }
        for (_, token) in lock(&self.host_sessions).drain() {
            token.cancel();
        }
    }

    /// Each execution host's own sessions (the background work rows name,
    /// which never reaches the registry).
    pub(crate) fn reconcile_hosts(&self, inner: &Arc<ClientInner>, devices: HashSet<String>) {
        let mut watches = lock(&self.host_sessions);
        watches.retain(|device, token| {
            let keep = devices.contains(device);
            if !keep {
                token.cancel();
            }
            keep
        });
        for device in devices {
            if watches.contains_key(&device) {
                continue;
            }
            let token = CancellationToken::new();
            watches.insert(device.clone(), token.clone());
            let weak = Arc::downgrade(inner);
            crate::runtime::shared().spawn(async move {
                watch_host(weak.clone(), &device, token).await;
                crate::crash::dialing(&device, false);
                forget_host_sessions(&weak, &device);
            });
        }
    }
}

/// A host's session list, kept up from what changed in it. An older host sends all of it each time.
#[derive(Default)]
struct HostSessions(std::collections::BTreeMap<String, Session>);

impl HostSessions {
    fn hear(&mut self, item: Value) -> Vec<Session> {
        let rows = match item {
            Value::Array(rows) => {
                self.0.clear();
                rows
            }
            Value::Object(mut frame) => {
                for gone in frame.get("removed").and_then(Value::as_array).into_iter().flatten() {
                    self.0.remove(gone.as_str().unwrap_or_default());
                }
                match frame.remove("changed") {
                    Some(Value::Array(rows)) => rows,
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        for session in rows.into_iter().filter_map(|row| serde_json::from_value::<Session>(row).ok()) {
            self.0.insert(session.chat_id.clone(), session);
        }
        self.0.values().cloned().collect()
    }
}

fn forget_host_sessions(weak: &Weak<ClientInner>, device_id: &str) {
    if let Some(inner) = weak.upgrade()
        && inner.workspace.drop_host_sessions(device_id)
    {
        inner.recompute_workspace();
    }
}

async fn watch_host(weak: Weak<ClientInner>, device_id: &str, cancel: CancellationToken) {
    let mut backoff = Duration::from_millis(500);
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let Some(inner) = weak.upgrade() else { return };
        let Some(live) = inner.live() else { return };
        let links = live.relay.links.clone();
        // Subscribed before reading presence, so a beat in between still wakes us.
        let mut alive = live.relay.alive.subscribe();
        let fresh = inner.presence_fresh(device_id);
        drop(inner);
        crate::crash::dialing(device_id, fresh);
        if !fresh {
            // An offline host is not dialed: parked, with no traffic, until it beats.
            forget_host_sessions(&weak, device_id);
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = alive.changed() => backoff = Duration::from_millis(500),
            }
            continue;
        }
        let result = async {
            let client = links.client(device_id).await?;
            if let Ok(value) = client.call(methods::GET_SIDEBAR_SETTINGS, json!({})).await
                && let Ok(settings) = serde_json::from_value::<SidebarSettings>(value)
                && let Some(inner) = weak.upgrade()
            {
                inner
                    .workspace
                    .put_settle_days(device_id, settings.settle_after_days);
            }
            let privacy = client.call(methods::GET_PRIVACY_SETTINGS, json!({})).await;
            if let Err(RpcError::UnknownMethod(_)) = privacy {
                crate::crash::dialing(device_id, false);
            }
            if let Ok(value) = privacy
                && let Some(inner) = weak.upgrade()
            {
                let on = value.get("errorReports").and_then(Value::as_bool) != Some(false);
                crate::crash::learn_host(&inner.config.data_dir, device_id, on);
            }
            client
                .subscribe_checked(methods::WATCH_SESSIONS, json!({ "changes": true }))
                .await
        };
        let subscription = tokio::select! {
            _ = cancel.cancelled() => return,
            result = result => result,
        };
        let mut heard = HostSessions::default();
        match subscription {
            Ok(mut items) => loop {
                let item = tokio::select! {
                    _ = cancel.cancelled() => return,
                    item = items.recv() => item,
                };
                let Some(item) = item else { break };
                let Some(inner) = weak.upgrade() else { return };
                backoff = Duration::from_millis(500);
                if inner.workspace.put_host_sessions(device_id, heard.hear(item)) {
                    inner.recompute_workspace();
                    for core in inner.cores() {
                        if core.view_attached() {
                            core.hear_host_session(&inner);
                        }
                    }
                }
            },
            Err(RpcError::UnknownMethod(_) | RpcError::Failed(_)) => return,
            Err(RpcError::Closed | RpcError::Transport(_)) => links.invalidate(device_id),
            Err(_) => {}
        }
        forget_host_sessions(&weak, device_id);
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(5));
    }
}

const WATCH_RETRY_MAX: Duration = Duration::from_secs(120);

fn next_watch_retry(wait: Duration) -> Duration {
    (wait * 2).min(WATCH_RETRY_MAX)
}

fn spawn_watch(weak: Weak<ClientInner>, key: WatchKey, cancel: CancellationToken) {
    let Some(inner) = weak.upgrade() else { return };
    let Some(live) = inner.live() else { return };
    let links = live.relay.links.clone();
    let params = json!({ "cwd": key.cwd, "branch": key.branch });
    let (refused, watched) = (weak.clone(), key.clone());
    let alive = live.relay.alive.subscribe();
    let fresh = {
        let weak = weak.clone();
        let device_id = key.device_id.clone();
        move || weak.upgrade().is_some_and(|inner| inner.presence_fresh(&device_id))
    };
    follow(
        links,
        alive,
        fresh,
        key.device_id.clone(),
        methods::WATCH_CHECKOUT_CHANGE_REQUEST,
        params,
        cancel,
        move |item| {
            let Ok(status) = serde_json::from_value::<CheckoutChangeRequestStatus>(item) else {
                return true;
            };
            if status.device_id != key.device_id || status.cwd != key.cwd {
                return true;
            }
            let Some(inner) = weak.upgrade() else {
                return false;
            };
            inner.workspace.put_change_request(status);
            inner.recompute_workspace();
            true
        },
        move |err| {
            let Some(inner) = refused.upgrade() else { return true };
            let Some(live) = inner.live() else { return true };
            match err {
                RpcError::UnknownMethod(_) => {
                    lock(&live.relay.unsupported).insert(watched.device_id.clone());
                }
                RpcError::Failed(why)
                    if why.contains("not a known checkout")
                        && !inner.folders_at_work().contains(&watched) =>
                {
                    lock(&live.relay.gone).insert(watched.clone());
                }
                _ => return false,
            }
            true
        },
    );
}

impl Relay {
    /// [`follow`] a stream of `device_id`'s, parked while its presence is stale.
    pub(crate) fn follow(
        &self,
        inner: &Arc<ClientInner>,
        device_id: String,
        method: &'static str,
        params: Value,
        cancel: CancellationToken,
        on_item: impl FnMut(Value) -> bool + Send + 'static,
        ends: impl Fn(&RpcError) -> bool + Send + 'static,
    ) {
        let fresh = {
            let weak = Arc::downgrade(inner);
            let device_id = device_id.clone();
            move || weak.upgrade().is_some_and(|inner| inner.presence_fresh(&device_id))
        };
        follow(
            self.links.clone(),
            self.alive.subscribe(),
            fresh,
            device_id,
            method,
            params,
            cancel,
            on_item,
            ends,
        );
    }
}

/// A host stream for as long as `cancel` allows. While `fresh` says the host's
/// presence is stale it parks, with no traffic, until a beat (`alive`) says
/// it is back; a host that beats but doesn't answer is retried 0.5s to 2min.
fn follow(
    links: Arc<LinkCache>,
    mut alive: tokio::sync::watch::Receiver<u64>,
    fresh: impl Fn() -> bool + Send + 'static,
    device_id: String,
    method: &'static str,
    params: Value,
    cancel: CancellationToken,
    mut on_item: impl FnMut(Value) -> bool + Send + 'static,
    ends: impl Fn(&RpcError) -> bool + Send + 'static,
) {
    crate::runtime::shared().spawn(async move {
        let mut backoff = WATCH_RETRY_MIN;
        loop {
            if cancel.is_cancelled() {
                return;
            }
            // Marked seen before reading presence, so a beat in between still wakes us.
            alive.borrow_and_update();
            if !fresh() {
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = alive.changed() => backoff = WATCH_RETRY_MIN,
                }
                continue;
            }
            let subscription = tokio::select! {
                _ = cancel.cancelled() => return,
                result = async {
                    let client = links.client(&device_id).await?;
                    client.subscribe_checked(method, params.clone()).await
                } => result,
            };
            match subscription {
                Ok(mut stream) => loop {
                    let item = tokio::select! {
                        _ = cancel.cancelled() => return,
                        item = stream.recv() => item,
                    };
                    let Some(item) = item else { break };
                    backoff = WATCH_RETRY_MIN;
                    if !on_item(item) {
                        return;
                    }
                },
                Err(RpcError::Closed | RpcError::Transport(_)) => links.invalidate(&device_id),
                Err(err) if ends(&err) => return,
                Err(_) => {}
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(backoff) => {}
                _ = alive.changed() => backoff = WATCH_RETRY_MIN / 2,
            }
            backoff = next_watch_retry(backoff);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::cell::{Cell, RefCell};

    #[tokio::test]
    async fn on_a_link_that_carries_one_slice_at_a_time_each_still_lands_once() {
        let (in_flight, landed_at) = (Cell::new(0), RefCell::new(Vec::new()));
        let landed = RefCell::new(Vec::new());
        let send = |seq: usize| {
            let (in_flight, landed_at) = (&in_flight, &landed_at);
            async move {
                in_flight.set(in_flight.get() + 1);
                let first = in_flight.get() == 1;
                tokio::task::yield_now().await;
                in_flight.set(in_flight.get() - 1);
                if first {
                    landed_at.borrow_mut().push(seq);
                    Ok(Value::Null)
                } else {
                    Err(ClientError::HostUnavailable("timed out".into()))
                }
            }
        };
        send_slices(
            7,
            &Landed::default(),
            send,
            |done| landed.borrow_mut().push(done),
            now_ms,
        )
        .await
        .unwrap();
        landed_at.borrow_mut().sort_unstable();
        assert_eq!(*landed_at.borrow(), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(*landed.borrow(), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[tokio::test(start_paused = true)]
    async fn more_slices_go_at_once_only_while_they_are_answered_quickly() {
        for (answer, most) in [(50, UPLOAD_PARALLEL), (3_000, UPLOAD_START), (10_000, UPLOAD_START)] {
            let (in_flight, peak, last) = (Cell::new(0), Cell::new(0), Cell::new(0));
            let send = |_| {
                let (in_flight, peak, last) = (&in_flight, &peak, &last);
                async move {
                    in_flight.set(in_flight.get() + 1);
                    peak.set(peak.get().max(in_flight.get()));
                    last.set(in_flight.get());
                    tokio::time::sleep(Duration::from_millis(answer)).await;
                    in_flight.set(in_flight.get() - 1);
                    Ok(Value::Null)
                }
            };
            send_slices(40, &Landed::default(), send, |_| {}, || 1).await.unwrap();
            assert_eq!(peak.get(), most, "answered in {answer} ms");
            assert_eq!(last.get() == 1, answer == 10_000, "a crawling link carries one");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slice_that_never_crosses_fails_the_upload_and_a_refusal_fails_it_at_once() {
        let tries = Cell::new(0);
        let gone = |_| {
            tries.set(tries.get() + 1);
            async { Err(ClientError::HostUnavailable("timed out".into())) }
        };
        let have = Landed::default();
        assert!(send_slices(1, &have, gone, |_| {}, now_ms).await.is_err());
        assert_eq!(tries.get(), 1 + UPLOAD_SLICE_TRIES as usize);
        tries.set(0);
        let refused = |_| {
            tries.set(tries.get() + 1);
            async { Err(ClientError::HostError("too large".into())) }
        };
        assert!(send_slices(4, &have, refused, |_| {}, now_ms).await.is_err());
        assert_eq!(tries.get(), UPLOAD_START);
    }

    #[tokio::test(start_paused = true)]
    async fn an_upload_tried_again_sends_only_what_the_host_lacks() {
        let have = Landed::default();
        let (sent, link_up) = (RefCell::new(Vec::new()), Cell::new(false));
        let send = |seq: usize| {
            sent.borrow_mut().push(seq);
            let lands = link_up.get() || seq < 3;
            async move {
                if lands {
                    Ok(Value::Null)
                } else {
                    Err(ClientError::HostUnavailable("timed out".into()))
                }
            }
        };
        assert!(send_slices(6, &have, send, |_| {}, now_ms).await.is_err());
        sent.borrow_mut().clear();
        link_up.set(true);
        let landed = RefCell::new(Vec::new());
        send_slices(6, &have, send, |done| landed.borrow_mut().push(done), now_ms)
            .await
            .unwrap();
        assert_eq!(*sent.borrow(), [3, 4, 5]);
        assert_eq!(*landed.borrow(), [3, 4, 5, 6], "its progress goes on from there");
    }

    /// A host's staging: swept whole when a slice comes 10 minutes after the last. An older one commits what is left.
    struct Staging {
        now: Cell<i64>,
        last: Cell<i64>,
        slices: RefCell<std::collections::BTreeSet<usize>>,
        sent: RefCell<Vec<usize>>,
        checks: bool,
    }

    impl Staging {
        fn new(checks: bool) -> Self {
            Self {
                now: Cell::new(1_000_000_000),
                last: Cell::new(0),
                slices: RefCell::default(),
                sent: RefCell::default(),
                checks,
            }
        }

        fn wait_minutes(&self, minutes: i64) {
            self.now.set(self.now.get() + minutes * 60_000);
        }

        fn append(&self, seq: usize) {
            if self.now.get() - self.last.get() > 10 * 60_000 {
                self.slices.borrow_mut().clear();
            }
            self.last.set(self.now.get());
            self.slices.borrow_mut().insert(seq);
            self.sent.borrow_mut().push(seq);
        }

        fn commit(&self, total: usize) -> Value {
            let slices = self.slices.borrow();
            let missing: Vec<usize> = (0..total).filter(|seq| !slices.contains(seq)).collect();
            if self.checks && !missing.is_empty() {
                return json!({ "missing": missing });
            }
            json!({ "path": format!("{} of {total}", slices.len()) })
        }
    }

    async fn upload_to(host: &Staging, have: &Landed, up_to: usize) -> Result<String> {
        send_whole(
            4,
            have,
            |seq| {
                let lands = seq < up_to;
                if lands {
                    host.append(seq);
                }
                async move {
                    if lands {
                        Ok(Value::Null)
                    } else {
                        Err(ClientError::HostUnavailable("timed out".into()))
                    }
                }
            },
            || async { Ok(host.commit(4)) },
            |_| {},
            || host.now.get(),
        )
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn slices_an_older_host_may_have_dropped_are_sent_again() {
        let (host, have) = (Staging::new(false), Landed::default());
        assert!(upload_to(&host, &have, 3).await.is_err());
        host.wait_minutes(11);
        host.sent.borrow_mut().clear();
        assert_eq!(upload_to(&host, &have, 4).await.unwrap(), "4 of 4");
        assert_eq!(*host.sent.borrow(), [0, 1, 2, 3]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_asleep_between_two_slices_sends_the_first_ones_again() {
        let (host, have) = (Staging::new(false), Landed::default());
        let slept = Cell::new(false);
        let path = send_whole(
            6,
            &have,
            |seq| {
                if seq == 5 && !slept.replace(true) {
                    host.wait_minutes(11);
                }
                host.append(seq);
                async { Ok(Value::Null) }
            },
            || async { Ok(host.commit(6)) },
            |_| {},
            || host.now.get(),
        )
        .await
        .unwrap();
        assert_eq!(path, "6 of 6");
    }

    #[tokio::test(start_paused = true)]
    async fn slices_the_host_names_as_missing_go_again_alone() {
        let (host, have) = (Staging::new(true), Landed::default());
        assert!(upload_to(&host, &have, 3).await.is_err());
        host.slices.borrow_mut().remove(&1);
        host.sent.borrow_mut().clear();
        assert_eq!(upload_to(&host, &have, 4).await.unwrap(), "4 of 4");
        assert_eq!(*host.sent.borrow(), [3, 1]);
    }

    fn page(len: u32) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn serve(page: &[u8], offset: u64, size: usize) -> Result<Value> {
        let start = (offset as usize).min(page.len());
        let end = (start + size).min(page.len());
        Ok(json!({ "data": b64::encode(&page[start..end]), "nextOffset": end, "done": end == page.len() }))
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_chunk_resumes_at_its_offset() {
        let page = page(300);
        let drops = Cell::new(3);
        let retried = Cell::new(0);
        let read = read_chunks(&Arrived::default(), |offset, _| {
            let reply = if offset == 100 && drops.get() > 0 {
                drops.set(drops.get() - 1);
                Err(ClientError::HostUnavailable("timed out".into()))
            } else {
                serve(&page, offset, 100)
            };
            if offset == 100 {
                retried.set(retried.get() + 1);
            }
            std::future::ready(reply)
        })
        .await;
        assert_eq!(*read.unwrap().bytes, page);
        assert_eq!(retried.get(), 4);

        let calls = Cell::new(0);
        let read = read_chunks(&Arrived::default(), |_, _| {
            calls.set(calls.get() + 1);
            std::future::ready(Err(ClientError::HostUnavailable("asleep".into())))
        })
        .await;
        assert!(matches!(read, Err(ClientError::HostUnavailable(_))));
        assert_eq!(calls.get(), 1 + READ_RETRY_BACKOFF.len());
    }

    #[tokio::test(start_paused = true)]
    async fn chunks_after_the_first_are_asked_a_window_at_a_time() {
        let page = page(1000);
        // (While nobody waits for the file, one at a time.)
        for (ahead, window, longest) in [(false, READ_WINDOW, 2), (true, 1, 5)] {
            let have = Arrived::default();
            have.set_ahead(ahead);
            let in_flight = Cell::new(0);
            let most = Cell::new(0);
            let started = tokio::time::Instant::now();
            let read = read_chunks(&have, |offset, _| {
                let (page, in_flight, most) = (&page, &in_flight, &most);
                async move {
                    in_flight.set(in_flight.get() + 1);
                    most.set(most.get().max(in_flight.get()));
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    in_flight.set(in_flight.get() - 1);
                    serve(page, offset, 100)
                }
            })
            .await;
            assert_eq!(*read.unwrap().bytes, page);
            assert_eq!(most.get(), window);
            assert!(started.elapsed() <= Duration::from_secs(longest));
        }

        // Far away each round costs time: larger ones as long as they come quickly.
        let large = self::page(3_000_000);
        let started = tokio::time::Instant::now();
        let read = read_chunks(&Arrived::default(), |offset, limit| {
            let reply = serve(&large, offset, limit as usize);
            async move {
                tokio::time::sleep(Duration::from_millis(250)).await;
                reply
            }
        })
        .await;
        assert_eq!(*read.unwrap().bytes, large);
        assert!(started.elapsed() <= Duration::from_secs(2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_reader_that_gave_up_leaves_what_came_to_the_next() {
        let page = page(1000);
        let gone = Cell::new(false);
        let asked = RefCell::new(Vec::new());
        let (page, gone, asked) = (&page, &gone, &asked);
        let call = |offset, _| {
            let reply = if gone.get() && offset >= 300 {
                Err(ClientError::HostUnavailable("asleep".into()))
            } else {
                asked.borrow_mut().push(offset);
                serve(page, offset, 100).map(|mut reply| {
                    reply["size"] = json!(page.len());
                    reply["revision"] = json!("1");
                    reply
                })
            };
            std::future::ready(reply)
        };
        let have = Arrived::default();
        gone.set(true);
        assert!(read_chunks(&have, call).await.is_err());
        assert!(have.can_wait());
        gone.set(false);
        assert_eq!(*read_chunks(&have, call).await.unwrap().bytes, *page);
        asked.borrow_mut().sort();
        assert_eq!(
            *asked.borrow(),
            (0..10).map(|k| k * 100).collect::<Vec<u64>>()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_that_changes_is_read_from_its_start() {
        let (old, new) = (page(1000), page(900));
        let calls = Cell::new(0);
        let read = read_chunks(&Arrived::default(), |offset, _| {
            calls.set(calls.get() + 1);
            let now = if calls.get() < 5 { &old } else { &new };
            let reply = serve(now, offset, 100).map(|mut reply| {
                reply["revision"] = json!(now.len().to_string());
                reply
            });
            std::future::ready(reply)
        })
        .await
        .unwrap();
        assert_eq!(*read.bytes, new);
        assert_eq!(read.revision, Revision::At("900".into()));

        // Written anew before every answer, it is whole only in one.
        let read = read_chunks(&Arrived::default(), |offset, limit| {
            calls.set(calls.get() + 1);
            let now = page(300_000 + calls.get());
            let reply = serve(&now, offset, limit as usize).map(|mut reply| {
                reply["revision"] = json!(calls.get().to_string());
                reply
            });
            std::future::ready(reply)
        })
        .await
        .unwrap();
        assert_eq!(*read.bytes, page(300_000 + calls.get()));
    }

    #[tokio::test(start_paused = true)]
    async fn uneven_chunks_still_join_in_order() {
        let page = page(1000);
        let read = read_chunks(&Arrived::default(), |offset, _| {
            std::future::ready(serve(&page, offset, 60 + (offset as usize % 7) * 10))
        })
        .await;
        assert_eq!(*read.unwrap().bytes, page);
    }
}

#[cfg(test)]
mod watch_retry_tests {
    use super::*;

    #[test]
    fn a_host_thats_away_is_retried_ever_more_slowly() {
        let mut wait = Duration::from_millis(500);
        let mut waits = Vec::new();
        for _ in 0..10 {
            wait = next_watch_retry(wait);
            waits.push(wait);
        }
        assert_eq!(waits[0], Duration::from_secs(1));
        assert_eq!(*waits.last().unwrap(), WATCH_RETRY_MAX);
        assert!(waits.windows(2).all(|pair| pair[0] <= pair[1]));
    }
}
