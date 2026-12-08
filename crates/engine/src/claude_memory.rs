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

pub(crate) struct Place<'a> {
    pub folder: &'a str,
    pub config: Option<&'a str>,
    pub home: Option<&'a str>,
}

pub(crate) fn answer(
    place: Option<Place<'_>>,
    request: &ClaudeMemoryRequest,
) -> Result<serde_json::Value, String> {
    let reply = match (request.action, place) {
        (ClaudeMemoryAction::Count | ClaudeMemoryAction::List, None) => {
            serde_json::to_value(ClaudeMemoryListing::default())
        }
        (ClaudeMemoryAction::Count, Some(place)) => serde_json::to_value(count(&place)?),
        (ClaudeMemoryAction::List, Some(place)) => {
            serde_json::to_value(list(&place, request.query.as_deref())?)
        }
        (_, None) => {
            return Err(
                "This chat's Claude Code hasn't said where it keeps its memory yet.".into(),
            );
        }
        (action, Some(place)) => {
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
                    write(&place, name, body, expected()?)?
                }
                ClaudeMemoryAction::Delete => delete(&place, name, expected()?)?,
                _ => read(&place, name)?,
            };
            serde_json::to_value(outcome)
        }
    };
    reply.map_err(|error| error.to_string())
}

fn resolved(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(mut real) = std::fs::canonicalize(at) {
            for part in rest.iter().rev() {
                real.push(part);
            }
            return Some(real);
        }
        rest.push(at.file_name()?);
        at = at.parent()?;
    }
}

fn own(place: &Place<'_>) -> bool {
    let (Some(folder), Some(projects)) = (
        resolved(Path::new(place.folder)),
        place
            .config
            .and_then(|c| resolved(&Path::new(c).join("projects"))),
    ) else {
        return false;
    };
    let project = folder.parent();
    folder.file_name() == Some("memory".as_ref())
        && project.and_then(Path::file_name).is_some()
        && project.and_then(Path::parent) == Some(projects.as_path())
}

fn changeable(place: &Place<'_>) -> Result<(), String> {
    if own(place) {
        return Ok(());
    }
    Err(format!(
        "{} isn't Claude's own project memory, so its notes can't be changed here.",
        zeron_proto::claude_panel::tilde(place.folder.trim_end_matches('/'), place.home)
    ))
}

fn listing(place: &Place<'_>) -> ClaudeMemoryListing {
    ClaudeMemoryListing {
        folder: Some(zeron_proto::claude_panel::tilde(
            place.folder.trim_end_matches('/'),
            place.home,
        )),
        own: own(place),
        count: 0,
        notes: Vec::new(),
        query: None,
    }
}

fn note_names(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)
        .map_err(|error| error.to_string())?
        .flatten()
    {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_file = std::fs::symlink_metadata(entry.path()).is_ok_and(|meta| meta.is_file());
        if is_file && note_path(dir, &name).is_ok() {
            names.push(name);
        }
    }
    Ok(names)
}

pub(crate) fn count(place: &Place<'_>) -> Result<ClaudeMemoryListing, String> {
    let mut out = listing(place);
    if let Some(dir) = dir_of(place.folder)? {
        out.count = note_names(&dir)?.len();
    }
    Ok(out)
}

pub(crate) fn list(place: &Place<'_>, query: Option<&str>) -> Result<ClaudeMemoryListing, String> {
    let mut out = listing(place);
    out.query = query.map(str::to_owned);
    let terms: Vec<String> = query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let Some(dir) = dir_of(place.folder)? else {
        return Ok(out);
    };
    let titles = index_titles(&dir);
    let mut names = note_names(&dir)?;
    let rank = |name: &str| {
        titles
            .iter()
            .position(|(target, _)| target == name)
            .unwrap_or(usize::MAX)
    };
    names.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    out.count = names.len();
    for name in names {
        let found = current(&dir.join(&name)).ok();
        let mut listed = note(place, &name, &titles, found.as_ref());
        if !terms.is_empty() {
            let text = format!(
                "{}\n{}\n{}",
                listed.title,
                listed.name,
                listed.body.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            if !terms.iter().all(|term| text.contains(term.as_str())) {
                continue;
            }
        }
        listed.body = None;
        out.notes.push(listed);
    }
    Ok(out)
}

pub(crate) fn read(place: &Place<'_>, name: &str) -> Result<ClaudeMemoryOutcome, String> {
    let dir = existing_dir(place.folder)?;
    let path = note_path(&dir, name)?;
    Ok(match current(&path)? {
        Current::Missing => outcome(ClaudeMemoryStatus::Missing, None),
        found => outcome(
            ClaudeMemoryStatus::Read,
            Some(note(place, name, &index_titles(&dir), Some(&found))),
        ),
    })
}

pub(crate) fn write(
    place: &Place<'_>,
    name: &str,
    body: &str,
    expected: &str,
) -> Result<ClaudeMemoryOutcome, String> {
    changeable(place)?;
    let dir = existing_dir(place.folder)?;
    let path = note_path(&dir, name)?;
    let found = current(&path)?;
    let Current::File(meta, bytes) = &found else {
        return Ok(outcome(ClaudeMemoryStatus::Missing, None));
    };
    let titles = index_titles(&dir);
    if hash_bytes(bytes) != expected {
        return Ok(outcome(
            ClaudeMemoryStatus::Changed,
            Some(note(place, name, &titles, Some(&found))),
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| format!("{name} isn't text, so it can't be edited here."))?;
    let next = compose(text, body);
    if next.len() as u64 > MAX_BYTES {
        return Err(format!(
            "Nothing was saved: with its header the note would be over {} KB. Shorten it first.",
            MAX_BYTES / 1024
        ));
    }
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
        Some(note(place, name, &titles, Some(&now))),
    ))
}

pub(crate) fn delete(
    place: &Place<'_>,
    name: &str,
    expected: &str,
) -> Result<ClaudeMemoryOutcome, String> {
    changeable(place)?;
    let dir = existing_dir(place.folder)?;
    let path = note_path(&dir, name)?;
    let found = current(&path)?;
    let Current::File(meta, bytes) = &found else {
        return Ok(outcome(ClaudeMemoryStatus::Missing, None));
    };
    if hash_bytes(bytes) != expected {
        return Ok(outcome(
            ClaudeMemoryStatus::Changed,
            Some(note(place, name, &index_titles(&dir), Some(&found))),
        ));
    }
    let index = dir.join(INDEX);
    let unreadable = |why: String| {
        format!("{name} wasn't deleted: its line in {INDEX} can't be removed, because {why}")
    };
    let mut rewritten = None;
    if let Current::File(index_meta, old) = current(&index).map_err(unreadable)? {
        let kept = without_links(&old, name);
        if kept.len() != old.len() {
            if !replace(&dir, &index, &index_meta, &hash_bytes(&old), &kept)? {
                return Err(format!(
                    "{name} wasn't deleted: {INDEX} changed meanwhile. Try again."
                ));
            }
            rewritten = Some((old, kept));
        }
    }
    let restored = || match &rewritten {
        Some((old, kept)) => put_back(&dir, &index, old, kept),
        None => true,
    };
    let kept = |status: ClaudeMemoryStatus, found: Option<&Current>| {
        let unlisted = !restored();
        let mut out = outcome(status, Some(note(place, name, &index_titles(&dir), found)));
        out.unlisted = unlisted;
        out
    };
    let unlisted = |error: String| {
        if restored() {
            error
        } else {
            format!("{error} {name} was kept, and it is no longer listed in {INDEX}.")
        }
    };
    match unchanged(&path, meta, expected) {
        Ok(None) => {}
        Ok(Some(Current::Missing)) => return Ok(outcome(ClaudeMemoryStatus::Deleted, None)),
        Ok(Some(found)) => return Ok(kept(ClaudeMemoryStatus::Changed, Some(&found))),
        Err(error) => return Err(unlisted(error)),
    }
    if let Err(error) = std::fs::remove_file(&path) {
        if error.kind() == std::io::ErrorKind::NotFound {
            return Ok(outcome(ClaudeMemoryStatus::Deleted, None));
        }
        let out = kept(ClaudeMemoryStatus::Kept, current(&path).ok().as_ref());
        return if out.unlisted {
            Ok(out)
        } else {
            Err(format!("{name} wasn't deleted: {error}"))
        };
    }
    sync_parent_directory(&dir);
    Ok(outcome(ClaudeMemoryStatus::Deleted, None))
}

fn put_back(dir: &Path, index: &Path, old: &[u8], kept: &[u8]) -> bool {
    match current(index) {
        Ok(Current::File(_, bytes)) if bytes == old => true,
        Ok(Current::File(now, _)) => {
            replace(dir, index, &now, &hash_bytes(kept), old).unwrap_or(false)
        }
        _ => false,
    }
}

fn unchanged(
    path: &Path,
    meta: &std::fs::Metadata,
    expected: &str,
) -> Result<Option<Current>, String> {
    match current(path)? {
        Current::File(after, bytes)
            if hash_bytes(&bytes) == expected && same_file_revision(meta, &after) =>
        {
            Ok(None)
        }
        Current::Missing => Ok(Some(Current::Missing)),
        found => Ok(Some(found)),
    }
}

fn outcome(status: ClaudeMemoryStatus, note: Option<ClaudeMemoryNote>) -> ClaudeMemoryOutcome {
    ClaudeMemoryOutcome {
        status,
        note,
        unlisted: false,
    }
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
    if unchanged(path, meta, expected)?.is_some() {
        return Ok(false);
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
    let rest = &text[head.len()..];
    let evidence = if rest.contains('\n') { rest } else { head };
    let crlf = evidence.matches("\r\n").count();
    let newline = if crlf > 0 && crlf * 2 >= evidence.matches('\n').count() {
        "\r\n"
    } else {
        "\n"
    };
    let body = body
        .trim_end_matches(['\r', '\n'])
        .replace("\r\n", "\n")
        .replace('\n', newline);
    let gap = if !head.is_empty() && !head.ends_with('\n') && !body.is_empty() {
        newline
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
    place: &Place<'_>,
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
            &format!("{}/{name}", place.folder.trim_end_matches('/')),
            place.home,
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
            let found = links(&String::from_utf8_lossy(line))
                .into_iter()
                .map(|(_, target)| target.to_owned())
                .collect::<Vec<_>>();
            found.is_empty() || found.iter().any(|target| target != name)
        })
        .flatten()
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\r\nname: prices\r\ndescription: \"Prices are stored in cents\"\r\ntype: project\r\n---\r\n\r\nPrices are integers in cents.\r\nConvert at the edge.\r\n";

    struct Fixture {
        dir: tempfile::TempDir,
        folder: String,
        config: String,
    }

    impl Fixture {
        fn place(&self) -> Place<'_> {
            Place {
                folder: &self.folder,
                config: Some(&self.config),
                home: None,
            }
        }
        fn memory(&self) -> &Path {
            Path::new(&self.folder)
        }
    }

    fn folder() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("cfg");
        let memory = config.join("projects").join("-w").join("memory");
        std::fs::create_dir_all(&memory).unwrap();
        Fixture {
            folder: format!("{}/", memory.display()),
            config: config.display().to_string(),
            dir,
        }
    }

    fn hash_of(path: &Path) -> String {
        hash_bytes(&std::fs::read(path).unwrap())
    }

    #[test]
    fn notes_stay_plain_md_files_inside_the_folder() {
        let f = folder();
        let (dir, folder, memory) = (f.dir.path(), f.place(), f.memory());
        std::fs::write(memory.join("kept.md"), NOTE).unwrap();
        std::fs::write(dir.join("outside.md"), "secret").unwrap();
        std::fs::write(memory.join("notes.txt"), "text").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("outside.md"), memory.join("linked.md")).unwrap();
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
            assert!(read(&folder, bad).is_err(), "read {bad}");
            assert!(write(&folder, bad, "x", &hash).is_err(), "write {bad}");
            assert!(delete(&folder, bad, &hash).is_err(), "delete {bad}");
        }
        #[cfg(unix)]
        {
            let linked = hash_of(&dir.join("outside.md"));
            assert!(read(&folder, "linked.md").is_err());
            assert!(write(&folder, "linked.md", "x", &linked).is_err());
            assert!(delete(&folder, "linked.md", &linked).is_err());
            assert!(memory.join("linked.md").symlink_metadata().is_ok());
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("outside.md")).unwrap(),
            "secret"
        );
        let listed = list(&folder, None).unwrap();
        let names: Vec<&str> = listed.notes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["kept.md"]);
        assert!(listed.own);
        assert_eq!(listed.count, 1);
        assert_eq!(listed.notes[0].body, None);
        assert_eq!(listed.notes[0].hash.as_deref(), Some(hash.as_str()));
        let counted = count(&folder).unwrap();
        assert_eq!(
            (counted.count, counted.own, counted.notes.len()),
            (1, true, 0)
        );
        assert!(
            answer(
                None,
                &ClaudeMemoryRequest {
                    chat_id: "c".into(),
                    action: ClaudeMemoryAction::Read,
                    name: Some("kept.md".into()),
                    body: None,
                    expected_hash: None,
                    query: None,
                }
            )
            .is_err()
        );

        let docs = dir.join("repo").join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(docs.join("README.md"), NOTE).unwrap();
        let readme = hash_of(&docs.join("README.md"));
        let docs_folder = docs.display().to_string();
        let other_config = dir.join("other").display().to_string();
        let elsewhere = [
            Place {
                folder: &docs_folder,
                config: Some(&f.config),
                home: None,
            },
            Place {
                folder: &f.folder,
                config: Some(&other_config),
                home: None,
            },
            Place {
                folder: &f.folder,
                config: None,
                home: None,
            },
            Place {
                folder: &f.config,
                config: Some(&f.config),
                home: None,
            },
        ];
        for place in &elsewhere {
            let listed = list(place, None).unwrap();
            assert!(!listed.own, "{}", place.folder);
            assert!(!count(place).unwrap().own, "{}", place.folder);
            let name = if place.folder == docs_folder {
                "README.md"
            } else {
                "kept.md"
            };
            let hash = if place.folder == docs_folder {
                &readme
            } else {
                &hash
            };
            assert!(read(place, name).is_ok(), "{}", place.folder);
            let refused = write(place, name, "x", hash).unwrap_err();
            assert!(
                refused.contains("isn't Claude's own project memory"),
                "{refused}"
            );
            assert!(delete(place, name, hash).is_err(), "{}", place.folder);
        }
        assert_eq!(
            std::fs::read_to_string(docs.join("README.md")).unwrap(),
            NOTE
        );
        assert_eq!(
            std::fs::read_to_string(memory.join("kept.md")).unwrap(),
            NOTE
        );
        #[cfg(unix)]
        {
            let linked_config = dir.join("dotfiles-link");
            std::os::unix::fs::symlink(&f.config, &linked_config).unwrap();
            let linked_config = linked_config.display().to_string();
            let through_link = Place {
                folder: &f.folder,
                config: Some(&linked_config),
                home: None,
            };
            assert!(list(&through_link, None).unwrap().own);
            let moved = dir.join("big-disk").join("projects");
            std::fs::create_dir_all(moved.join("-w").join("memory")).unwrap();
            let real = dir.join("real-config");
            std::fs::create_dir(&real).unwrap();
            std::os::unix::fs::symlink(&moved, real.join("projects")).unwrap();
            let real_config = real.display().to_string();
            let linked_projects = format!("{real_config}/projects/-w/memory/");
            let projects_link = Place {
                folder: &linked_projects,
                config: Some(&real_config),
                home: None,
            };
            assert!(list(&projects_link, None).unwrap().own);
        }
    }

    #[test]
    fn a_body_edit_keeps_the_frontmatter_and_the_rest_byte_identical() {
        let f = folder();
        let (folder, memory) = (f.place(), f.memory());
        let path = memory.join("prices.md");
        std::fs::write(&path, NOTE).unwrap();
        let read_back = read(
            &Place {
                home: Some("/nowhere"),
                ..f.place()
            },
            "prices.md",
        )
        .unwrap();
        let note = read_back.note.unwrap();
        assert_eq!(
            note.body.as_deref(),
            Some("Prices are integers in cents.\r\nConvert at the edge.")
        );
        assert_eq!(note.title, "Prices are stored in cents");

        let same = write(
            &folder,
            "prices.md",
            note.body.as_deref().unwrap(),
            note.hash.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(same.status, ClaudeMemoryStatus::Written);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), NOTE);

        let hash = hash_of(&path);
        let wrote = write(
            &folder,
            "prices.md",
            "Prices are cents.\nRound half up.\n",
            &hash,
        )
        .unwrap();
        assert_eq!(wrote.status, ClaudeMemoryStatus::Written);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "---\r\nname: prices\r\ndescription: \"Prices are stored in cents\"\r\ntype: project\r\n---\r\n\r\nPrices are cents.\r\nRound half up.\r\n"
        );
        assert_eq!(wrote.note.unwrap().hash.unwrap(), hash_of(&path));

        let before = std::fs::read(&path).unwrap();
        let stale = write(&folder, "prices.md", "Older text.", &hash).unwrap();
        assert_eq!(stale.status, ClaudeMemoryStatus::Changed);
        assert_eq!(
            stale.note.unwrap().body.as_deref(),
            Some("Prices are cents.\r\nRound half up.")
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let now = hash_of(&path);
        let head = NOTE.len() - "Prices are integers in cents.\r\nConvert at the edge.\r\n".len();
        let over = "x".repeat(MAX_BYTES as usize - head + 1);
        let refused = write(&folder, "prices.md", &over, &now).unwrap_err();
        assert!(refused.contains("Nothing was saved"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let fits = "x".repeat(MAX_BYTES as usize - head - 2);
        assert_eq!(
            write(&folder, "prices.md", &fits, &now).unwrap().status,
            ClaudeMemoryStatus::Written
        );
        assert!(
            read(&folder, "prices.md")
                .unwrap()
                .note
                .unwrap()
                .hash
                .is_some()
        );

        let mixed = memory.join("mixed.md");
        std::fs::write(&mixed, "---\r\ndescription: d\r\n---\r\none\ntwo\n").unwrap();
        write(&folder, "mixed.md", "one\r\ntwo\r\nthree", &hash_of(&mixed)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&mixed).unwrap(),
            "---\r\ndescription: d\r\n---\r\none\ntwo\nthree\n"
        );
        let empty = memory.join("empty.md");
        std::fs::write(&empty, "---\r\ndescription: d\r\n---\r\n").unwrap();
        write(&folder, "empty.md", "one\ntwo", &hash_of(&empty)).unwrap();
        assert_eq!(
            std::fs::read_to_string(&empty).unwrap(),
            "---\r\ndescription: d\r\n---\r\none\r\ntwo"
        );

        std::fs::write(memory.join("bare.md"), "No frontmatter.\n\n").unwrap();
        let bare = hash_of(&memory.join("bare.md"));
        write(&folder, "bare.md", "Changed.", &bare).unwrap();
        assert_eq!(
            std::fs::read_to_string(memory.join("bare.md")).unwrap(),
            "Changed.\n\n"
        );
        let gone = write(&folder, "missing.md", "x", &bare).unwrap();
        assert_eq!(gone.status, ClaudeMemoryStatus::Missing);
    }

    #[test]
    fn a_delete_removes_the_note_and_exactly_its_line_of_the_index() {
        let f = folder();
        let (folder, memory) = (f.place(), f.memory());
        let index = "# Memory\n\n- [Prices are stored in cents](prices.md) — integers\r\n- [Tests use the fake payment server](./fake-payments.md)\n- [Money](prices.md) and [Images](product-images.md)\n- [Product images](product-images.md)";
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
                ("product-images.md", "Images"),
                ("loose.md", "Not in the index"),
            ]
        );
        let searched = |query: &str| -> Vec<String> {
            let found = list(&folder, Some(query)).unwrap();
            assert_eq!((found.count, found.query.as_deref()), (4, Some(query)));
            found.notes.into_iter().map(|n| n.name).collect()
        };
        assert_eq!(searched("MAKE dev"), ["fake-payments.md"]);
        assert_eq!(searched("bucket images"), ["product-images.md"]);
        assert_eq!(searched("loose"), ["loose.md"]);
        assert_eq!(
            searched("  "),
            list(&folder, None)
                .unwrap()
                .notes
                .into_iter()
                .map(|n| n.name)
                .collect::<Vec<_>>()
        );

        let hash = hash_of(&memory.join("fake-payments.md"));
        let wrong = delete(&folder, "fake-payments.md", "stale").unwrap();
        assert_eq!(wrong.status, ClaudeMemoryStatus::Changed);
        assert!(memory.join("fake-payments.md").exists());
        assert_eq!(std::fs::read_to_string(memory.join(INDEX)).unwrap(), index);

        let deleted = delete(&folder, "fake-payments.md", &hash).unwrap();
        assert_eq!(deleted.status, ClaudeMemoryStatus::Deleted);
        assert!(!memory.join("fake-payments.md").exists());
        let after = "# Memory\n\n- [Prices are stored in cents](prices.md) — integers\r\n- [Money](prices.md) and [Images](product-images.md)\n- [Product images](product-images.md)";
        assert_eq!(std::fs::read_to_string(memory.join(INDEX)).unwrap(), after);

        let prices = hash_of(&memory.join("prices.md"));
        delete(&folder, "prices.md", &prices).unwrap();
        assert_eq!(
            std::fs::read_to_string(memory.join(INDEX)).unwrap(),
            "# Memory\n\n- [Money](prices.md) and [Images](product-images.md)\n- [Product images](product-images.md)"
        );

        let loose = hash_of(&memory.join("loose.md"));
        let found = current(&memory.join("loose.md")).unwrap();
        let Current::File(meta, _) = &found else {
            panic!("loose.md is there")
        };
        assert!(
            unchanged(&memory.join("loose.md"), meta, &loose)
                .unwrap()
                .is_none()
        );
        std::fs::write(
            memory.join("loose.md"),
            "---\ndescription: Not in the index\n---\nnewer\n",
        )
        .unwrap();
        assert!(matches!(
            unchanged(&memory.join("loose.md"), meta, &loose).unwrap(),
            Some(Current::File(..))
        ));
        let newer = hash_of(&memory.join("loose.md"));
        delete(&folder, "loose.md", &newer).unwrap();
        assert!(!memory.join("loose.md").exists());

        let files: Vec<String> = std::fs::read_dir(memory)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(files.is_empty(), "{files:?}");

        let images = hash_of(&memory.join("product-images.md"));
        let index_now = std::fs::read(memory.join(INDEX)).unwrap();
        std::fs::write(memory.join(INDEX), "x".repeat(MAX_BYTES as usize + 1)).unwrap();
        let refused = delete(&folder, "product-images.md", &images).unwrap_err();
        assert!(
            refused.contains("can't be removed") && refused.contains("over"),
            "{refused}"
        );
        assert!(memory.join("product-images.md").exists());
        std::fs::write(memory.join(INDEX), &index_now).unwrap();
        let old = b"- [Images](product-images.md)\n- [Other](other.md)\n".to_vec();
        let kept = b"- [Other](other.md)\n".to_vec();
        std::fs::write(memory.join(INDEX), &kept).unwrap();
        assert!(put_back(memory, &memory.join(INDEX), &old, &kept));
        assert_eq!(std::fs::read(memory.join(INDEX)).unwrap(), old);
        assert!(put_back(memory, &memory.join(INDEX), &old, &kept));
        std::fs::write(memory.join(INDEX), "- [Newer](newer.md)\n").unwrap();
        assert!(!put_back(memory, &memory.join(INDEX), &old, &kept));
        assert_eq!(
            std::fs::read_to_string(memory.join(INDEX)).unwrap(),
            "- [Newer](newer.md)\n"
        );
        #[cfg(target_os = "macos")]
        {
            std::fs::write(memory.join(INDEX), &old).unwrap();
            let pinned = memory.join("product-images.md");
            let flag = |on: &str| {
                assert!(
                    std::process::Command::new("chflags")
                        .arg(on)
                        .arg(&pinned)
                        .status()
                        .unwrap()
                        .success()
                );
            };
            flag("uchg");
            let refused = delete(&folder, "product-images.md", &images);
            flag("nouchg");
            assert!(refused.unwrap_err().contains("wasn't deleted"));
            assert!(pinned.exists());
            assert_eq!(std::fs::read(memory.join(INDEX)).unwrap(), old);
        }
        #[cfg(unix)]
        {
            std::fs::write(f.dir.path().join("index.md"), &index_now).unwrap();
            std::fs::remove_file(memory.join(INDEX)).unwrap();
            std::os::unix::fs::symlink(f.dir.path().join("index.md"), memory.join(INDEX)).unwrap();
            let refused = delete(&folder, "product-images.md", &images).unwrap_err();
            assert!(refused.contains("is a link"), "{refused}");
            assert!(memory.join("product-images.md").exists());
        }
    }

    #[test]
    fn a_folder_not_made_yet_lists_no_notes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = format!("{}/memory/", dir.path().display());
        let home = dir.path().display().to_string();
        let listed = list(
            &Place {
                folder: &folder,
                config: None,
                home: Some(&home),
            },
            None,
        )
        .unwrap();
        assert_eq!(listed.folder.as_deref(), Some("~/memory"));
        assert!(listed.notes.is_empty());
        assert!(
            list(
                &Place {
                    folder: "relative/memory/",
                    config: None,
                    home: None
                },
                None
            )
            .is_err()
        );
        let config = dir.path().join("cfg").display().to_string();
        std::fs::create_dir(&config).unwrap();
        let unmade = format!("{config}/projects/-w/memory/");
        assert!(
            list(
                &Place {
                    folder: &unmade,
                    config: Some(&config),
                    home: None
                },
                None
            )
            .unwrap()
            .own
        );
    }
}
