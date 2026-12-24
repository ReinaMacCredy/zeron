use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

const KEEP_CORRUPT: usize = 3;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const CHECK_AFTER_OPEN: Duration = Duration::from_secs(60);

static CORRUPTIONS: AtomicU64 = AtomicU64::new(0);
/// The stores open in this process: an error does not say which one it comes from.
static OPEN: Mutex<Vec<Weak<SealInner>>> = Mutex::new(Vec::new());

pub fn corruption_seen() -> bool {
    CORRUPTIONS.load(Ordering::SeqCst) > 0
}

/// Such an error breaks the seal at once: the process may be killed before its next commit.
pub(crate) fn note_error(err: &rusqlite::Error) {
    if !is_corruption(err) {
        return;
    }
    if CORRUPTIONS.fetch_add(1, Ordering::SeqCst) == 0 {
        tracing::error!(%err, "docs store: the database reports corruption");
    }
    for store in lock(&OPEN).iter().filter_map(Weak::upgrade) {
        store.owe_check();
    }
}

pub(crate) fn is_corruption(err: &rusqlite::Error) -> bool {
    matches!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
    )
}

pub fn marker_path(store: &Path) -> PathBuf {
    let mut name = store.as_os_str().to_owned();
    name.push(".check");
    name.into()
}

pub fn request_check(store: &Path) {
    let _ = std::fs::write(marker_path(store), b"corruption reported while running\n");
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    pub reason: String,
    pub kept_at: PathBuf,
    pub salvaged_rows: usize,
    pub damaged_tables: Vec<String>,
}

/// What is wrong with the file, if anything. An error means nobody knows.
pub(crate) fn damage(path: &Path) -> rusqlite::Result<Option<String>> {
    let started = Instant::now();
    let marker = marker_path(path);
    let asked = marker.exists();
    let pragma = if asked { "PRAGMA integrity_check(20)" } else { "PRAGMA quick_check(20)" };
    let found = Connection::open(path).and_then(|conn| verdict(&conn, pragma))?;
    if found.is_none() && asked {
        let _ = std::fs::remove_file(&marker);
    }
    tracing::info!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        damaged = found.is_some(),
        "docs store: read whole before opening"
    );
    Ok(found)
}

fn verdict(conn: &Connection, pragma: &str) -> Result<Option<String>, rusqlite::Error> {
    let lines = (|| {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.prepare(pragma)?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()
    })();
    match lines {
        Ok(lines) => Ok((lines != ["ok"]).then(|| lines.join("; "))),
        Err(err) if is_corruption(&err) => Ok(Some(err.to_string())),
        Err(err) => Err(err),
    }
}

/// A Cloud machine can come back from sleep with pages of two moments under one file time.
fn seals_hold_here() -> bool {
    std::env::var("ZERON_DEVICE_PLATFORM").map_or(true, |platform| platform.trim() != "cloud")
}

type Look = (u64, u128);

fn look(store: &Path) -> Option<Look> {
    let meta = std::fs::metadata(store).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), modified.as_nanos()))
}

fn seal_path(store: &Path) -> PathBuf {
    with_suffix(store, ".sealed")
}

const CLOSED: &str = "closed";
const NEVER: i64 = 0;

/// Names this run of the machine.
#[cfg(target_vendor = "apple")]
fn boot() -> Option<String> {
    use std::ffi::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            old_len: *mut usize,
            new: *const c_void,
            new_len: usize,
        ) -> c_int;
    }
    let mut id = [0u8; 64];
    let mut len = id.len();
    // SAFETY: the name is a C string, and `len` is the room `id` has.
    let failed = unsafe {
        sysctlbyname(c"kern.bootsessionuuid".as_ptr(), id.as_mut_ptr().cast(), &mut len, std::ptr::null(), 0)
    };
    let id = std::str::from_utf8(id.get(..len)?).ok()?.trim_end_matches('\0');
    (failed == 0 && !id.is_empty()).then(|| id.to_owned())
}

#[cfg(windows)]
fn boot() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount64() -> u64;
    }
    // SAFETY: it takes nothing and cannot fail.
    let up = unsafe { GetTickCount64() };
    Some((crate::store::now_millis() - up as i64).to_string())
}

#[cfg(not(any(target_vendor = "apple", windows)))]
fn boot() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_owned())
}

fn same_boot(sealed: &str) -> bool {
    let Some(now) = boot() else { return false };
    match (sealed.parse::<i64>(), now.parse::<i64>()) {
        // Windows gives the moment of the start, by a clock that is set now and then.
        (Ok(sealed), Ok(now)) => sealed.abs_diff(now) < 30_000,
        _ => sealed == now,
    }
}

/// SQLite writes the database file only while it folds the WAL into it, so a file that still
/// looks as it did after the last finished fold was not cut off in the middle of a write. That
/// holds for a killed process too, but not when the machine itself went down: pages and times may
/// never have reached the disk. So a seal counts for one run of the machine, and only the one
/// written on closing outlives it. The seal also keeps when the file was last read whole.
pub(crate) struct Seal(Arc<SealInner>);

struct SealInner {
    store: PathBuf,
    corruptions_at_open: u64,
    state: Mutex<SealState>,
    written: Mutex<Option<(Look, i64, bool)>>,
}

struct SealState {
    look: Option<Look>,
    closed: bool,
    checked_at: i64,
    check_after: Instant,
    checking: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Seal {
    /// The seal of a file that can open without being read whole first.
    pub(crate) fn intact(store: &Path) -> Option<Self> {
        if !seals_hold_here() || marker_path(store).exists() {
            return None;
        }
        let text = std::fs::read_to_string(seal_path(store)).ok()?;
        let mut parts = text.split_whitespace();
        let sealed = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let checked_at = parts.next()?.parse().ok()?;
        let boot = parts.next()?;
        let holds = look(store)? == sealed && (boot == CLOSED || same_boot(boot));
        holds.then(|| Self::new(store, Some(sealed), checked_at, boot == CLOSED))
    }

    pub(crate) fn just_checked(store: &Path) -> Self {
        Self::new(store, None, crate::store::now_millis(), false)
    }

    /// Of a file whose check could not run. It is sealed once one has passed.
    pub(crate) fn unchecked(store: &Path) -> Self {
        Self::new(store, None, NEVER, false)
    }

    fn new(store: &Path, sealed: Option<Look>, checked_at: i64, closed: bool) -> Self {
        let age = Duration::from_millis(crate::store::now_millis().abs_diff(checked_at));
        let wait = CHECK_EVERY.saturating_sub(age).max(CHECK_AFTER_OPEN);
        let inner = Arc::new(SealInner {
            store: store.to_owned(),
            corruptions_at_open: CORRUPTIONS.load(Ordering::SeqCst),
            state: Mutex::new(SealState {
                look: sealed,
                closed,
                checked_at,
                check_after: Instant::now() + wait,
                checking: false,
            }),
            written: Mutex::new(sealed.map(|look| (look, checked_at, closed))),
        });
        let mut open = lock(&OPEN);
        open.retain(|store| store.strong_count() > 0);
        open.push(Arc::downgrade(&inner));
        Self(inner)
    }

    /// Called after every commit, since any of them can fold the WAL in.
    pub(crate) fn follow(&self) {
        let Some(check) = self.0.changed() else { return };
        let inner = self.0.clone();
        let _ = std::thread::Builder::new().name("docs-store-seal".into()).spawn(move || {
            inner.write();
            if check {
                inner.check();
            }
        });
    }

    /// Called with nothing left to write. `folded`: the WAL is empty and the file is on the disk.
    pub(crate) fn settle(&self, folded: bool) {
        if self.0.changed() == Some(true) {
            self.0.state().checking = false;
        }
        self.0.state().closed = folded;
        self.0.write();
    }
}

impl SealInner {
    fn state(&self) -> MutexGuard<'_, SealState> {
        lock(&self.state)
    }

    fn broken(&self) -> bool {
        CORRUPTIONS.load(Ordering::SeqCst) != self.corruptions_at_open
    }

    fn owe_check(&self) {
        if !marker_path(&self.store).exists() {
            request_check(&self.store);
        }
    }

    /// Whether the file changed since it was last looked at, and then whether a whole read is due.
    fn changed(&self) -> Option<bool> {
        if self.broken() {
            self.owe_check();
            return None;
        }
        let look = look(&self.store)?;
        let mut state = self.state();
        if state.look == Some(look) && !state.closed {
            return None;
        }
        state.look = Some(look);
        state.closed = false;
        let check = !state.checking && Instant::now() >= state.check_after;
        state.checking |= check;
        Some(check)
    }

    fn write(&self) {
        let mut written = lock(&self.written);
        let sealed = {
            let state = self.state();
            let Some(look) = state.look else { return };
            (look, state.checked_at, state.closed)
        };
        if sealed.1 == NEVER || *written == Some(sealed) || self.broken() {
            return;
        }
        let tmp = with_suffix(&self.store, ".sealing");
        let write = || -> std::io::Result<()> {
            let ((len, modified), checked_at, closed) = sealed;
            let boot = if closed { CLOSED.to_owned() } else { boot().unwrap_or_default() };
            let mut file = std::fs::File::create(&tmp)?;
            writeln!(file, "{len} {modified} {checked_at} {boot}")?;
            // On Apple this also empties the drive's cache, so the pages it vouches for are down first.
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, seal_path(&self.store))
        };
        match write() {
            Ok(()) => *written = Some(sealed),
            Err(err) => tracing::debug!(%err, "docs store: not sealed; it is read whole at the next open"),
        }
    }

    fn check(&self) {
        let started = Instant::now();
        let found = Connection::open_with_flags(&self.store, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|conn| verdict(&conn, "PRAGMA quick_check(20)"));
        let elapsed_ms = started.elapsed().as_millis() as u64;
        {
            let mut state = self.state();
            state.checking = false;
            state.check_after = Instant::now() + if found.is_ok() { CHECK_EVERY } else { CHECK_AFTER_OPEN };
            if matches!(found, Ok(None)) {
                state.checked_at = crate::store::now_millis();
            }
        }
        match found {
            Ok(None) => {
                tracing::info!(elapsed_ms, "docs store: read whole while running");
                self.write();
            }
            Ok(Some(reason)) => {
                tracing::error!(%reason, "docs store: damaged; it is rebuilt at the next open");
                CORRUPTIONS.fetch_add(1, Ordering::SeqCst);
                request_check(&self.store);
            }
            Err(err) => tracing::warn!(%err, "docs store: couldn't check the database while running"),
        }
    }
}

pub(crate) fn quarantine(path: &Path) -> std::io::Result<PathBuf> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = crate::store::now_millis();
    let kept = dir.join(format!("docs-corrupt-{stamp}.sqlite3"));
    for suffix in ["-wal", "-shm", ""] {
        let from = with_suffix(path, suffix);
        if from.exists() {
            std::fs::rename(&from, with_suffix(&kept, suffix))?;
        }
    }
    let _ = std::fs::remove_file(marker_path(path));
    let _ = std::fs::remove_file(seal_path(path));
    prune_corrupt(dir);
    Ok(kept)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn prune_corrupt(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(u64, String)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let stamp = name.strip_prefix("docs-corrupt-")?.strip_suffix(".sqlite3")?;
            Some((stamp.parse().ok()?, name))
        })
        .collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, name) in kept.into_iter().skip(KEEP_CORRUPT) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}{suffix}")));
        }
    }
}

pub(crate) fn salvage(from: &Path, into: &Connection) -> (usize, Vec<String>) {
    let Ok(old) = Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return (0, vec!["(unreadable)".into()]);
    };
    let tables: Vec<String> = match old
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(0))?.collect())
    {
        Ok(tables) => tables,
        Err(_) => return (0, vec!["(schema)".into()]),
    };
    let mut copied = 0;
    let mut damaged = Vec::new();
    for table in tables {
        if table == "schema_migrations" {
            continue;
        }
        let columns = shared_columns(&old, into, &table);
        if columns.is_empty() {
            continue;
        }
        let list = columns.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
        let marks = vec!["?"; columns.len()].join(",");
        let insert = format!("INSERT OR IGNORE INTO main.\"{table}\" ({list}) VALUES ({marks})");
        let mut whole = true;
        for order in ["ASC", "DESC"] {
            let select = format!("SELECT {list} FROM \"{table}\" ORDER BY rowid {order}");
            let (n, complete) = copy_rows(&old, into, &select, &insert, columns.len());
            copied += n;
            if complete {
                break;
            }
            whole = false;
        }
        if !whole {
            damaged.push(table);
        }
    }
    (copied, damaged)
}

fn shared_columns(old: &Connection, new: &Connection, table: &str) -> Vec<String> {
    let names = |conn: &Connection, schema: &str| -> Vec<String> {
        conn.prepare(&format!("PRAGMA {schema}.table_info(\"{table}\")"))
            .and_then(|mut s| s.query_map([], |r| r.get::<_, String>(1))?.collect())
            .unwrap_or_default()
    };
    let fresh = names(new, "main");
    names(old, "main").into_iter().filter(|c| fresh.contains(c)).collect()
}

fn copy_rows(old: &Connection, new: &Connection, select: &str, insert: &str, width: usize) -> (usize, bool) {
    let Ok(mut read) = old.prepare(select) else {
        return (0, false);
    };
    let Ok(mut write) = new.prepare(insert) else {
        return (0, false);
    };
    let Ok(mut rows) = read.query([]) else {
        return (0, false);
    };
    let mut copied = 0;
    loop {
        match rows.next() {
            Ok(Some(row)) => {
                let values: Result<Vec<Value>, _> = (0..width).map(|i| row.get::<_, Value>(i)).collect();
                let Ok(values) = values else { return (copied, false) };
                if write.execute(rusqlite::params_from_iter(values)).is_ok_and(|n| n > 0) {
                    copied += 1;
                }
            }
            Ok(None) => return (copied, true),
            Err(_) => return (copied, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocsStore;

    const KILLED_STORE: &str = "ZERON_TEST_KILLED_STORE";
    /// Found damage counts for the whole process, so a seal watched by another test would stop.
    static DAMAGE: Mutex<()> = Mutex::new(());

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Zeroes the middle of the file and puts its time back, as a failing drive would.
    fn rot(store: &Path) {
        let modified = std::fs::metadata(store).unwrap().modified().unwrap();
        let mut bytes = std::fs::read(store).unwrap();
        let (from, to) = (bytes.len() / 4, bytes.len() * 3 / 4);
        bytes[from..to].fill(0);
        let mut file = std::fs::OpenOptions::new().write(true).open(store).unwrap();
        file.write_all(&bytes).unwrap();
        file.set_modified(modified).unwrap();
    }

    #[test]
    fn a_sealed_store_opens_unread_and_the_daily_check_still_finds_damage() {
        let _damage = lock(&DAMAGE);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docs.sqlite3");
        {
            let store = DocsStore::open(dir.path()).unwrap();
            for i in 0..60 {
                store.save_snapshot(&format!("chat-{i}"), &[i as u8; 9000]).unwrap();
            }
        }
        let sealed = look(&path);
        assert!(Seal::intact(&path).is_some(), "closing sealed it");
        rot(&path);
        assert_eq!(look(&path), sealed);

        let store = DocsStore::open(dir.path()).unwrap();
        assert!(store.recovery().is_none(), "the file was read whole at open");
        assert!(!marker_path(&path).exists());
        let seal = Seal::new(&path, None, 0, false);
        seal.0.state().check_after = Instant::now();
        seal.follow();
        wait_for("the check while running never reported the damage", || marker_path(&path).exists());
        assert!(corruption_seen());
        drop(store);
        assert!(Seal::intact(&path).is_none());

        let store = DocsStore::open(dir.path()).unwrap();
        assert!(store.recovery().is_some(), "the damage was rebuilt at the next open");
    }

    #[test]
    fn a_statement_that_hits_damage_breaks_the_seal_before_anything_is_written() {
        let _damage = lock(&DAMAGE);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docs.sqlite3");
        {
            let store = DocsStore::open(dir.path()).unwrap();
            for i in 0..60 {
                store.save_snapshot(&format!("chat-{i}"), &[i as u8; 9000]).unwrap();
            }
        }
        rot(&path);
        let store = DocsStore::open(dir.path()).unwrap();
        assert!(store.recovery().is_none());
        assert!(Seal::intact(&path).is_some());
        let refused = (0..60).find(|i| store.load_snapshot(&format!("chat-{i}")).is_err());
        assert!(refused.is_some(), "no read met the damage");
        assert!(Seal::intact(&path).is_none(), "a process killed now would open it unread again");
        drop(store);
        assert!(DocsStore::open(dir.path()).unwrap().recovery().is_some());
    }

    #[test]
    fn after_the_machine_went_down_only_a_closed_store_opens_unread() {
        let _damage = lock(&DAMAGE);
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        let path = store.path().to_owned();
        let sealed = || std::fs::read_to_string(seal_path(&path)).unwrap_or_default();
        let last = |text: &str| text.trim_end().rsplit(' ').next().unwrap().to_owned();
        store.save_snapshot("chat", &[1; 9000]).unwrap();
        assert!(store.flush_for_sleep());
        assert_eq!(last(&sealed()), CLOSED);
        assert!(Seal::intact(&path).is_some());

        store.save_snapshot("chat", &[2; 9000]).unwrap();
        wait_for("the seal still says closed", || last(&sealed()) != CLOSED);
        assert!(Seal::intact(&path).is_some(), "only the process can have ended since");
        let text = sealed();
        std::fs::write(seal_path(&path), text.replace(&last(&text), "1")).unwrap();
        assert!(Seal::intact(&path).is_none(), "the machine started again since");
    }

    #[test]
    fn a_check_that_could_not_run_passes_nothing() {
        let _damage = lock(&DAMAGE);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("docs.sqlite3");
        std::fs::create_dir(&path).unwrap();
        request_check(&path);
        assert!(damage(&path).is_err(), "a folder can be opened");
        assert!(marker_path(&path).exists(), "the check that was asked for is still owed");
        std::fs::remove_dir(&path).unwrap();

        drop(DocsStore::open(dir.path()).unwrap());
        for left in [marker_path(&path), seal_path(&path)] {
            std::fs::remove_file(left).unwrap();
        }
        let seal = Seal::unchecked(&path);
        seal.settle(true);
        assert!(!seal_path(&path).exists(), "sealed without a check");
        seal.0.state().look = None;
        seal.0.state().check_after = Instant::now();
        seal.follow();
        wait_for("a check that passed never sealed it", || Seal::intact(&path).is_some());
    }

    #[test]
    fn a_whole_read_while_running_is_due_once_a_day() {
        let _damage = lock(&DAMAGE);
        let dir = tempfile::tempdir().unwrap();
        let store = DocsStore::open(dir.path()).unwrap();
        let path = store.path().to_owned();
        let wait = |checked_at| {
            Seal::new(&path, None, checked_at, false).0.state().check_after - Instant::now()
        };
        let now = crate::store::now_millis();
        assert!(wait(now) > CHECK_EVERY - CHECK_AFTER_OPEN);
        assert!(wait(now - 2 * CHECK_EVERY.as_millis() as i64) <= CHECK_AFTER_OPEN);

        let seal = Seal::new(&path, None, 0, false);
        seal.0.state().check_after = Instant::now();
        seal.follow();
        wait_for("the check never ran", || seal.0.state().checked_at >= now);
        assert!(!marker_path(&path).exists());
        assert!(seal.0.state().check_after > Instant::now() + CHECK_EVERY / 2);
    }

    #[test]
    fn writes_until_killed() {
        let Ok(dir) = std::env::var(KILLED_STORE) else { return };
        let store = DocsStore::open(&dir).unwrap();
        for i in 0u64.. {
            store.save_snapshot(&format!("chat-{}", i % 40), &vec![i as u8; 40_000]).unwrap();
            store.enqueue_chat_update("streaming", &format!("batch-{i}"), &[1; 300]).unwrap();
            std::fs::write(Path::new(&dir).join("written"), i.to_string()).unwrap();
        }
    }

    #[test]
    fn a_killed_process_leaves_a_store_that_opens_without_loss() {
        let mut sealed = 0;
        const KILLS: usize = 8;
        for kill in 0..KILLS {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("docs.sqlite3");
            let written = || -> u64 {
                std::fs::read_to_string(dir.path().join("written"))
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0)
            };
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "store_recovery::tests::writes_until_killed", "--test-threads=1"])
                .env(KILLED_STORE, dir.path())
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            wait_for("the child never wrote", || written() > 300);
            std::thread::sleep(Duration::from_millis(kill as u64 * 3));
            child.kill().unwrap();
            child.wait().unwrap();

            let last = written();
            sealed += usize::from(Seal::intact(&path).is_some());
            let store = DocsStore::open(dir.path()).unwrap();
            assert!(store.recovery().is_none());
            let pending = store.pending_chat_updates("streaming").unwrap();
            assert!(pending.len() as u64 > last, "{} rows of {last}", pending.len());
        }
        eprintln!("{sealed} of {KILLS} killed stores opened without a whole read");
        assert!(sealed > 0, "a kill between two folds must not cost a whole read");
    }
}
