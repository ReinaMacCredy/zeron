use std::io::Write;
use std::path::{Component, Path, PathBuf};

use zeron_proto::{
    ClaudeMemoryAction, ClaudeMemoryListing, ClaudeMemoryNote, ClaudeMemoryOutcome,
    ClaudeMemoryRequest, ClaudeMemoryStatus,
};

use crate::workspace_files::{
    TempFileGuard, atomic_replace, hash_bytes, same_file_revision, sync_parent_directory,
};

const INDEX: &str = "MEMORY.md";
const MAX_BYTES: u64 = 256 * 1024;

enum Current {
    Missing,
    File(std::fs::Metadata, Vec<u8>),
}

pub(crate) fn answer(
    folder: Option<&str>,
    home: Option<&str>,
    request: &ClaudeMemoryRequest,
) -> Result<serde_json::Value, String> {
    let reply = match (request.action, folder) {
        (ClaudeMemoryAction::List, None) => serde_json::to_value(ClaudeMemoryListing::default()),
        (ClaudeMemoryAction::List, Some(folder)) => serde_json::to_value(list(folder, home)?),
        (_, None) => {
            return Err(
                "This chat's Claude Code hasn't said where it keeps its memory yet.".into(),
            );
        }
        (action, Some(folder)) => {
            let name = request
                .name
                .as_deref()
                .ok_or("`name`: the note's file name")?;
            let expected = || {
                request
                    .expected_hash
                    .as_deref()
                    .ok_or("`expectedHash`: the note's hash when it was read")
            };
            let outcome = match action {
                ClaudeMemoryAction::Write => {
                    let body = request
                        .body
                        .as_deref()
                        .ok_or("`body`: the note's new text")?;
                    write(folder, home, name, body, expected()?)?
                }
                ClaudeMemoryAction::Delete => delete(folder, home, name, expected()?)?,
                _ => read(folder, home, name)?,
            };
            serde_json::to_value(outcome)
        }
    };
    reply.map_err(|error| error.to_string())
}

pub(crate) fn list(folder: &str, home: Option<&str>) -> Result<ClaudeMemoryListing, String> {
    let shown = folder.trim_end_matches('/');
    let mut listing = ClaudeMemoryListing {
        folder: Some(zeron_proto::claude_panel::tilde(shown, home)),
        notes: Vec::new(),
    };
    let Some(dir) = dir_of(folder)? else {
        return Ok(listing);
    };
    let titles = index_titles(&dir);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir)
        .map_err(|error| error.to_string())?
        .flatten()
    {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_file = std::fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_file());
        if is_file && note_path(&dir, &name).is_ok() {
            names.push(name);
        }
    }
    let rank = |name: &str| {
        titles
            .iter()
            .position(|(target, _)| target == name)
            .unwrap_or(usize::MAX)
    };
    names.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    for name in names {
        let found = current(&dir.join(&name)).ok();
        let mut listed = note(shown, home, &name, &titles, found.as_ref());
        listed.body = None;
        listing.notes.push(listed);
    }
    Ok(listing)
}

pub(crate) fn read(
    folder: &str,
    home: Option<&str>,
    name: &str,
) -> Result<ClaudeMemoryOutcome, String> {
    let dir = existing_dir(folder)?;
    let path = note_path(&dir, name)?;
    Ok(match current(&path)? {
        Current::Missing => outcome(ClaudeMemoryStatus::Missing, None),
        found => outcome(
            ClaudeMemoryStatus::Read,
            Some(note(folder, home, name, &index_titles(&dir), Some(&found))),
        ),
    })
}

pub(crate) fn write(
    folder: &str,
    home: Option<&str>,
    name: &str,
    body: &str,
    expected: &str,
) -> Result<ClaudeMemoryOutcome, String> {
    let dir = existing_dir(folder)?;
    let path = note_path(&dir, name)?;
    if body.len() as u64 > MAX_BYTES {
        return Err(format!("A note holds at most {} KB.", MAX_BYTES / 1024));
    }
    let found = current(&path)?;
    let Current::File(meta, bytes) = &found else {
        return Ok(outcome(ClaudeMemoryStatus::Missing, None));
    };
    let titles = index_titles(&dir);
    if hash_bytes(bytes) != expected {
        return Ok(outcome(
            ClaudeMemoryStatus::Changed,
            Some(note(folder, home, name, &titles, Some(&found))),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("{name} isn't text, so it can't be edited here."))?;
    let next = compose(text, body);
    let replaced = replace(&dir, &path, meta, expected, next.as_bytes())?;
    let now = current(&path)?;
    if let Current::Missing = now {
        return Ok(outcome(ClaudeMemoryStatus::Missing, None));
    }
    let status = if replaced {
        ClaudeMemoryStatus::Written
    } else {
        ClaudeMemoryStatus::Changed
    };
    Ok(outcome(
        status,
        Some(note(folder, home, name, &titles, Some(&now))),
    ))
}

pub(crate) fn delete(
    folder: &str,
    home: Option<&str>,
    name: &str,
    expected: &str,
) -> Result<ClaudeMemoryOutcome, String> {
    let dir = existing_dir(folder)?;
    let path = note_path(&dir, name)?;
    let found = current(&path)?;
    let Current::File(_, bytes) = &found else {
        return Ok(outcome(ClaudeMemoryStatus::Missing, None));
    };
    if hash_bytes(bytes) != expected {
        return Ok(outcome(
            ClaudeMemoryStatus::Changed,
            Some(note(folder, home, name, &index_titles(&dir), Some(&found))),
        ));
    }
    let index = dir.join(INDEX);
    if let Current::File(meta, bytes) = current(&index)? {
        let kept = without_links(&bytes, name);
        if kept.len() != bytes.len() && !replace(&dir, &index, &meta, &hash_bytes(&bytes), &kept)? {
            return Err(format!(
                "{INDEX} changed while the note was being deleted. Try again."
            ));
        }
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    sync_parent_directory(&dir);
    Ok(outcome(ClaudeMemoryStatus::Deleted, None))
}

fn outcome(status: ClaudeMemoryStatus, note: Option<ClaudeMemoryNote>) -> ClaudeMemoryOutcome {
    ClaudeMemoryOutcome { status, note }
}

fn dir_of(folder: &str) -> Result<Option<PathBuf>, String> {
    let path = Path::new(folder);
    if !path.is_absolute() {
        return Err(format!("{folder} isn't a full path."));
    }
    match std::fs::canonicalize(path) {
        Ok(dir) if dir.is_dir() => Ok(Some(dir)),
        Ok(_) => Err(format!("{folder} isn't a folder.")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn existing_dir(folder: &str) -> Result<PathBuf, String> {
    dir_of(folder)?.ok_or_else(|| format!("{folder} doesn't exist."))
}

fn note_path(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let mut parts = Path::new(name).components();
    let single = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    if !single
        || name.contains(['/', '\\', '\0'])
        || name.starts_with('.')
        || !name.ends_with(".md")
        || name.len() <= ".md".len()
    {
        return Err(format!(
            "`{name}` isn't a note: a note is a .md file right in the memory folder."
        ));
    }
    if name.eq_ignore_ascii_case(INDEX) {
        return Err(format!("{INDEX} is the index of the notes, not a note."));
    }
    let path = dir.join(name);
    if path.parent() != Some(dir) {
        return Err(format!("`{name}` isn't inside the memory folder."));
    }
    Ok(path)
}

fn current(path: &Path) -> Result<Current, String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Current::Missing),
        Err(error) => return Err(error.to_string()),
    };
    if meta.file_type().is_symlink() {
        return Err(format!("{name} is a link, and links aren't followed."));
    }
    if !meta.is_file() {
        return Err(format!("{name} isn't a file."));
    }
    if meta.len() > MAX_BYTES {
        return Err(format!("{name} is over {} KB.", MAX_BYTES / 1024));
    }
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let after = std::fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if !same_file_revision(&meta, &after) || bytes.len() as u64 != after.len() {
        return Err(format!("{name} changed while it was read. Try again."));
    }
    Ok(Current::File(after, bytes))
}

fn replace(
    dir: &Path,
    path: &Path,
    meta: &std::fs::Metadata,
    expected: &str,
    next: &[u8],
) -> Result<bool, String> {
    let io = |error: std::io::Error| error.to_string();
    let temp = dir.join(format!(".zeron-memory-{}.tmp", uuid::Uuid::new_v4()));
    let mut guard = TempFileGuard::new(temp.clone());
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io)?;
    std::fs::set_permissions(&temp, meta.permissions()).map_err(io)?;
    file.write_all(next)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
        .map_err(io)?;
    match current(path)? {
        Current::File(after, bytes)
            if hash_bytes(&bytes) == expected && same_file_revision(meta, &after) => {}
        _ => return Ok(false),
    }
    atomic_replace(&temp, path).map_err(io)?;
    guard.disarm();
    sync_parent_directory(dir);
    Ok(true)
}

fn split(text: &str) -> (&str, &str, &str) {
    let mut head = 0;
    if let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    {
        let mut at = text.len() - rest.len();
        for line in rest.split_inclusive('\n') {
            at += line.len();
            if line.trim_end_matches(['\r', '\n']) == "---" {
                head = at;
                break;
            }
        }
    }
    if head > 0 {
        loop {
            let rest = &text[head..];
            if rest.starts_with("\r\n") {
                head += 2;
            } else if rest.starts_with('\n') {
                head += 1;
            } else {
                break;
            }
        }
    }
    let rest = &text[head..];
    let body = rest.trim_end_matches(['\r', '\n']);
    (&text[..head], body, &rest[body.len()..])
}

fn compose(text: &str, body: &str) -> String {
    let (head, _, tail) = split(text);
    let body = body.trim_end_matches(['\r', '\n']);
    let gap = if !head.is_empty() && !head.ends_with('\n') && !body.is_empty() {
        "\n"
    } else {
        ""
    };
    format!("{head}{gap}{body}{tail}")
}

fn description(head: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let value = line.strip_prefix("description:")?.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value)
            .trim();
        (!value.is_empty()).then(|| value.to_owned())
    })
}

fn note(
    folder: &str,
    home: Option<&str>,
    name: &str,
    titles: &[(String, String)],
    found: Option<&Current>,
) -> ClaudeMemoryNote {
    let file = match found {
        Some(Current::File(meta, bytes)) => Some((meta, std::str::from_utf8(bytes).ok(), bytes)),
        _ => None,
    };
    let text = file.and_then(|(_, text, _)| text);
    let title = titles
        .iter()
        .find(|(target, _)| target == name)
        .map(|(_, title)| title.clone())
        .or_else(|| text.and_then(|t| description(split(t).0)))
        .unwrap_or_else(|| name.to_owned());
    ClaudeMemoryNote {
        name: name.to_owned(),
        title,
        path: zeron_proto::claude_panel::tilde(
            &format!("{}/{name}", folder.trim_end_matches('/')),
            home,
        ),
        modified_ms: file
            .and_then(|(meta, _, _)| meta.modified().ok())
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|at| at.as_millis() as i64),
        body: text.map(|t| split(t).1.to_owned()),
        hash: text.and(file).map(|(_, _, bytes)| hash_bytes(bytes)),
    }
}

fn links(line: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find("](") else {
            break;
        };
        let target = &after[close + 2..];
        let Some(end) = target.find(')') else {
            break;
        };
        out.push((after[..close].trim(), link_target(&target[..end])));
        rest = &target[end + 1..];
    }
    out
}

fn link_target(raw: &str) -> &str {
    let raw = raw.split_whitespace().next().unwrap_or_default();
    let raw = raw.trim_start_matches('<').trim_end_matches('>');
    raw.strip_prefix("./").unwrap_or(raw)
}

fn index_titles(dir: &Path) -> Vec<(String, String)> {
    let Ok(Current::File(_, bytes)) = current(&dir.join(INDEX)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        for (title, target) in links(line) {
            if !title.is_empty() && !out.iter().any(|(seen, _)| seen == target) {
                out.push((target.to_owned(), title.to_owned()));
            }
        }
    }
    out
}

fn without_links(index: &[u8], name: &str) -> Vec<u8> {
    index
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| {
            !links(&String::from_utf8_lossy(line))
                .iter()
                .any(|(_, target)| *target == name)
        })
        .flatten()
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\r\nname: prices\r\ndescription: \"Prices are stored in cents\"\r\ntype: project\r\n---\r\n\r\nPrices are integers in cents.\r\nConvert at the edge.\r\n";

    fn folder() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let memory = dir.path().join("memory");
        std::fs::create_dir(&memory).unwrap();
        let folder = format!("{}/", memory.display());
        (dir, folder)
    }

    fn hash_of(path: &Path) -> String {
        hash_bytes(&std::fs::read(path).unwrap())
    }

    #[test]
    fn notes_stay_plain_md_files_inside_the_folder() {
        let (dir, folder) = folder();
        let memory = Path::new(&folder);
        std::fs::write(memory.join("kept.md"), NOTE).unwrap();
        std::fs::write(dir.path().join("outside.md"), "secret").unwrap();
        std::fs::write(memory.join("notes.txt"), "text").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("outside.md"), memory.join("linked.md"))
            .unwrap();
        let hash = hash_of(&memory.join("kept.md"));
        for bad in [
            "sub/kept.md",
            "../outside.md",
            "..",
            "/etc/hosts.md",
            "notes.txt",
            ".hidden.md",
            "MEMORY.md",
            "memory.md",
            ".md",
            "a\\b.md",
        ] {
            assert!(read(&folder, None, bad).is_err(), "read {bad}");
            assert!(
                write(&folder, None, bad, "x", &hash).is_err(),
                "write {bad}"
            );
            assert!(delete(&folder, None, bad, &hash).is_err(), "delete {bad}");
        }
        #[cfg(unix)]
        {
            let linked = hash_of(&dir.path().join("outside.md"));
            assert!(read(&folder, None, "linked.md").is_err());
            assert!(write(&folder, None, "linked.md", "x", &linked).is_err());
            assert!(delete(&folder, None, "linked.md", &linked).is_err());
            assert!(memory.join("linked.md").symlink_metadata().is_ok());
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join("outside.md")).unwrap(),
            "secret"
        );
        let listed = list(&folder, None).unwrap();
        let names: Vec<&str> = listed.notes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["kept.md"]);
        assert_eq!(listed.notes[0].body, None);
        assert_eq!(listed.notes[0].hash.as_deref(), Some(hash.as_str()));
        assert!(
            answer(
                None,
                None,
                &ClaudeMemoryRequest {
                    chat_id: "c".into(),
                    action: ClaudeMemoryAction::Read,
                    name: Some("kept.md".into()),
                    body: None,
                    expected_hash: None,
                }
            )
            .is_err()
        );
    }

    #[test]
    fn a_body_edit_keeps_the_frontmatter_and_the_rest_byte_identical() {
        let (_dir, folder) = folder();
        let path = Path::new(&folder).join("prices.md");
        std::fs::write(&path, NOTE).unwrap();
        let read_back = read(&folder, Some("/nowhere"), "prices.md").unwrap();
        let note = read_back.note.unwrap();
        assert_eq!(
            note.body.as_deref(),
            Some("Prices are integers in cents.\r\nConvert at the edge.")
        );
        assert_eq!(note.title, "Prices are stored in cents");

        let same = write(
            &folder,
            None,
            "prices.md",
            note.body.as_deref().unwrap(),
            note.hash.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(same.status, ClaudeMemoryStatus::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), NOTE);

        let hash = hash_of(&path);
        let wrote = write(&folder, None, "prices.md", "Prices are cents.\n", &hash).unwrap();
        assert_eq!(wrote.status, ClaudeMemoryStatus::Written);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "---\r\nname: prices\r\ndescription: \"Prices are stored in cents\"\r\ntype: project\r\n---\r\n\r\nPrices are cents.\r\n"
        );
        assert_eq!(wrote.note.unwrap().hash.unwrap(), hash_of(&path));

        let before = std::fs::read(&path).unwrap();
        let stale = write(&folder, None, "prices.md", "Older text.", &hash).unwrap();
        assert_eq!(stale.status, ClaudeMemoryStatus::Changed);
        assert_eq!(
            stale.note.unwrap().body.as_deref(),
            Some("Prices are cents.")
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        std::fs::write(Path::new(&folder).join("bare.md"), "No frontmatter.\n\n").unwrap();
        let bare = hash_of(&Path::new(&folder).join("bare.md"));
        write(&folder, None, "bare.md", "Changed.", &bare).unwrap();
        assert_eq!(
            std::fs::read_to_string(Path::new(&folder).join("bare.md")).unwrap(),
            "Changed.\n\n"
        );
        let gone = write(&folder, None, "missing.md", "x", &bare).unwrap();
        assert_eq!(gone.status, ClaudeMemoryStatus::Missing);
    }

    #[test]
    fn a_delete_removes_the_note_and_exactly_its_line_of_the_index() {
        let (_dir, folder) = folder();
        let memory = Path::new(&folder);
        let index = "# Memory\n\n- [Prices are stored in cents](prices.md) — integers\r\n- [Tests use the fake payment server](./fake-payments.md)\n- [Product images](product-images.md)";
        std::fs::write(memory.join(INDEX), index).unwrap();
        std::fs::write(memory.join("prices.md"), NOTE).unwrap();
        std::fs::write(
            memory.join("fake-payments.md"),
            "---\ndescription: fake server\n---\nmake dev starts it.\n",
        )
        .unwrap();
        std::fs::write(memory.join("product-images.md"), "In the bucket.\n").unwrap();
        std::fs::write(
            memory.join("loose.md"),
            "---\ndescription: Not in the index\n---\nx\n",
        )
        .unwrap();

        let listed = list(&folder, None).unwrap();
        let titles: Vec<(&str, &str)> = listed
            .notes
            .iter()
            .map(|n| (n.name.as_str(), n.title.as_str()))
            .collect();
        assert_eq!(
            titles,
            [
                ("prices.md", "Prices are stored in cents"),
                ("fake-payments.md", "Tests use the fake payment server"),
                ("product-images.md", "Product images"),
                ("loose.md", "Not in the index"),
            ]
        );

        let hash = hash_of(&memory.join("fake-payments.md"));
        let wrong = delete(&folder, None, "fake-payments.md", "stale").unwrap();
        assert_eq!(wrong.status, ClaudeMemoryStatus::Changed);
        assert!(memory.join("fake-payments.md").exists());
        assert_eq!(std::fs::read_to_string(memory.join(INDEX)).unwrap(), index);

        let deleted = delete(&folder, None, "fake-payments.md", &hash).unwrap();
        assert_eq!(deleted.status, ClaudeMemoryStatus::Deleted);
        assert!(!memory.join("fake-payments.md").exists());
        assert_eq!(
            std::fs::read_to_string(memory.join(INDEX)).unwrap(),
            "# Memory\n\n- [Prices are stored in cents](prices.md) — integers\r\n- [Product images](product-images.md)"
        );

        let loose = hash_of(&memory.join("loose.md"));
        delete(&folder, None, "loose.md", &loose).unwrap();
        assert!(!memory.join("loose.md").exists());
        assert_eq!(
            std::fs::read_to_string(memory.join(INDEX)).unwrap(),
            "# Memory\n\n- [Prices are stored in cents](prices.md) — integers\r\n- [Product images](product-images.md)"
        );
        let files: Vec<String> = std::fs::read_dir(memory)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(files.is_empty(), "{files:?}");
    }

    #[test]
    fn a_folder_not_made_yet_lists_no_notes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = format!("{}/memory/", dir.path().display());
        let listed = list(&folder, Some(&dir.path().display().to_string())).unwrap();
        assert_eq!(listed.folder.as_deref(), Some("~/memory"));
        assert!(listed.notes.is_empty());
        assert!(list("relative/memory/", None).is_err());
    }
}
