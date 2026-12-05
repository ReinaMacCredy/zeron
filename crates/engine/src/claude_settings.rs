use std::io::Write;
use std::path::{Path, PathBuf};

use zeron_proto::{
    ClaudeSettingsAction, ClaudeSettingsFile, ClaudeSettingsRequest, ClaudeSettingsStatus,
};

use zeron_proto::WorkspaceLineEnding;

use crate::workspace_files::{
    TempFileGuard, atomic_replace, detect_line_ending, hash_bytes, sync_parent_directory,
};

const MAX_BYTES: u64 = 1024 * 1024;

enum Found {
    Missing,
    File {
        target: PathBuf,
        permissions: std::fs::Permissions,
        bytes: Vec<u8>,
    },
}

pub(crate) fn answer(
    path: &Path,
    home: Option<&str>,
    request: &ClaudeSettingsRequest,
) -> Result<ClaudeSettingsFile, String> {
    match request.action {
        ClaudeSettingsAction::Read => Ok(read(path, home)),
        ClaudeSettingsAction::Write => {
            let text = request
                .text
                .as_deref()
                .ok_or("`text`: the settings to write")?;
            write(path, home, text, request.expected_hash.as_deref())
        }
    }
}

pub(crate) fn read(path: &Path, home: Option<&str>) -> ClaudeSettingsFile {
    let shown = shown(path, home);
    match found(path) {
        Ok(found) => match reply(ClaudeSettingsStatus::Read, &shown, &found) {
            Ok(reply) => reply,
            Err(reason) => unreadable(&shown, reason),
        },
        Err(reason) => unreadable(&shown, reason),
    }
}

pub(crate) fn write(
    path: &Path,
    home: Option<&str>,
    text: &str,
    expected: Option<&str>,
) -> Result<ClaudeSettingsFile, String> {
    match prepare(path, home, text, expected)? {
        Step::Done(reply) => Ok(reply),
        Step::Ready(prepared) => commit(path, prepared),
    }
}

enum Step {
    Done(ClaudeSettingsFile),
    Ready(Prepared),
}

struct Prepared {
    shown: String,
    target: PathBuf,
    temp: PathBuf,
    guard: TempFileGuard,
    text: String,
    hash: String,
    expected: Option<String>,
}

static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn prepare(
    path: &Path,
    home: Option<&str>,
    text: &str,
    expected: Option<&str>,
) -> Result<Step, String> {
    if text.len() as u64 > MAX_BYTES {
        return Err(format!(
            "Nothing was saved: settings.json would be over {} MB.",
            MAX_BYTES / (1024 * 1024)
        ));
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Object(_)) => {}
        Ok(_) => return Err("Nothing was saved: settings.json must be a JSON object.".into()),
        Err(error) => {
            return Err(format!(
                "Nothing was saved: settings.json isn't valid JSON ({error})."
            ));
        }
    }
    let expected = expected.filter(|hash| !hash.is_empty());
    let shown = shown(path, home);
    let before = found(path)?;
    if stale(&before, expected) {
        return changed(&shown, &before).map(Step::Done);
    }
    let io = |error: std::io::Error| format!("settings.json wasn't saved: {error}");
    let (target, permissions, crlf) = match &before {
        Found::Missing => (path.to_path_buf(), None, false),
        Found::File {
            target,
            permissions,
            bytes,
        } => (
            target.clone(),
            Some(permissions.clone()),
            detect_line_ending(bytes) == WorkspaceLineEnding::Crlf,
        ),
    };
    if permissions.as_ref().is_some_and(read_only) {
        return Err("settings.json is read-only, so nothing was saved.".into());
    }
    let bytes = if crlf && !text.contains('\r') {
        text.replace('\n', "\r\n")
    } else {
        text.to_owned()
    };
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!(
            "Nothing was saved: settings.json would be over {} MB.",
            MAX_BYTES / (1024 * 1024)
        ));
    }
    let dir = target
        .parent()
        .ok_or("settings.json wasn't saved: it has no folder.")?;
    if permissions.is_none() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let temp = dir.join(format!(".settings.json.zeron-{}.tmp", uuid::Uuid::new_v4()));
    let guard = TempFileGuard::new(temp.clone());
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp).map_err(io)?;
    if let Some(permissions) = permissions {
        std::fs::set_permissions(&temp, permissions).map_err(io)?;
    }
    file.write_all(bytes.as_bytes())
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
        .map_err(io)?;
    Ok(Step::Ready(Prepared {
        shown,
        target,
        temp,
        guard,
        text: text.to_owned(),
        hash: hash_bytes(bytes.as_bytes()),
        expected: expected.map(str::to_owned),
    }))
}

fn commit(path: &Path, mut prepared: Prepared) -> Result<ClaudeSettingsFile, String> {
    let _one_at_a_time = WRITES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = found(path)?;
    let moved = match &now {
        Found::File { target, .. } => *target != prepared.target,
        Found::Missing => false,
    };
    if moved || stale(&now, prepared.expected.as_deref()) {
        return changed(&prepared.shown, &now);
    }
    atomic_replace(&prepared.temp, &prepared.target)
        .map_err(|error| format!("settings.json wasn't saved: {error}"))?;
    prepared.guard.disarm();
    if let Some(dir) = prepared.target.parent() {
        sync_parent_directory(dir);
    }
    Ok(ClaudeSettingsFile {
        status: ClaudeSettingsStatus::Written,
        path: prepared.shown,
        text: Some(prepared.text),
        hash: Some(prepared.hash),
        reason: None,
    })
}

fn read_only(permissions: &std::fs::Permissions) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.mode() & 0o200 == 0
    }
    #[cfg(not(unix))]
    {
        permissions.readonly()
    }
}

fn shown(path: &Path, home: Option<&str>) -> String {
    zeron_proto::claude_panel::tilde(&path.to_string_lossy(), home)
}

fn found(path: &Path) -> Result<Found, String> {
    let link = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return missing(path),
        Err(error) => return Err(format!("settings.json can't be read: {error}")),
    };
    let target = if link {
        std::fs::canonicalize(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "settings.json is a link to a file that doesn't exist.".to_owned()
            } else {
                format!("settings.json is a link that can't be followed: {error}")
            }
        })?
    } else {
        path.to_path_buf()
    };
    let bytes =
        zeron_harness::bounded_file::read(&target, MAX_BYTES).map_err(|error| {
            match error.kind() {
                std::io::ErrorKind::NotFound if link => {
                    "settings.json is a link to a file that doesn't exist.".to_owned()
                }
                std::io::ErrorKind::InvalidInput => {
                    "settings.json isn't a regular file.".to_owned()
                }
                std::io::ErrorKind::FileTooLarge => {
                    format!("settings.json is over {} MB.", MAX_BYTES / (1024 * 1024))
                }
                _ => format!("settings.json can't be read: {error}"),
            }
        })?;
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        return Err(
            "settings.json starts with a byte-order mark, which JSON doesn't allow; remove it in another editor to edit the file here."
                .into(),
        );
    }
    let permissions = std::fs::metadata(&target)
        .map_err(|error| format!("settings.json can't be read: {error}"))?
        .permissions();
    Ok(Found::File {
        target,
        permissions,
        bytes,
    })
}

fn missing(path: &Path) -> Result<Found, String> {
    for folder in path.ancestors().skip(1) {
        match std::fs::symlink_metadata(folder) {
            Ok(meta) if meta.file_type().is_symlink() => {
                if std::fs::metadata(folder).is_err() {
                    return Err(format!(
                        "{} is a link to a folder that doesn't exist.",
                        folder.display()
                    ));
                }
                break;
            }
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("settings.json can't be read: {error}")),
        }
    }
    Ok(Found::Missing)
}

fn stale(found: &Found, expected: Option<&str>) -> bool {
    match found {
        Found::Missing => expected.is_some(),
        Found::File { bytes, .. } => expected != Some(hash_bytes(bytes).as_str()),
    }
}

fn reply(
    status: ClaudeSettingsStatus,
    shown: &str,
    found: &Found,
) -> Result<ClaudeSettingsFile, String> {
    let (status, text, hash) = match found {
        Found::Missing if status == ClaudeSettingsStatus::Read => {
            (ClaudeSettingsStatus::Missing, None, None)
        }
        Found::Missing => (status, None, None),
        Found::File { bytes, .. } => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| "settings.json isn't UTF-8 text.".to_owned())?;
            let text = match detect_line_ending(bytes) {
                WorkspaceLineEnding::Crlf => text.replace("\r\n", "\n"),
                WorkspaceLineEnding::Mixed => {
                    return Err(
                        "settings.json mixes line endings, so it can't be edited here.".into(),
                    );
                }
                _ => text.to_owned(),
            };
            (status, Some(text), Some(hash_bytes(bytes)))
        }
    };
    Ok(ClaudeSettingsFile {
        status,
        path: shown.to_owned(),
        text,
        hash,
        reason: None,
    })
}

fn changed(shown: &str, found: &Found) -> Result<ClaudeSettingsFile, String> {
    reply(ClaudeSettingsStatus::Changed, shown, found)
}

fn unreadable(shown: &str, reason: String) -> ClaudeSettingsFile {
    ClaudeSettingsFile {
        status: ClaudeSettingsStatus::Unreadable,
        path: shown.to_owned(),
        text: None,
        hash: None,
        reason: Some(reason),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn a_link_stays_a_link_and_its_target_gets_exactly_the_text_in_its_own_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let dotfiles = tmp.path().join("dotfiles/claude");
        let config = tmp.path().join("home/.claude");
        std::fs::create_dir_all(&dotfiles).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let target = dotfiles.join("settings.json");
        std::fs::write(&target, b"{\"cleanupPeriodDays\": 30}\n").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = config.join("settings.json");
        let pointer = Path::new("../../dotfiles/claude/settings.json");
        std::os::unix::fs::symlink(pointer, &link).unwrap();
        let home = tmp.path().join("home");
        let loaded = read(&link, home.to_str());
        assert_eq!(loaded.status, ClaudeSettingsStatus::Read);
        assert_eq!(loaded.path, "~/.claude/settings.json");
        assert_eq!(
            loaded.text.as_deref(),
            Some("{\"cleanupPeriodDays\": 30}\n")
        );
        let text = "{\r\n  \"cleanupPeriodDays\":   90 ,\r\n  \"env\": {}\r\n}";
        let saved = write(&link, home.to_str(), text, loaded.hash.as_deref()).unwrap();
        assert_eq!(saved.status, ClaudeSettingsStatus::Written);
        assert_eq!(saved.hash, Some(hash_bytes(text.as_bytes())));
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_link(&link).unwrap(), pointer);
        assert_eq!(std::fs::read(&target).unwrap(), text.as_bytes());
        assert_eq!(mode(&target), 0o644);
        assert!(leftovers(&dotfiles).is_empty() && leftovers(&config).is_empty());
        let again = read(&link, home.to_str());
        assert_eq!(again.hash, saved.hash);
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        write(&link, None, "{}", again.hash.as_deref()).unwrap();
        assert_eq!(mode(&target), 0o600);
        assert_eq!(std::fs::read(&target).unwrap(), b"{}");
    }

    #[test]
    fn a_missing_file_is_created_0600_with_its_folder_and_a_stale_hash_writes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("cfg/.claude/settings.json");
        let missing = read(&path, None);
        assert_eq!(missing.status, ClaudeSettingsStatus::Missing);
        assert_eq!((missing.text, missing.hash), (None, None));
        let gone = write(&path, None, "{}", Some("abc")).unwrap();
        assert_eq!(gone.status, ClaudeSettingsStatus::Changed);
        assert_eq!(gone.hash, None);
        assert!(!path.exists());
        let made = write(&path, None, "{\"a\": 1}", None).unwrap();
        assert_eq!(made.status, ClaudeSettingsStatus::Written);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\": 1}");
        assert_eq!(mode(&path), 0o600);
        let unhashed = write(&path, None, "{\"b\": 2}", None).unwrap();
        assert_eq!(unhashed.status, ClaudeSettingsStatus::Changed);
        assert_eq!(unhashed.text.as_deref(), Some("{\"a\": 1}"));
        assert_eq!(unhashed.hash, made.hash);
        std::fs::write(&path, b"{\"a\": 2}").unwrap();
        let stale = write(&path, None, "{\"b\": 2}", made.hash.as_deref()).unwrap();
        assert_eq!(stale.status, ClaudeSettingsStatus::Changed);
        assert_eq!(stale.text.as_deref(), Some("{\"a\": 2}"));
        assert_eq!(stale.hash, Some(hash_bytes(b"{\"a\": 2}")));
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\": 2}");
        let kept = write(&path, None, "{\"b\": 2}", stale.hash.as_deref()).unwrap();
        assert_eq!(kept.status, ClaudeSettingsStatus::Written);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"b\": 2}");
        assert!(leftovers(path.parent().unwrap()).is_empty());
    }

    #[test]
    fn a_crlf_file_is_shown_with_lf_and_written_back_with_crlf_and_no_newline_added() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        let disk = b"{\r\n  \"a\": 1\r\n}";
        std::fs::write(&path, disk).unwrap();
        let shown = read(&path, None);
        assert_eq!(shown.text.as_deref(), Some("{\n  \"a\": 1\n}"));
        assert_eq!(shown.hash, Some(hash_bytes(disk)));
        let saved = write(&path, None, "{\n  \"a\": 2\n}", shown.hash.as_deref()).unwrap();
        assert_eq!(saved.status, ClaudeSettingsStatus::Written);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\r\n  \"a\": 2\r\n}");
        assert_eq!(saved.hash, Some(hash_bytes(b"{\r\n  \"a\": 2\r\n}")));
        assert_eq!(read(&path, None).hash, saved.hash);
        let lines = "\n".repeat(MAX_BYTES as usize / 2);
        let long = format!("{{{lines}\"a\": 3}}");
        assert!(long.len() as u64 <= MAX_BYTES);
        let refused = write(&path, None, &long, saved.hash.as_deref()).unwrap_err();
        assert!(refused.contains("over 1 MB"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), b"{\r\n  \"a\": 2\r\n}");
        std::fs::write(&path, b"{\r\n  \"a\": 1\n}").unwrap();
        let mixed = read(&path, None);
        assert_eq!(mixed.status, ClaudeSettingsStatus::Unreadable);
        assert!(mixed.reason.unwrap().contains("line endings"));
    }

    #[test]
    fn only_a_json_object_is_written() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let hash = hash_bytes(b"{}");
        for text in ["[]", "1", "\"x\"", "null", "{", "{} {}", ""] {
            let refused = write(&path, None, text, Some(&hash)).unwrap_err();
            assert!(
                refused.starts_with("Nothing was saved"),
                "{text}: {refused}"
            );
        }
        let big = format!("{{\"a\": \"{}\"}}", "x".repeat(MAX_BYTES as usize));
        assert!(write(&path, None, &big, Some(&hash)).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        assert!(leftovers(tmp.path()).is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_shown_says_why_and_a_dangling_link_is_never_written() {
        let tmp = tempfile::tempdir().unwrap();
        let link = tmp.path().join("settings.json");
        let absent = tmp.path().join("dotfiles/settings.json");
        std::os::unix::fs::symlink(&absent, &link).unwrap();
        let dangling = read(&link, None);
        assert_eq!(dangling.status, ClaudeSettingsStatus::Unreadable);
        assert!(dangling.reason.unwrap().contains("doesn't exist"));
        assert!(write(&link, None, "{}", None).is_err());
        assert!(write(&link, None, "{}", Some("abc")).is_err());
        assert!(!absent.exists());
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let cases: [(&str, &dyn Fn(&Path)); 3] = [
            ("UTF-8", &|p| {
                std::fs::write(p, b"{\"a\": \"\xff\"}").unwrap()
            }),
            ("over", &|p| {
                std::fs::write(p, vec![b' '; MAX_BYTES as usize + 1]).unwrap()
            }),
            ("regular", &|p| std::fs::create_dir(p).unwrap()),
        ];
        for (word, make) in cases {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            make(&path);
            let shown = read(&path, None);
            assert_eq!(shown.status, ClaudeSettingsStatus::Unreadable, "{word}");
            assert!(shown.reason.as_deref().unwrap().contains(word), "{word}");
            assert_eq!(shown.text, None);
        }
    }
    #[test]
    fn the_hash_is_checked_again_right_before_the_rename() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        std::fs::write(&path, b"{}").unwrap();
        let hash = hash_bytes(b"{}");
        let Step::Ready(prepared) = prepare(&path, None, "{\"a\": 1}", Some(&hash)).unwrap() else {
            panic!("the first check passes");
        };
        std::fs::write(&path, b"{\"outside\": 1}").unwrap();
        let late = commit(&path, prepared).unwrap();
        assert_eq!(late.status, ClaudeSettingsStatus::Changed);
        assert_eq!(late.text.as_deref(), Some("{\"outside\": 1}"));
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"outside\": 1}");
        assert!(leftovers(tmp.path()).is_empty());
    }

    #[test]
    fn two_saves_from_the_same_hash_never_both_land() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        for round in 0..300 {
            std::fs::write(&path, b"{}").unwrap();
            let hash = hash_bytes(b"{}");
            let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
            let writers: Vec<_> = (0..2)
                .map(|n| {
                    let (path, hash, gate) = (path.clone(), hash.clone(), gate.clone());
                    std::thread::spawn(move || {
                        gate.wait();
                        write(&path, None, &format!("{{\"w\": {n}}}"), Some(&hash))
                            .unwrap()
                            .status
                    })
                })
                .collect();
            let written = writers
                .into_iter()
                .map(|w| w.join().unwrap())
                .filter(|status| *status == ClaudeSettingsStatus::Written)
                .count();
            assert_eq!(written, 1, "round {round}");
        }
        assert!(leftovers(tmp.path()).is_empty());
    }

    #[test]
    fn a_read_only_file_or_one_with_a_byte_order_mark_is_shown_or_refused_and_never_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        std::fs::write(&path, b"{\"a\": 1}").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let shown = read(&path, None);
        assert_eq!(shown.status, ClaudeSettingsStatus::Read);
        let refused = write(&path, None, "{\"a\": 2}", shown.hash.as_deref()).unwrap_err();
        assert!(refused.contains("read-only"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\": 1}");
        assert_eq!(mode(&path), 0o444);
        assert!(leftovers(tmp.path()).is_empty());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let bom = b"\xef\xbb\xbf{\"a\": 1}";
        std::fs::write(&path, bom).unwrap();
        let marked = read(&path, None);
        assert_eq!(marked.status, ClaudeSettingsStatus::Unreadable);
        assert!(marked.reason.unwrap().contains("byte-order mark"));
        let hash = hash_bytes(bom);
        assert!(write(&path, None, "{\"a\": 2}", Some(&hash)).is_err());
        assert!(write(&path, None, "{\"a\": 2}", None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bom);
    }

    #[test]
    fn a_config_folder_that_links_nowhere_is_unreadable_and_never_written() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let volume = tmp.path().join("volume/claude");
        std::os::unix::fs::symlink(&volume, home.join(".claude")).unwrap();
        let path = home.join(".claude/settings.json");
        let shown = read(&path, None);
        assert_eq!(shown.status, ClaudeSettingsStatus::Unreadable);
        assert!(shown.reason.unwrap().contains("doesn't exist"));
        assert!(write(&path, None, "{}", None).is_err());
        assert!(!volume.exists());
        let plain = tmp.path().join("cfg/.claude/settings.json");
        assert_eq!(read(&plain, None).status, ClaudeSettingsStatus::Missing);
    }
}
