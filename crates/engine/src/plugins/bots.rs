//! A Bot's own files: its memory (markdown notes it keeps between
//! conversations) and its schedules. They live under
//! `{data_dir}/bots/<key>/` (`Bot::files_key`), so they outlive any one of
//! its chats.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, TimeZone};
use serde_json::{Value as Json, json};
use zeron_rpc::methods;

const MEMORY_MAX_BYTES: usize = 64 * 1024;
const MOVE_MAX_BYTES: usize = 32 * 1024 * 1024;
const BATCH_BYTES: usize = 1024 * 1024;
const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

pub fn handles(method: &str) -> bool {
    matches!(method, methods::BOT_MEMORY | methods::BOT_SCHEDULE)
}

fn text<'a>(params: &'a Json, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn bot_dir(data_dir: &Path, params: &Json) -> Result<PathBuf, String> {
    key_dir(
        data_dir,
        text(params, "botId").ok_or("Say which Bot: `botId`.")?,
    )
}

fn key_dir(data_dir: &Path, key: &str) -> Result<PathBuf, String> {
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("`botId`: letters, digits, - and _".into());
    }
    Ok(data_dir.join("bots").join(key))
}

static MOVING: Mutex<Vec<String>> = Mutex::new(Vec::new());

// Held while a Bot's files travel to another device: a write or a firing here meanwhile would be left behind.
pub struct Moving(String);

impl Moving {
    pub fn claim(key: &str) -> Option<Self> {
        let mut moving = MOVING.lock().unwrap_or_else(|e| e.into_inner());
        if moving.iter().any(|k| k == key) {
            return None;
        }
        moving.push(key.to_owned());
        Some(Self(key.to_owned()))
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        MOVING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k| *k != self.0);
    }
}

fn moving(key: &str) -> bool {
    MOVING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|k| k == key)
}

pub struct Files {
    pub notes: Vec<Json>,
    pub schedules: Vec<Json>,
}

pub fn export(data_dir: &Path, key: &str) -> Result<Files, String> {
    let dir = key_dir(data_dir, key)?;
    let root = dir.join("memory");
    let mut paths = Vec::new();
    list_notes(&root, &root, &mut paths);
    paths.sort();
    let mut total = 0;
    let mut notes = Vec::new();
    for rel in paths {
        let content =
            std::fs::read_to_string(root.join(&rel)).map_err(|e| format!("{rel}: {e}"))?;
        total += content.len();
        if total > MOVE_MAX_BYTES {
            return Err("This Bot's memory is larger than a move carries.".into());
        }
        notes.push(json!({ "path": rel, "content": content }));
    }
    Ok(Files {
        notes,
        schedules: read_list(&dir.join("schedules.json")),
    })
}

pub fn batches(notes: Vec<Json>) -> Vec<Vec<Json>> {
    let mut out = vec![Vec::new()];
    let mut held = 0;
    for note in notes {
        let size = note["content"].as_str().map_or(0, str::len);
        if held + size > BATCH_BYTES && held > 0 {
            out.push(Vec::new());
            held = 0;
        }
        held += size;
        out.last_mut().expect("starts with one").push(note);
    }
    out
}

fn incoming(data_dir: &Path, key: &str) -> Result<PathBuf, String> {
    Ok(key_dir(data_dir, key)?.with_extension("incoming"))
}

pub fn stage(data_dir: &Path, key: &str, first: bool, notes: &[Json]) -> Result<(), String> {
    let staging = incoming(data_dir, key)?;
    if first {
        let _ = std::fs::remove_dir_all(&staging);
    }
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    for note in notes {
        let (Some(rel), Some(content)) = (note["path"].as_str(), note["content"].as_str()) else {
            return Err("`notes`: each a {path, content}".into());
        };
        let path = staging.join("memory").join(note_path(rel)?);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, content).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn adopt(data_dir: &Path, key: &str, schedules: &[Json]) -> Result<(), String> {
    let (dir, staging) = (key_dir(data_dir, key)?, incoming(data_dir, key)?);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    if !schedules.is_empty() {
        write_list(&staging.join("schedules.json"), schedules)?;
    }
    if std::fs::remove_dir(&dir).is_err() && dir.exists() {
        if !holds_files(&staging) {
            return std::fs::remove_dir_all(&staging).map_err(|e| e.to_string());
        }
        set_aside(data_dir, key, "replaced")?;
    }
    std::fs::rename(&staging, &dir).map_err(|e| e.to_string())
}

pub fn set_aside(data_dir: &Path, key: &str, why: &str) -> Result<(), String> {
    let dir = key_dir(data_dir, key)?;
    if !dir.exists() {
        return Ok(());
    }
    std::fs::rename(&dir, dir.with_extension(format!("{why}-{}", now_ms())))
        .map_err(|e| e.to_string())
}

pub fn has_files(data_dir: &Path, key: &str) -> bool {
    key_dir(data_dir, key).is_ok_and(|dir| holds_files(&dir))
}

fn holds_files(dir: &Path) -> bool {
    let root = dir.join("memory");
    let mut notes = Vec::new();
    list_notes(&root, &root, &mut notes);
    !notes.is_empty() || !read_list(&dir.join("schedules.json")).is_empty()
}

/// A note's path inside the memory folder: relative, no `..`, markdown.
fn note_path(rel: &str) -> Result<PathBuf, String> {
    let path = Path::new(rel);
    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain || !rel.ends_with(".md") {
        return Err(format!(
            "`{rel}`: a memory note is a relative .md path, like MEMORY.md or repos/zeron.md"
        ));
    }
    Ok(path.to_path_buf())
}

fn list_notes(root: &Path, at: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(at) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            list_notes(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "md")
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn memory(data_dir: &Path, params: &Json) -> Result<Json, String> {
    let root = bot_dir(data_dir, params)?.join("memory");
    match text(params, "action").unwrap_or("list") {
        "list" => {
            let mut notes = Vec::new();
            list_notes(&root, &root, &mut notes);
            notes.sort();
            Ok(json!({ "notes": notes }))
        }
        "read" => {
            let rel = text(params, "path").unwrap_or("MEMORY.md");
            let content = match std::fs::read_to_string(root.join(note_path(rel)?)) {
                Ok(content) => content,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(format!("`{rel}` can't be read: {e}")),
            };
            Ok(json!({ "path": rel, "content": content }))
        }
        "write" => {
            let rel = text(params, "path").unwrap_or("MEMORY.md");
            let content = params
                .get("content")
                .and_then(Json::as_str)
                .ok_or("`content`: the note's whole text")?;
            if content.len() > MEMORY_MAX_BYTES {
                return Err(format!("A note holds at most {MEMORY_MAX_BYTES} bytes"));
            }
            let path = root.join(note_path(rel)?);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let tmp = path.with_extension("md.tmp");
            std::fs::write(&tmp, content)
                .and_then(|()| std::fs::rename(&tmp, &path))
                .map_err(|e| e.to_string())?;
            Ok(json!({ "path": rel, "written": content.len() }))
        }
        "delete" => {
            let rel = text(params, "path").ok_or("`path`: the note to delete")?;
            let _ = std::fs::remove_file(root.join(note_path(rel)?));
            Ok(json!({ "path": rel, "deleted": true }))
        }
        other => Err(format!("`action` {other}: list, read, write or delete")),
    }
}

fn read_list(path: &Path) -> Vec<Json> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_list(path: &Path, items: &[Json]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(items).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)
        .and_then(|()| std::fs::rename(&tmp, path))
        .map_err(|e| e.to_string())
}

fn one_of(params: &Json, key: &str, allowed: &[&str], default: &str) -> Result<String, String> {
    let v = text(params, key).unwrap_or(default);
    if allowed.contains(&v) {
        Ok(v.to_owned())
    } else {
        Err(format!("`{key}`: one of {}", allowed.join(", ")))
    }
}

/// Open first, then by priority (highest first), then the newest.
const MINUTE_MS: i64 = 60_000;

/// A Bot's schedules: a prompt that opens a new chat of the Bot at a time
/// (`at`, Unix ms), every `everyMinutes`, or at `time` (HH:MM, this
/// device's clock) on `days`, and promises (`kind: promise`: an `outcome`
/// owed by `dueAt`, the Bot reminded then). The engine sends what is due
/// (see [`take_due`]), so they run with no window open.
fn schedule(data_dir: &Path, params: &Json) -> Result<Json, String> {
    let path = bot_dir(data_dir, params)?.join("schedules.json");
    let mut items = read_list(&path);
    let action = text(params, "action").unwrap_or("list");
    if action == "list" {
        return Ok(json!({ "schedules": items }));
    }
    if action == "create" {
        let now = now_ms();
        let kind = one_of(params, "kind", &["schedule", "promise"], "schedule")?;
        let every = params
            .get("everyMinutes")
            .and_then(Json::as_i64)
            .filter(|m| *m >= 1);
        let at = params
            .get("at")
            .or(params.get("dueAt"))
            .and_then(Json::as_i64);
        let prompt = if kind == "promise" {
            let outcome =
                text(params, "outcome").ok_or("`outcome`: what you told them they'd get")?;
            format!(
                "A promise is due: {outcome}. Deliver it where it is owed ({}), or tell them where it stands and re-date it.",
                text(params, "replyTo").unwrap_or("where you said")
            )
        } else {
            text(params, "prompt")
                .ok_or("`prompt`: what the Bot is asked when it fires")?
                .to_owned()
        };
        let daily = match text(params, "time") {
            Some(time) => {
                let time = parse_time(time).ok_or("`time`: HH:MM, like 09:00")?;
                Some((time, day_list(params.get("days"))?))
            }
            None => None,
        };
        let next = match (&daily, at, every) {
            (Some((time, days)), _, _) => {
                next_at(now, *time, days, &chrono::Local).ok_or("That time never comes")?
            }
            (None, Some(at), _) => at,
            (None, None, Some(m)) => now + m * MINUTE_MS,
            (None, None, None) => {
                return Err(
                    "Say when: `at` (Unix ms), `everyMinutes`, or `time` (HH:MM) on `days`".into(),
                );
            }
        };
        let item = json!({
            "id": format!("sch-{now:x}-{}", items.len()),
            "kind": kind,
            "prompt": prompt,
            "outcome": text(params, "outcome"),
            "replyTo": text(params, "replyTo"),
            "everyMinutes": every.filter(|_| daily.is_none()),
            "time": daily.as_ref().map(|((h, m), _)| format!("{h:02}:{m:02}")),
            "days": daily.as_ref().map(|(_, days)| days.iter().map(|d| DAYS[*d]).collect::<Vec<_>>()),
            "nextAt": next,
            "enabled": true,
            "createdAt": now,
        });
        items.push(item.clone());
        write_list(&path, &items)?;
        return Ok(item);
    }
    let id = text(params, "id").ok_or("`id`: the schedule's id, from list")?;
    let at = items
        .iter()
        .position(|i| i["id"] == id)
        .ok_or_else(|| format!("No schedule {id}"))?;
    let out = match action {
        "pause" | "resume" => {
            items[at]["enabled"] = json!(action == "resume");
            let now = now_ms();
            if action == "resume"
                && items[at]["nextAt"].as_i64().is_some_and(|next| next <= now)
                && let Some(next) = following(&items[at], now, &chrono::Local)
            {
                items[at]["nextAt"] = json!(next);
            }
            items[at].clone()
        }
        "redate" => {
            let next = params
                .get("at")
                .or(params.get("dueAt"))
                .and_then(Json::as_i64)
                .ok_or("`at`: the new time (Unix ms)")?;
            items[at]["nextAt"] = json!(next);
            items[at]["enabled"] = json!(true);
            items[at].clone()
        }
        "delete" | "close" => items.remove(at),
        other => {
            return Err(format!(
                "`action` {other}: list, create, pause, resume, redate, close or delete"
            ));
        }
    };
    write_list(&path, &items)?;
    Ok(out)
}

fn parse_time(time: &str) -> Option<(u32, u32)> {
    let (h, m) = time.trim().split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn day_list(days: Option<&Json>) -> Result<Vec<usize>, String> {
    let Some(days) = days.filter(|d| !d.is_null()) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<usize> = days
        .as_array()
        .ok_or("`days`: a list like [\"mon\", \"fri\"]")?
        .iter()
        .map(|d| {
            let d = d.as_str().unwrap_or("").trim().to_ascii_lowercase();
            DAYS.iter()
                .position(|day| d.starts_with(day))
                .ok_or_else(|| format!("`days`: each one of {}", DAYS.join(", ")))
        })
        .collect::<Result<_, _>>()?;
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// A local time a clock change skips runs an hour later.
fn next_at<Tz: TimeZone>(now: i64, time: (u32, u32), days: &[usize], tz: &Tz) -> Option<i64> {
    let today = tz.timestamp_millis_opt(now).single()?.date_naive();
    (0..=7).find_map(|ahead| {
        let date = today + chrono::Days::new(ahead);
        let weekday = date.weekday().num_days_from_monday() as usize;
        if !days.is_empty() && !days.contains(&weekday) {
            return None;
        }
        let local = date.and_hms_opt(time.0, time.1, 0)?;
        let at = tz
            .from_local_datetime(&local)
            .earliest()
            .or_else(|| {
                tz.from_local_datetime(&(local + chrono::Duration::hours(1)))
                    .earliest()
            })?
            .timestamp_millis();
        (at > now).then_some(at)
    })
}

fn following<Tz: TimeZone>(item: &Json, now: i64, tz: &Tz) -> Option<i64> {
    if let Some(time) = item["time"].as_str().and_then(parse_time) {
        let days = day_list(item.get("days")).unwrap_or_default();
        return next_at(now, time, &days, tz);
    }
    let every = item["everyMinutes"].as_i64().filter(|m| *m >= 1)? * MINUTE_MS;
    let next = item["nextAt"].as_i64().unwrap_or(now);
    Some(next + ((now - next).max(0) / every + 1) * every)
}

/// The prompts due by `now`, as `(key, prompt)`, from the Bots in
/// `awake` (by files key; an archived, draft or deleted Bot is not, nor one
/// with its schedules switched off). Each is
/// moved on: a recurring one to its next time, a one-off disabled. Another
/// Bot's recurring schedules move on unsent; its one-offs wait.
pub fn take_due(data_dir: &Path, now: i64, awake: &HashSet<String>) -> Vec<(String, String)> {
    take_due_in(data_dir, now, awake, &chrono::Local)
}

fn take_due_in<Tz: TimeZone>(
    data_dir: &Path,
    now: i64,
    awake: &HashSet<String>,
    tz: &Tz,
) -> Vec<(String, String)> {
    let mut due = Vec::new();
    let Ok(bots) = std::fs::read_dir(data_dir.join("bots")) else {
        return due;
    };
    for bot in bots.flatten() {
        let id = bot.file_name().to_string_lossy().into_owned();
        if id.contains('.') || moving(&id) {
            continue;
        }
        let up = awake.contains(&id);
        let path = bot.path().join("schedules.json");
        let mut items = read_list(&path);
        let mut moved = false;
        for item in items.iter_mut() {
            let next = item["nextAt"].as_i64().unwrap_or(i64::MAX);
            if item["enabled"] != true || next > now {
                continue;
            }
            let then = following(item, now, tz);
            if !up && then.is_none() {
                continue;
            }
            if up {
                due.push((id.clone(), item["prompt"].as_str().unwrap_or("").to_owned()));
            }
            match then {
                Some(then) => item["nextAt"] = json!(then),
                None => item["enabled"] = json!(false),
            }
            moved = true;
        }
        if moved {
            let _ = write_list(&path, &items);
        }
    }
    due
}

/// `method` with `params`, over the files in `data_dir`.
pub fn answer(data_dir: &Path, method: &str, params: &Json) -> Result<Json, String> {
    if text(params, "botId").is_some_and(moving) {
        return Err("This Bot is moving to another device. Try again in a moment.".into());
    }
    match method {
        methods::BOT_MEMORY => memory(data_dir, params),
        methods::BOT_SCHEDULE => schedule(data_dir, params),
        _ => Err(format!("{method}: not a Bot method")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(dir: &Path, method: &str, params: Json) -> Result<Json, String> {
        answer(dir, method, &params)
    }

    #[test]
    fn memory_keeps_notes_inside_the_bot_s_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        call(d, methods::BOT_MEMORY, json!({ "botId": "b1", "action": "write", "path": "repos/zeron.md", "content": "- rule" })).unwrap();
        let read = call(
            d,
            methods::BOT_MEMORY,
            json!({ "botId": "b1", "action": "read", "path": "repos/zeron.md" }),
        )
        .unwrap();
        assert_eq!(read["content"], "- rule");
        let listed = call(d, methods::BOT_MEMORY, json!({ "botId": "b1" })).unwrap();
        assert_eq!(listed["notes"], json!(["repos/zeron.md"]));
        let read = |path: &str| {
            call(
                d,
                methods::BOT_MEMORY,
                json!({ "botId": "b1", "action": "read", "path": path }),
            )
        };
        assert_eq!(read("new.md").unwrap()["content"], "");
        std::fs::write(
            bot_dir(d, &json!({ "botId": "b1" }))
                .unwrap()
                .join("memory/latin.md"),
            b"caf\xe9",
        )
        .unwrap();
        assert!(
            read("latin.md").is_err(),
            "an unreadable note isn't an empty one"
        );
        for bad in ["../x.md", "/etc/x.md", "notes.txt"] {
            assert!(
                call(
                    d,
                    methods::BOT_MEMORY,
                    json!({ "botId": "b1", "action": "write", "path": bad, "content": "" })
                )
                .is_err(),
                "{bad}"
            );
        }
        assert!(
            call(
                d,
                methods::BOT_MEMORY,
                json!({ "botId": "../b", "action": "list" })
            )
            .is_err()
        );
    }

    #[test]
    fn schedules_fire_once_or_on_their_interval() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let at = |p: Json| call(d, methods::BOT_SCHEDULE, p);
        at(json!({ "botId": "b", "action": "create", "prompt": "Sweep", "at": 1_000 })).unwrap();
        at(json!({ "botId": "b", "action": "create", "prompt": "Weekly", "everyMinutes": 10, "at": 1_000 })).unwrap();
        at(json!({ "botId": "b", "action": "create", "kind": "promise", "outcome": "the fix PR", "dueAt": 5_000_000 })).unwrap();
        assert!(at(json!({ "botId": "b", "action": "create", "prompt": "x" })).is_err());
        let awake = HashSet::from(["b".to_string()]);
        let due = take_due(d, 2_000, &awake);
        assert_eq!(
            due,
            [
                ("b".to_string(), "Sweep".to_string()),
                ("b".to_string(), "Weekly".to_string())
            ]
        );
        assert!(take_due(d, 2_000, &awake).is_empty());
        let due = take_due(d, 1_000 + 10 * MINUTE_MS, &awake);
        assert_eq!(due.len(), 1);
        assert!(
            take_due(d, 5_000_000, &awake)
                .iter()
                .any(|(_, said)| said.contains("the fix PR"))
        );
    }

    #[test]
    fn a_sleeping_bot_sends_nothing_and_wakes_to_its_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let at = |p: Json| call(d, methods::BOT_SCHEDULE, p);
        at(json!({ "botId": "b", "action": "create", "prompt": "Ping", "at": 1_000 })).unwrap();
        at(json!({ "botId": "b", "action": "create", "prompt": "Sweep", "everyMinutes": 10, "at": 1_000 })).unwrap();
        let asleep = HashSet::new();
        assert!(take_due(d, 2_000, &asleep).is_empty());
        let later = 1_000 + 25 * MINUTE_MS;
        assert!(take_due(d, later, &asleep).is_empty());
        let listed = at(json!({ "botId": "b" })).unwrap();
        let sweep = &listed["schedules"][1];
        assert_eq!(sweep["nextAt"], 1_000 + 30 * MINUTE_MS, "moved on unsent");
        assert_eq!(listed["schedules"][0]["enabled"], true, "a one-off waits");
        let awake = HashSet::from(["b".to_string()]);
        assert_eq!(
            take_due(d, later, &awake),
            [("b".to_string(), "Ping".to_string())]
        );
    }

    #[test]
    fn a_time_of_day_runs_next_on_its_days() {
        let tz = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        let ms = |y, mo, d, h, mi| {
            tz.with_ymd_and_hms(y, mo, d, h, mi, 0)
                .unwrap()
                .timestamp_millis()
        };
        let now = ms(2026, 11, 25, 10, 0);
        assert_eq!(next_at(now, (9, 0), &[], &tz), Some(ms(2026, 11, 26, 9, 0)));
        assert_eq!(
            next_at(now, (15, 0), &[], &tz),
            Some(ms(2026, 11, 25, 15, 0))
        );
        let mon = day_list(Some(&json!(["mon"]))).unwrap();
        assert_eq!(
            next_at(now, (9, 0), &mon, &tz),
            Some(ms(2026, 11, 30, 9, 0))
        );
        let wed = day_list(Some(&json!(["Wednesday"]))).unwrap();
        assert_eq!(
            next_at(now, (10, 0), &wed, &tz),
            Some(ms(2026, 12, 2, 10, 0))
        );
        assert!(day_list(Some(&json!(["someday"]))).is_err());
        assert_eq!(
            (parse_time("9:05"), parse_time("24:00")),
            (Some((9, 5)), None)
        );

        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let made = call(d, methods::BOT_SCHEDULE, json!({ "botId": "b", "action": "create", "prompt": "Standup", "time": "9:00", "days": ["fri", "mon"] })).unwrap();
        assert_eq!(
            (made["time"].as_str(), made["days"].clone()),
            (Some("09:00"), json!(["mon", "fri"]))
        );
        let mut item = made.clone();
        item["nextAt"] = json!(now);
        assert_eq!(following(&item, now, &tz), Some(ms(2026, 11, 27, 9, 0)));
    }
}
