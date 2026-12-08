use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{live, preview};

fn record() -> Option<PathBuf> {
    zgx_script::app_data_dir(crate::APP_ID).map(|d| d.join("template-trust").join("custom-interface"))
}

fn born(dir: &Path) -> String {
    std::fs::metadata(dir)
        .and_then(|m| m.created())
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_default()
}

static REPLACED: Mutex<Option<PathBuf>> = Mutex::new(None);
static PUT_AWAY_AT_LAUNCH: AtomicBool = AtomicBool::new(false);

pub fn chosen() -> Option<PathBuf> {
    let text = std::fs::read_to_string(record()?).ok()?;
    let (path, was_born) = text.split_once('\n').unwrap_or((&text, ""));
    let dir = PathBuf::from(path);
    if !dir.join("app.luau").is_file() {
        return None;
    }
    // A folder deleted and made again at the same path is not the one the person chose.
    if born(&dir) != was_born {
        if choose(None).is_ok() {
            *REPLACED.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir);
        }
        return None;
    }
    Some(dir)
}

pub fn take_replaced() -> Option<PathBuf> {
    REPLACED.lock().unwrap_or_else(|p| p.into_inner()).take()
}

pub fn put_away_at_launch() {
    if chosen().is_some() && choose(None).is_ok() {
        PUT_AWAY_AT_LAUNCH.store(true, Ordering::Relaxed);
    }
}

pub fn put_away_at_launch_taken() -> bool {
    PUT_AWAY_AT_LAUNCH.swap(false, Ordering::Relaxed)
}

pub fn running() -> Option<PathBuf> {
    chosen().filter(|_| !preview::safe())
}

pub fn ui() -> PathBuf {
    running().unwrap_or_else(crate::ui_dir)
}

pub fn find(folder: &Path) -> Option<PathBuf> {
    [folder.to_path_buf(), folder.join("ui"), folder.join("apps").join("zgx").join("ui")]
        .into_iter()
        .find(|dir| dir.join("app.luau").is_file())
        .and_then(|dir| std::fs::canonicalize(dir).ok())
}

pub fn choose(dir: Option<&Path>) -> std::io::Result<()> {
    let Some(path) = record() else { return Ok(()) };
    match dir {
        Some(dir) => live::put(&path, format!("{}\n{}", dir.to_string_lossy(), born(dir)).as_bytes()).map(|_| ()),
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

thread_local! {
    static SHOWN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static HEARD: RefCell<Vec<Box<dyn Fn()>>> = RefCell::default();
}

pub fn shown() -> Option<PathBuf> {
    SHOWN.with(|s| s.borrow().clone())
}

pub fn tell(now: Option<PathBuf>) {
    if SHOWN.with(|s| s.replace(now.clone())) == now {
        return;
    }
    HEARD.with(|h| h.borrow().iter().for_each(|f| f()));
}

pub fn on_change(f: impl Fn() + 'static) {
    HEARD.with(|h| h.borrow_mut().push(Box::new(f)));
}
