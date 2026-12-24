//! Files of other devices on this one's disk: one seen before shows at once, also with no network.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{HostFile, Revision};
use crate::lock;

const BUDGET_BYTES: u64 = 150 << 20;

/// The first line of a kept file; its bytes follow.
#[derive(Serialize, Deserialize)]
struct Label {
    size: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reduced: bool,
}

pub(crate) struct Kept {
    dir: PathBuf,
    budget: u64,
    /// Signed out: a read that ends after it brings nothing back.
    closed: Mutex<bool>,
}

fn hex(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// The apps name their data folder alone. The system's cache folder, which no backup holds and the system may
/// empty, stands beside it: `Library/Caches` on iOS, `cache` on Android.
fn cache_folder(data_dir: &Path) -> PathBuf {
    data_dir
        .ancestors()
        .find_map(|dir| match dir.file_name()?.to_str()? {
            "Application Support" => Some(dir.with_file_name("Caches")),
            "files" => Some(dir.with_file_name("cache")),
            _ => None,
        })
        .unwrap_or_else(|| data_dir.to_path_buf())
}

impl Kept {
    pub(crate) fn open(data_dir: &Path, account: &str) -> Self {
        let root = cache_folder(data_dir).join("attachments");
        let dir = root.join(&hex(account)[..16]);
        for other in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            if other.path() != dir {
                let _ = std::fs::remove_dir_all(other.path());
            }
        }
        Self {
            dir,
            budget: BUDGET_BYTES,
            closed: Mutex::new(false),
        }
    }

    fn place(&self, name: &str) -> PathBuf {
        self.dir.join(hex(name))
    }

    pub(crate) fn get(&self, name: &str) -> Option<HostFile> {
        let place = self.place(name);
        let mut bytes = std::fs::read(&place).ok()?;
        let line = bytes.iter().position(|b| *b == b'\n')?;
        let label: Label = serde_json::from_slice(&bytes[..line]).ok()?;
        bytes.drain(..=line);
        if bytes.len() != label.size {
            return None;
        }
        if let Ok(file) = std::fs::File::options().append(true).open(&place) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(HostFile {
            bytes: bytes.into(),
            revision: label.revision.map_or(Revision::Final, Revision::At),
            reduced: label.reduced,
        })
    }

    pub(crate) fn put(&self, name: &str, file: &HostFile) {
        let revision = match &file.revision {
            Revision::Final => None,
            Revision::At(revision) => Some(revision.clone()),
            Revision::Unsaid => return,
        };
        let closed = lock(&self.closed);
        if *closed {
            return;
        }
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(&self.dir)?;
            let mut whole = serde_json::to_vec(&Label {
                size: file.bytes.len(),
                revision,
                reduced: file.reduced,
            })?;
            whole.push(b'\n');
            whole.extend_from_slice(&file.bytes);
            let part = self.dir.join("part");
            std::fs::write(&part, whole)?;
            std::fs::rename(part, self.place(name))?;
            self.make_room()
        };
        if let Err(err) = write() {
            tracing::warn!(error = %err, "a file read from another device was not kept");
        }
    }

    pub(crate) fn forget(&self, name: &str) {
        let _ = std::fs::remove_file(self.place(name));
    }

    /// The longest unseen go first.
    fn make_room(&self) -> std::io::Result<()> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&self.dir)?.flatten() {
            let meta = entry.metadata()?;
            files.push((meta.modified()?, meta.len(), entry.path()));
        }
        let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= self.budget {
                break;
            }
            std::fs::remove_file(path)?;
            total -= len;
        }
        Ok(())
    }

    pub(crate) fn clear(&self) {
        let mut closed = lock(&self.closed);
        *closed = true;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(len: usize) -> HostFile {
        HostFile {
            bytes: vec![b'\n'; len].into(),
            revision: Revision::At("r1".into()),
            reduced: true,
        }
    }

    #[test]
    fn the_longest_unseen_go_first_and_signing_out_takes_all() {
        let data = tempfile::tempdir().unwrap();
        let kept = Kept {
            budget: 800,
            ..Kept::open(data.path(), "ann@org")
        };
        for name in ["a", "b", "c"] {
            kept.put(name, &file(200));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            kept.get("a"),
            Some(file(200)),
            "seen again, so younger than b"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        kept.put("d", &file(200));
        assert_eq!(kept.get("b"), None);
        for name in ["a", "c", "d"] {
            assert_eq!(kept.get(name), Some(file(200)), "{name}");
        }

        let unsaid = HostFile {
            revision: Revision::Unsaid,
            ..file(1)
        };
        kept.put("e", &unsaid);
        assert_eq!(kept.get("e"), None);

        kept.clear();
        kept.put("late", &file(1));
        assert_eq!(
            std::fs::read_dir(data.path().join("attachments"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn another_account_finds_nothing_of_the_last() {
        let data = tempfile::tempdir().unwrap();
        Kept::open(data.path(), "ann@org").put("a", &file(1));
        Kept::open(data.path(), "bob@org");
        assert_eq!(Kept::open(data.path(), "ann@org").get("a"), None);
    }

    #[test]
    fn the_systems_cache_folder_stands_beside_the_apps_data() {
        for (data, cache) in [
            ("/c/Library/Application Support/core", "/c/Library/Caches"),
            (
                "/data/user/0/sh.zeron.android/files/core",
                "/data/user/0/sh.zeron.android/cache",
            ),
            ("/tmp/x", "/tmp/x"),
        ] {
            assert_eq!(cache_folder(Path::new(data)), Path::new(cache));
        }
    }
}
