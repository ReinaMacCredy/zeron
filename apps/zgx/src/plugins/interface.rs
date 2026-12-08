use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use super::{live, preview};

fn record() -> Option<PathBuf> {
    zgx_script::app_data_dir(crate::APP_ID).map(|d| d.join("template-trust").join("custom-interface"))
}

pub fn chosen() -> Option<PathBuf> {
    let text = std::fs::read_to_string(record()?).ok()?;
    let dir = PathBuf::from(text.trim_end_matches('\n'));
    dir.join("app.luau").is_file().then_some(dir)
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
        Some(dir) => live::put(&path, dir.to_string_lossy().as_bytes()).map(|_| ()),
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
