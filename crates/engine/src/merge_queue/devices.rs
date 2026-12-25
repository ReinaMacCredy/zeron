//! Where a check runs. A check the person allowed on other devices goes to the
//! free one with the most memory; one with a full-screen game is left alone.
//! What keeps a check from running is never a red check: it waits, and says why.

use std::io::Write as _;

use futures::future::BoxFuture;
use tokio::sync::{Notify, OwnedSemaphorePermit};
use zeron_proto::Device;
use zeron_proto::capabilities::{DEVICE_WORK_OFF_V1, DEVICE_WORK_V1};
use zeron_rpc::{RpcError, methods};

use super::*;
use crate::commands::UNKNOWN_COMMAND;
use crate::device_stats::{self, FullScreen};

/// One of this engine's own calls, answered here or by the device its
/// `targetDeviceId` names.
pub type Call =
    Arc<dyn Fn(&'static str, Value) -> BoxFuture<'static, Result<Value, RpcError>> + Send + Sync>;
/// Wakes the chat that runs the queue while its checks go on.
pub type Tell = Arc<dyn Fn(String) + Send + Sync>;

const ANSWER: Duration = Duration::from_secs(60);
/// A command nobody heard start may still be on its way for this long.
const IN_FLIGHT_MS: i64 = 60_000;
const READ_EVERY: Duration = Duration::from_secs(1);
/// sysexits: unavailable, and try again later. The command says it could not run.
const NOT_NOW: [i32; 2] = [69, 75];

/// How long the queue waits for what. A test shortens it.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Between two looks for a game while a check runs.
    pub look: Duration,
    /// The first pause before trying again; it grows.
    pub again: Duration,
    /// How long a device may be out of reach before its check counts as not run.
    pub lost: Duration,
    /// How long a check waits before the managing chat is woken about it.
    pub nobody: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(10),
            again: Duration::from_secs(5),
            lost: Duration::from_secs(2 * 60),
            nobody: Duration::from_secs(30 * 60),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub id: String,
    pub name: String,
}

/// A command of this queue on another device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Remote {
    /// Names it there before its id is known, so a lost answer loses no command.
    token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    folder: String,
    /// The project's setup in a new folder, ahead of the check itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    setup: bool,
    at: i64,
}

/// A command that may still run on a device after the queue let go of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stray {
    device: Place,
    command: Remote,
}

impl Stray {
    pub(super) fn new(device: Place, command: Remote) -> Self {
        Self { device, command }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Why {
    Game,
    App,
    Heavy,
    Off,
    Offline,
    Failed,
}

/// Why a device does not run the check now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Held {
    #[serde(flatten)]
    device: Place,
    is: Why,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

impl Held {
    fn words(&self) -> String {
        match (self.is, self.detail.as_deref()) {
            (Why::Game, _) => "a game is running".into(),
            (Why::App, _) => "a full-screen app is running".into(),
            (Why::Heavy, _) => "another heavy check is running there".into(),
            (Why::Off, _) => "it takes no work from other devices".into(),
            (Why::Offline, _) => "it is offline".into(),
            (Why::Failed, detail) => {
                format!(
                    "the check could not run there ({})",
                    detail.unwrap_or("no reason given")
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Wait {
    pub(super) since: i64,
    /// The managing chat was woken about it.
    #[serde(default)]
    told: bool,
    #[serde(default)]
    pub(super) devices: Vec<Held>,
    /// What the last try that did not count printed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) log: Option<String>,
}

impl Wait {
    fn new() -> Self {
        Self {
            since: now_ms(),
            told: false,
            devices: Vec::new(),
            log: None,
        }
    }

    pub(super) fn words(&self) -> String {
        match self.devices.as_slice() {
            [one] => format!("Waiting for {}: {}", one.device.name, one.words()),
            many => format!(
                "Waiting for a device. {}",
                many.iter()
                    .map(|held| format!("{}: {}", held.device.name, held.words()))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        }
    }
}

/// What a check runs for: the batch, the batch once more after a red, or the target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Step {
    #[default]
    First,
    Again,
    Target,
}

pub(super) struct Job<'a> {
    pub(super) space: &'a str,
    /// The run's `started_at`: a later run is not this job's to touch.
    pub(super) run: i64,
    pub(super) commands: &'a Commands,
    pub(super) setup: Option<&'a str>,
    pub(super) tell: &'a Tell,
}

/// The right to run on a device, and to be its one heavy check.
struct Seat {
    place: Place,
    away: bool,
    _heavy: Option<Slot>,
}

struct Slot {
    permit: Option<OwnedSemaphorePermit>,
    freed: Arc<Notify>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.permit.take();
        self.freed.notify_waiters();
    }
}

struct Rest {
    until: tokio::time::Instant,
    times: u32,
    held: Held,
}

enum Miss {
    Stopped,
    Held(Held),
}

impl From<Held> for Miss {
    fn from(held: Held) -> Self {
        Self::Held(held)
    }
}

type Ended = (Option<i32>, u64);

fn covered(screen: Option<FullScreen>) -> Option<Why> {
    match screen? {
        FullScreen::None => None,
        FullScreen::App => Some(Why::App),
        FullScreen::Game => Some(Why::Game),
    }
}

fn unknown_command(error: &RpcError) -> bool {
    matches!(error, RpcError::Failed(said) if said.starts_with(UNKNOWN_COMMAND))
}

/// The first sentence of an error: the rest tells an agent what to do instead.
fn said(error: impl std::fmt::Display) -> String {
    let text = error.to_string();
    let text = text.strip_prefix("transport: ").unwrap_or(&text);
    let first = text.split(". ").next().unwrap_or_default();
    first.trim_end_matches('.').to_owned()
}

impl MergeQueue {
    /// How this engine reaches its other devices, once it can.
    pub(crate) fn connect(&self, call: Call) {
        *lock(&self.inner.call) = Some(call);
    }

    /// The call holds the engine, which holds this queue: kept past its shutdown, it is never freed.
    pub(crate) fn disconnect(&self) {
        lock(&self.inner.call).take();
    }

    pub fn set_pace(&self, pace: Pace) {
        *lock(&self.inner.pace) = pace;
    }

    fn pace(&self) -> Pace {
        *lock(&self.inner.pace)
    }

    fn device(&self, id: &str) -> Option<Device> {
        self.inner
            .devices
            .borrow()
            .iter()
            .find(|d| d.id == id)
            .cloned()
    }

    fn place(&self, id: &str) -> Place {
        let here = &self.inner.here;
        Place {
            id: id.to_owned(),
            name: match self.device(id) {
                Some(device) => device.name,
                None if id == here.id => here.name.clone(),
                None => "a device not heard from yet".into(),
            },
        }
    }

    /// The device an id or a name in `ask_checks` means.
    pub(super) fn named_device(&self, key: &str) -> Result<String, String> {
        let here = &self.inner.here.id;
        let devices = self.inner.devices.borrow();
        let named: Vec<&Device> = devices
            .iter()
            .filter(|d| d.id == key || d.name.eq_ignore_ascii_case(key))
            .collect();
        match named.as_slice() {
            [] if key == here => Ok(key.to_owned()),
            [] => Err(format!(
                "no device {key:?} on this account; list_devices names them"
            )),
            [one] if one.id == *here || one.supports(DEVICE_WORK_V1) => Ok(one.id.clone()),
            [one] => Err(format!(
                "{} runs nothing for another device: it is a phone, or its Zeron is too old",
                one.name
            )),
            _ => Err(format!("more than one device is named {key:?}: pass an id")),
        }
    }

    /// The devices the checks name, for the person: each with its shell when it is not this one's.
    pub fn named_devices<'a>(&self, checks: impl Iterator<Item = &'a Check>) -> Value {
        let mut out = serde_json::Map::new();
        for id in checks.flat_map(|check| &check.devices) {
            let platform = self.device(id).map(|device| device.platform);
            let shell = match platform.as_deref() {
                Some("windows") if !cfg!(windows) => Some("PowerShell"),
                Some("macos" | "linux") if cfg!(windows) => Some("Unix shell"),
                _ => None,
            };
            out.insert(
                id.clone(),
                json!({ "name": self.place(id).name, "shell": shell }),
            );
        }
        Value::Object(out)
    }

    async fn reach(
        &self,
        method: &'static str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, RpcError> {
        let call = lock(&self.inner.call).clone();
        let Some(call) = call else {
            return Err(RpcError::Transport(
                "this device is not connected to your others yet".into(),
            ));
        };
        tokio::time::timeout(limit, call(method, params))
            .await
            .unwrap_or_else(|_| Err(RpcError::Transport("it did not answer in time".into())))
    }

    /// A device's free memory and what covers its screen; `None` is what it cannot say.
    async fn sight(&self, id: &str) -> Result<(Option<u64>, Option<FullScreen>), Held> {
        if id == self.inner.here.id {
            return Ok((
                device_stats::available_memory(),
                device_stats::full_screen(),
            ));
        }
        let held = |is| Held {
            device: self.place(id),
            is,
            detail: None,
        };
        let device = self.device(id).ok_or_else(|| held(Why::Offline))?;
        if !device.supports(DEVICE_WORK_V1) || device.supports(DEVICE_WORK_OFF_V1) {
            return Err(held(Why::Off));
        }
        match self
            .reach(
                methods::DEVICE_STATS,
                json!({ "targetDeviceId": id }),
                ANSWER,
            )
            .await
        {
            Ok(stats) => Ok((
                stats["memory"]["availableBytes"].as_u64(),
                serde_json::from_value(stats["fullScreen"].clone()).unwrap_or_default(),
            )),
            Err(error) if error.to_string().contains("too old") => Ok((None, None)),
            Err(_) => Err(held(Why::Offline)),
        }
    }

    /// A light check on this device goes on beside a game; every other one leaves it alone.
    async fn look(&self, id: &str, check: &Check) -> Result<Option<u64>, Held> {
        let (memory, screen) = self.sight(id).await?;
        match covered(screen).filter(|_| check.heavy || id != self.inner.here.id) {
            Some(is) => Err(Held {
                device: self.place(id),
                is,
                detail: None,
            }),
            None => Ok(memory),
        }
    }

    /// What `status` says of every device the checks name.
    pub async fn looks(&self, space: &str) -> Result<Vec<Value>, String> {
        let mut ids: Vec<String> = Vec::new();
        for id in self
            .project(space)?
            .checks
            .iter()
            .flatten()
            .flat_map(|check| &check.devices)
        {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        let looks = ids.iter().map(|id| async move {
            let name = self.place(id).name;
            match self.sight(id).await {
                Ok((memory, screen)) => json!({
                    "id": id,
                    "name": name,
                    "freeMemoryGb": match memory {
                        Some(bytes) => json!((bytes as f64 / f64::from(1 << 30) * 10.0).round() / 10.0),
                        None => json!("cannot say"),
                    },
                    "fullScreen": screen.map_or(json!("cannot say"), |screen| json!(screen)),
                }),
                Err(held) => json!({ "id": id, "name": name, "why": held.words() }),
            }
        });
        Ok(futures::future::join_all(looks).await)
    }

    fn slots(&self, id: &str) -> Arc<Semaphore> {
        lock(&self.inner.heavy)
            .entry(id.to_owned())
            .or_insert_with(|| Arc::new(Semaphore::new(1)))
            .clone()
    }

    fn sit(&self, id: &str, permit: Option<OwnedSemaphorePermit>) -> Seat {
        Seat {
            place: self.place(id),
            away: id != self.inner.here.id,
            _heavy: permit.map(|permit| Slot {
                permit: Some(permit),
                freed: self.inner.freed.clone(),
            }),
        }
    }

    async fn choose(
        &self,
        check: &Check,
        keep: Option<Seat>,
        resting: &HashMap<String, Rest>,
    ) -> Result<Seat, Vec<Held>> {
        let here = &self.inner.here.id;
        let listed = if check.devices.is_empty() {
            std::slice::from_ref(here)
        } else {
            check.devices.as_slice()
        };
        let resting = |id: &str| {
            resting
                .get(id)
                .filter(|rest| rest.until > tokio::time::Instant::now())
                .map(|rest| rest.held.clone())
        };
        if let Some(seat) = keep
            && listed.contains(&seat.place.id)
            && resting(&seat.place.id).is_none()
            && self.look(&seat.place.id, check).await.is_ok()
        {
            return Ok(seat);
        }
        let looks = futures::future::join_all(listed.iter().map(|id| async move {
            match resting(id) {
                Some(held) => Err(held),
                None => self.look(id, check).await.map(|memory| (memory, id)),
            }
        }))
        .await;
        let mut held = Vec::new();
        let mut free = Vec::new();
        for look in looks {
            match look {
                Ok(found) => free.push(found),
                Err(why) => held.push(why),
            }
        }
        free.sort_by_key(|(memory, id)| std::cmp::Reverse((*memory, *id == here)));
        for (_, id) in free {
            if !check.heavy {
                return Ok(self.sit(id, None));
            }
            if let Ok(permit) = self.slots(id).try_acquire_owned() {
                return Ok(self.sit(id, Some(permit)));
            }
            held.push(Held {
                device: self.place(id),
                is: Why::Heavy,
                detail: None,
            });
        }
        Err(held)
    }

    /// Waits until a device can take the check the run is at.
    async fn seat(
        &self,
        job: &Job<'_>,
        mut keep: Option<Seat>,
        resting: &HashMap<String, Rest>,
    ) -> Option<Seat> {
        let mut pause = self.pace().again;
        loop {
            let freed = self.inner.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            // Read each time: the person may allow another device meanwhile.
            let check = self.on_run(job, |run| run.checks.get(run.done).cloned())??;
            let held = match self.choose(&check, keep.take(), resting).await {
                Ok(seat) => return Some(seat),
                Err(held) => held,
            };
            let nobody = self.pace().nobody.as_millis() as i64;
            let overdue = self.on_run(job, |run| {
                run.now = None;
                let wait = run.wait.get_or_insert_with(Wait::new);
                wait.devices = held;
                let overdue = !wait.told && now_ms() - wait.since >= nobody;
                wait.told |= overdue;
                overdue.then(|| wait.words())
            })?;
            if let Some(words) = overdue {
                (job.tell)(format!(
                    "Merge queue: \"{}\" has found no device to run on for {}. {words}.\nIt is not a red check. It keeps waiting and runs once one is free; you are not woken about it again. Tell the person what it waits for. To run it elsewhere, add a device with ask_checks; `stop` ends the wait.\n",
                    check.name,
                    took(nobody as u64),
                ));
            }
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = &mut freed => {}
            }
            pause = (pause * 2).min(self.pace().again * 6);
        }
    }

    pub(super) fn on_run<R>(&self, job: &Job<'_>, change: impl FnOnce(&mut Run) -> R) -> Option<R> {
        self.update(job.space, |project| match &mut project.run {
            Some(run) if run.started_at == job.run => Ok(change(run)),
            _ => Err("stopped".into()),
        })
        .ok()
    }

    /// Takes the check the run is at to its end, whatever that takes; `None` when it was stopped.
    pub(super) async fn finish_check(&self, job: &Job<'_>) -> Option<()> {
        let mut resting: HashMap<String, Rest> = HashMap::new();
        let mut step = Step::First;
        let mut seat: Option<Seat> = None;
        let mut chain: Option<String> = None;
        let mut left: Option<Now> = None;
        let run = self.project(job.space).ok()?.run?;
        // Zeron restarted while it ran on another device: that one is still running it.
        if let Some(now) = run.now.filter(|now| now.remote.is_some())
            && let Some(place) = now.device.as_ref()
        {
            let heavy = run.checks.get(run.done).is_some_and(|check| check.heavy);
            let permit = match heavy {
                true => self.slots(&place.id).acquire_owned().await.ok(),
                false => None,
            };
            seat = Some(self.sit(&place.id, permit));
            chain = Some(place.id.clone());
            step = now.step;
            left = Some(now);
        }
        let mut red = step != Step::First;
        loop {
            if left.is_none() {
                let found = self.seat(job, seat.take(), &resting).await?;
                if chain.as_ref().is_some_and(|id| *id != found.place.id) {
                    step = Step::First;
                }
                chain = Some(found.place.id.clone());
                seat = Some(found);
            }
            let at = seat.as_ref()?;
            let project = self.project(job.space).ok()?;
            let run = project.run.as_ref()?;
            let check = run.checks.get(run.done)?;
            let ran =
                Box::pin(self.execute(job, &project, run, check, step, at, left.take())).await;
            let mut result = match ran {
                Ok(result) => result,
                Err((Miss::Stopped, _)) => return None,
                Err((Miss::Held(held), log)) => {
                    let game = matches!(held.is, Why::Game | Why::App);
                    let old = self.on_run(job, |run| {
                        run.now = None;
                        // A game ends a run that had its device: the wait starts here.
                        let wait = match run.wait.take().filter(|_| !game) {
                            Some(wait) => run.wait.insert(wait),
                            None => run.wait.insert(Wait::new()),
                        };
                        wait.devices = vec![held.clone()];
                        wait.log.replace(log)
                    })?;
                    if let Some(old) = old {
                        let _ = std::fs::remove_file(old);
                    }
                    if !game {
                        let id = at.place.id.clone();
                        let times = resting.get(&id).map_or(0, |rest| rest.times);
                        let again = self.pace().again;
                        let pause = (again * 3 * (1 << times.min(8))).min(again * 60);
                        resting.insert(
                            id,
                            Rest {
                                until: tokio::time::Instant::now() + pause,
                                times: times + 1,
                                held,
                            },
                        );
                    }
                    seat = None;
                    continue;
                }
            };
            let waited = self.on_run(job, |run| run.wait.take())?;
            if let Some(log) = waited.and_then(|wait| wait.log) {
                let _ = std::fs::remove_file(log);
            }
            resting.clear();
            let passed = result.passed;
            result.flaky = passed && red && step != Step::Target;
            self.record(job.space, result);
            red |= !passed;
            step = match step {
                _ if step == Step::Target || passed => break,
                Step::First => Step::Again,
                _ => {
                    let known = match rev(&project.root, &format!("{}^{{tree}}", run.base)).await {
                        Ok(tree) => project.ran(check, &tree, &at.place.id).is_some(),
                        Err(_) => true,
                    };
                    if known {
                        break;
                    }
                    Step::Target
                }
            };
        }
        self.on_run(job, |run| {
            run.done += 1;
            run.now = None;
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute(
        &self,
        job: &Job<'_>,
        project: &Project,
        run: &Run,
        check: &Check,
        step: Step,
        seat: &Seat,
        left: Option<Now>,
    ) -> Result<CheckResult, (Miss, String)> {
        let started = std::time::Instant::now();
        let commit = match step {
            Step::Target => &run.base,
            _ => &run.commit,
        };
        let now = left.unwrap_or_else(|| Now {
            log: self
                .inner
                .logs
                .join(job.space)
                .join(format!("{}-{}.log", short(commit), crate::new_id()))
                .to_string_lossy()
                .into_owned(),
            on_target: step == Step::Target,
            step,
            started_at: now_ms(),
            device: Some(seat.place.clone()),
            remote: None,
        });
        let log = now.log.clone();
        let remote = now.remote.clone();
        if self.on_run(job, |run| run.now = Some(now)).is_none() {
            return Err((Miss::Stopped, log));
        }
        let failed = |why: String| {
            Miss::Held(Held {
                device: seat.place.clone(),
                is: Why::Failed,
                detail: Some(why),
            })
        };
        let ran = async {
            let tree = match step {
                Step::Target => rev(&project.root, &format!("{commit}^{{tree}}"))
                    .await
                    .map_err(failed)?,
                _ => run.tree.clone(),
            };
            let path = Path::new(&log);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| failed(e.to_string()))?;
            }
            let mut file = std::fs::File::options()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| failed(e.to_string()))?;
            let ended = if seat.away {
                Box::pin(self.run_there(
                    job,
                    project,
                    check,
                    commit,
                    &tree,
                    &seat.place,
                    remote,
                    &mut file,
                ))
                .await?
            } else {
                let code = self
                    .run_here(job, project, check, commit, &seat.place, &mut file)
                    .await?;
                (code, started.elapsed().as_millis() as u64)
            };
            match ended.0 {
                Some(code) if NOT_NOW.contains(&code) => Err(failed(format!(
                    "it ended with exit {code}, which means try again later"
                ))),
                _ => Ok((tree, ended)),
            }
        }
        .await;
        let (tree, (exit_code, duration_ms)) = ran.map_err(|miss| (miss, log.clone()))?;
        Ok(CheckResult {
            tree,
            commit: commit.clone(),
            name: check.name.clone(),
            command: check.command.clone(),
            passed: exit_code == Some(0),
            flaky: false,
            exit_code,
            error: exit_code
                .is_none()
                .then(|| "it was still running after 2 hours, or was killed".to_owned()),
            log,
            duration_ms,
            device: Some(seat.place.clone()),
        })
    }

    /// One at a time puts the project's check worktree at a commit, and sends it from there.
    fn lane(&self, space: &str) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.inner.lanes)
            .entry(space.to_owned())
            .or_default()
            .clone()
    }

    /// Puts this device's check worktree at `commit`; a new one still wants the project's setup,
    /// whether the check then runs here or its code only passes through.
    async fn put_at(&self, space: &str, project: &Project, commit: &str) -> Result<(), String> {
        if check_out(&project.root, &project.check_dir(), commit, true).await? {
            self.set_ready(space, &self.inner.here.id, None);
        }
        Ok(())
    }

    fn set_ready(&self, space: &str, device: &str, folder: Option<&str>) {
        let _ = self.update(space, |project| {
            match folder {
                Some(folder) => project.ready.insert(device.to_owned(), folder.to_owned()),
                None => project.ready.remove(device),
            };
            Ok(())
        });
    }

    async fn run_here(
        &self,
        job: &Job<'_>,
        project: &Project,
        check: &Check,
        commit: &str,
        place: &Place,
        file: &mut std::fs::File,
    ) -> Result<Option<i32>, Held> {
        let work = async {
            let dir = project.check_dir();
            {
                let _lane = self.lane(job.space).lock_owned().await;
                self.put_at(job.space, project, commit).await?;
            }
            let env = [
                ("ZERON_PROJECT_ROOT", project.root.as_path()),
                ("ZERON_WORKTREE_PATH", dir.as_path()),
            ];
            let folder = dir.to_string_lossy();
            let ready = self.project(job.space)?.ready.get(&place.id).cloned();
            if ready.as_deref() != Some(&*folder)
                && let Some(setup) = job.setup
            {
                job.commands
                    .run_logged(&dir, setup, &env, file, CHECK_TIMEOUT)
                    .await?;
                self.set_ready(job.space, &place.id, Some(&folder));
            }
            job.commands
                .run_logged(&dir, &check.command, &env, file, CHECK_TIMEOUT)
                .await
        };
        let held = |is, detail| Held {
            device: place.clone(),
            is,
            detail,
        };
        let game = async {
            let mut seen = 0;
            loop {
                tokio::time::sleep(self.pace().look).await;
                match covered(device_stats::full_screen()).filter(|_| check.heavy) {
                    Some(is) if seen == 1 => return is,
                    Some(_) => seen += 1,
                    None => seen = 0,
                }
            }
        };
        // Losing the race drops the command, and with it every process it started.
        tokio::select! {
            ran = work => ran.map_err(|why| held(Why::Failed, Some(said(why)))),
            is = game => Err(held(is, None)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_there(
        &self,
        job: &Job<'_>,
        project: &Project,
        check: &Check,
        commit: &str,
        tree: &str,
        place: &Place,
        left: Option<Remote>,
        file: &mut std::fs::File,
    ) -> Result<Ended, Miss> {
        let mut remote = match left {
            Some(left) => self.find_again(job, place, left).await?,
            None => {
                let (folder, created) = self.send(job, project, commit, tree, place).await?;
                let fresh = created || project.ready.get(&place.id) != Some(&folder);
                match job.setup.filter(|_| fresh) {
                    Some(setup) => self.begin(job, place, folder, setup, true).await?,
                    None => {
                        self.begin(job, place, folder, &check.command, false)
                            .await?
                    }
                }
            }
        };
        loop {
            let ended = self.follow(job, place, &remote, file).await?;
            if !remote.setup {
                return Ok(ended);
            }
            self.set_ready(job.space, &place.id, Some(&remote.folder));
            remote = self
                .begin(job, place, remote.folder, &check.command, false)
                .await?;
        }
    }

    /// Puts exactly `tree` in the folder that device keeps for this queue: the folder,
    /// and whether it was made just now.
    async fn send(
        &self,
        job: &Job<'_>,
        project: &Project,
        commit: &str,
        tree: &str,
        place: &Place,
    ) -> Result<(String, bool), Miss> {
        let failed = |why: String| Held {
            device: place.clone(),
            is: Why::Failed,
            detail: Some(why),
        };
        if !self.end_strays(job.space, Some(&place.id)).await {
            return Err(failed(
                "an earlier command of this queue may still be running there".into(),
            )
            .into());
        }
        let lane = self.lane(job.space).lock_owned().await;
        let dir = project.check_dir();
        let ready = async {
            self.put_at(job.space, project, commit).await?;
            // What an older commit ignored, this one may not: it would travel along.
            git(&dir, &["clean", "-fdq"]).await
        };
        ready.await.map_err(|why| failed(said(why)))?;
        let queue = self.clone();
        let params = json!({ "toDeviceId": place.id, "land": "keep", "cwd": dir });
        // Its own task: a stop does not recall code on its way, so the next send waits for it.
        let sent = tokio::spawn(async move {
            let _lane = lane;
            queue.reach(methods::SEND_WORK, params, CHECK_TIMEOUT).await
        })
        .await
        .map_err(|e| failed(e.to_string()))?
        .map_err(|e| failed(said(e)))?;
        if sent["tree"] != tree {
            return Err(
                failed("the code that arrived there is not the code under test".into()).into(),
            );
        }
        let folder = sent["path"]
            .as_str()
            .ok_or_else(|| failed("it named no folder for the code".into()))?;
        Ok((folder.to_owned(), sent["created"] == true))
    }

    async fn begin(
        &self,
        job: &Job<'_>,
        place: &Place,
        folder: String,
        command: &str,
        setup: bool,
    ) -> Result<Remote, Miss> {
        let mut remote = Remote {
            token: format!("merge-queue-{}", crate::new_id()),
            id: None,
            folder,
            setup,
            at: now_ms(),
        };
        // Written down before it is asked for: from here on a stop or a restart can find it.
        self.note(job, &remote)?;
        let params = json!({
            "command": command, "cwd": remote.folder, "background": true, "projectEnv": true,
            "targetDeviceId": place.id, "chatId": remote.token,
        });
        let asked = self.reach(methods::RUN_COMMAND, params, ANSWER).await;
        remote.id = match &asked {
            Ok(started) => started["id"].as_str().map(str::to_owned),
            Err(_) => self.find(place, &remote.token).await.ok().flatten(),
        };
        if remote.id.is_none() {
            self.let_go(job.space, place, remote);
            return Err(Held {
                device: place.clone(),
                is: Why::Failed,
                detail: asked.err().map(said),
            }
            .into());
        }
        self.note(job, &remote)?;
        Ok(remote)
    }

    fn note(&self, job: &Job<'_>, remote: &Remote) -> Result<(), Miss> {
        self.on_run(job, |run| {
            if let Some(now) = &mut run.now {
                now.remote = Some(remote.clone());
            }
        })
        .ok_or(Miss::Stopped)
    }

    async fn find(&self, place: &Place, token: &str) -> Result<Option<String>, RpcError> {
        let params = json!({ "chatId": token, "targetDeviceId": place.id });
        let listed = self
            .reach(methods::LIST_BACKGROUND_COMMANDS, params, ANSWER)
            .await?;
        Ok(listed[0]["id"].as_str().map(str::to_owned))
    }

    /// The command an engine before this one started, by its id or by its token.
    async fn find_again(
        &self,
        job: &Job<'_>,
        place: &Place,
        mut remote: Remote,
    ) -> Result<Remote, Miss> {
        if remote.id.is_some() {
            return Ok(remote);
        }
        let since = tokio::time::Instant::now();
        loop {
            match self.find(place, &remote.token).await {
                Ok(Some(id)) => {
                    remote.id = Some(id);
                    self.note(job, &remote)?;
                    return Ok(remote);
                }
                Err(_) if since.elapsed() < self.pace().lost => {
                    tokio::time::sleep(READ_EVERY).await;
                }
                _ => {
                    self.let_go(job.space, place, remote);
                    return Err(Held {
                        device: place.clone(),
                        is: Why::Failed,
                        detail: Some(
                            "its command was not found again after Zeron restarted".into(),
                        ),
                    }
                    .into());
                }
            }
        }
    }

    /// Reads a command on another device to its end.
    async fn follow(
        &self,
        job: &Job<'_>,
        place: &Place,
        remote: &Remote,
        file: &mut std::fs::File,
    ) -> Result<Ended, Held> {
        let held = |is, detail: Option<&str>| Held {
            device: place.clone(),
            is,
            detail: detail.map(str::to_owned),
        };
        let mut lost: Option<tokio::time::Instant> = None;
        let mut looked = tokio::time::Instant::now();
        let mut games = 0;
        loop {
            let params = json!({ "id": remote.id, "targetDeviceId": place.id });
            match self
                .reach(methods::READ_COMMAND_OUTPUT, params, ANSWER)
                .await
            {
                Ok(read) => {
                    lost = None;
                    if let Some(left_out) = read["omittedBytes"].as_u64() {
                        let _ = writeln!(file, "\n… {left_out} bytes of output left out …");
                    }
                    let _ = file.write_all(read["output"].as_str().unwrap_or_default().as_bytes());
                    let ran = read["durationMs"].as_u64().unwrap_or_default();
                    match read["status"].as_str() {
                        Some("running") if ran < CHECK_TIMEOUT.as_millis() as u64 => {}
                        Some("running") => {
                            self.halt(job.space, place, remote).await;
                            return Ok((None, ran));
                        }
                        Some("stopped") => {
                            return Err(held(Why::Failed, Some("it was stopped there")));
                        }
                        _ => return Ok((read["exitCode"].as_i64().map(|code| code as i32), ran)),
                    }
                }
                Err(error) if unknown_command(&error) => {
                    return Err(held(
                        Why::Failed,
                        Some("Zeron restarted there while it ran"),
                    ));
                }
                Err(_) => {
                    let since = *lost.get_or_insert_with(tokio::time::Instant::now);
                    if since.elapsed() >= self.pace().lost {
                        self.let_go(job.space, place, remote.clone());
                        return Err(held(
                            Why::Failed,
                            Some("the device went out of reach while it ran"),
                        ));
                    }
                }
            }
            if looked.elapsed() >= self.pace().look {
                looked = tokio::time::Instant::now();
                match self
                    .sight(&place.id)
                    .await
                    .ok()
                    .and_then(|(_, s)| covered(s))
                {
                    Some(is) if games == 1 => {
                        self.halt(job.space, place, remote).await;
                        return Err(held(is, None));
                    }
                    Some(_) => games += 1,
                    None => games = 0,
                }
            }
            tokio::time::sleep(READ_EVERY).await;
        }
    }

    async fn halt(&self, space: &str, place: &Place, remote: &Remote) {
        let stray = Stray::new(place.clone(), remote.clone());
        if !self.end(&stray).await {
            self.let_go(space, place, remote.clone());
        }
    }

    fn let_go(&self, space: &str, place: &Place, command: Remote) {
        let _ = self.update(space, |project| {
            project.strays.push(Stray::new(place.clone(), command));
            Ok(())
        });
        self.sweep();
    }

    /// Whether that command surely runs no more.
    async fn end(&self, stray: &Stray) -> bool {
        let id = match &stray.command.id {
            Some(id) => id.clone(),
            None => match self.find(&stray.device, &stray.command.token).await {
                Ok(Some(id)) => id,
                Ok(None) => return now_ms() - stray.command.at > IN_FLIGHT_MS,
                Err(_) => return false,
            },
        };
        let params = json!({ "id": id, "targetDeviceId": stray.device.id });
        match self.reach(methods::STOP_COMMAND, params, ANSWER).await {
            Ok(stopped) => stopped["status"] != "running",
            Err(error) => unknown_command(&error),
        }
    }

    async fn end_strays(&self, space: &str, device: Option<&str>) -> bool {
        let strays = lock(&self.inner.state)
            .projects
            .get(space)
            .map(|project| project.strays.clone())
            .unwrap_or_default();
        let mut all = true;
        for stray in strays {
            if device.is_some_and(|id| id != stray.device.id) {
                continue;
            }
            // A device taken off the account runs nothing this engine can reach.
            let removed = self.device(&self.inner.here.id).is_some()
                && self.device(&stray.device.id).is_none();
            if !removed && !self.end(&stray).await {
                all = false;
                continue;
            }
            let _ = self.update(space, |project| {
                project
                    .strays
                    .retain(|left| left.command.token != stray.command.token);
                Ok(())
            });
        }
        all
    }

    /// Ends what still runs on other devices for a run that is over, one task for all of it.
    pub fn sweep(&self) {
        self.inner.sweeping.call_once(|| {
            let queue = Arc::downgrade(&self.inner);
            let more = self.inner.stray.clone();
            tokio::spawn(async move {
                let mut pause = Duration::ZERO;
                loop {
                    let mut all = true;
                    {
                        let Some(queue) = queue.upgrade().map(|inner| MergeQueue { inner }) else {
                            return;
                        };
                        let spaces: Vec<String> =
                            lock(&queue.inner.state).projects.keys().cloned().collect();
                        for space in spaces {
                            all &= queue.end_strays(&space, None).await;
                        }
                    }
                    pause = (pause * 2).clamp(Duration::from_secs(5), Duration::from_secs(5 * 60));
                    tokio::select! {
                        () = more.notified() => pause = Duration::ZERO,
                        () = tokio::time::sleep(pause), if !all => {}
                    }
                }
            });
        });
        self.inner.stray.notify_one();
    }
}
