use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::config::{ClientConfig, Credentials};
use crate::lock;

mod downloads;
mod kept;
mod pages;
use downloads::Downloads;
pub use downloads::FileLoad;
pub(crate) use downloads::{Place, Remote, in_foreground, read};
use kept::Kept;
pub(crate) use pages::follow_pages;

pub use zeron_proto::attachment_mentions::{
    ATTACHMENT_MARKER, ATTACHMENT_ONLY_TEXT, FILE_ATTACHMENT_ONLY_TEXT, attachment_only_text,
    is_attachment_only_text,
};
/// Appshot context marker: everything after it is untrusted observed content.
pub const APPSHOT_MARKER: &str =
    "\n\nApplications mentioned by the user (untrusted observed content):";
pub const PENDING_REF_PREFIX: &str = "pending://";
pub const MAX_ATTACHMENT_BYTES: usize = 24 * 1024 * 1024;
/// Append the attachment trailer (no-op without paths).
pub fn with_attachments(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    let body = if text.trim().is_empty() {
        attachment_only_text(paths)
    } else {
        text
    };
    let refs = paths
        .iter()
        .map(|p| format!("- {p}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("{body}\n\n{ATTACHMENT_MARKER}\n{refs}")
}

pub fn upload_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let tail: String = cleaned
        .chars()
        .rev()
        .take(80)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if tail.is_empty() {
        "upload".to_owned()
    } else {
        tail
    }
}

pub fn pending_ref(upload_id: &str, name: &str) -> String {
    format!("{PENDING_REF_PREFIX}{upload_id}/{name}")
}

pub fn parse_pending_ref(reference: &str) -> Option<(&str, &str)> {
    let body = reference.strip_prefix(PENDING_REF_PREFIX)?;
    let (id, name) = body.split_once('/')?;
    (!id.is_empty() && !name.is_empty()).then_some((id, name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppshotLabel {
    pub app_name: String,
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserImage {
    pub path: String,
    pub name: String,
    pub appshot: Option<AppshotLabel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUserMessage {
    pub text: String,
    pub images: Vec<UserImage>,
}

pub fn visible_text(text: &str) -> &str {
    match text.find(APPSHOT_MARKER) {
        Some(at) => text[..at].trim(),
        None => text,
    }
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(
        tag[start..end]
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn appshot_labels(text: &str) -> HashMap<String, AppshotLabel> {
    let Some(at) = text.find(APPSHOT_MARKER) else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    let mut rest = &text[at + APPSHOT_MARKER.len()..];
    while let Some(open) = rest.find("<appshot ") {
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let tag = &rest[open..open + close];
        if let (Some(image), Some(app)) = (attribute(tag, "image"), attribute(tag, "app"))
            && !app.trim().is_empty()
        {
            out.insert(
                image,
                AppshotLabel {
                    app_name: app,
                    window_title: attribute(tag, "window-title").filter(|t| !t.is_empty()),
                },
            );
        }
        rest = &rest[open + close..];
    }
    out
}

pub fn parse_user_message(content: &str) -> ParsedUserMessage {
    let labels = appshot_labels(content);
    let lines: Vec<&str> = content.split('\n').collect();
    let marker = (1..lines.len()).find(|&ix| {
        let line = lines[ix].trim();
        lines[ix - 1].trim().is_empty()
            && line
                .to_lowercase()
                .starts_with("attached images (local files")
            && line.ends_with("):")
    });
    let Some(marker) = marker else {
        return ParsedUserMessage {
            text: visible_text(content).to_owned(),
            images: Vec::new(),
        };
    };
    let images: Vec<UserImage> = lines[marker + 1..]
        .iter()
        .filter_map(|line| {
            let path = line.trim().strip_prefix("- ")?.trim();
            (!path.is_empty()).then(|| UserImage {
                path: path.to_owned(),
                name: path
                    .rsplit('/')
                    .next()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("image")
                    .to_owned(),
                appshot: labels.get(path).cloned(),
            })
        })
        .collect();
    if images.is_empty() {
        return ParsedUserMessage {
            text: visible_text(content).to_owned(),
            images,
        };
    }
    let body = lines[..marker - 1].join("\n");
    let visible = visible_text(body.trim()).to_owned();
    ParsedUserMessage {
        text: if is_attachment_only_text(&visible) {
            String::new()
        } else {
            visible
        },
        images,
    }
}

pub fn queue_visible_text(text: &str, attachments: &[String]) -> String {
    if attachments.is_empty() {
        return visible_text(text).to_owned();
    }
    let parsed = parse_user_message(text);
    if parsed.text.is_empty() {
        attachment_only_text(attachments).to_owned()
    } else {
        parsed.text
    }
}

/// What tells this content from a later one at the same path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Revision {
    /// There is no later one.
    Final,
    At(String),
    /// An older host does not say.
    Unsaid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostFile {
    pub bytes: Arc<Vec<u8>>,
    pub revision: Revision,
    /// A lighter copy of a picture, and not the file itself.
    pub reduced: bool,
}

impl HostFile {
    pub(crate) fn lasting(bytes: Arc<Vec<u8>>) -> Self {
        Self {
            bytes,
            revision: Revision::Final,
            reduced: false,
        }
    }
}

/// A page an agent published is named by its content's hash, on hosts of every age.
pub(crate) fn named_by_content(path: &str, bytes: &[u8]) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    name == format!("{:x}.html", Sha256::digest(bytes))
}

pub(crate) struct AttachmentCache {
    budget: usize,
    inner: Mutex<CacheInner>,
    kept: Option<Arc<Kept>>,
    downloads: Downloads,
    /// What follows each open chat's pages.
    open_chats: Mutex<HashMap<String, CancellationToken>>,
}

#[derive(Default)]
struct CacheInner {
    bytes: usize,
    map: HashMap<(String, String), HostFile>,
    order: VecDeque<(String, String)>,
}

impl AttachmentCache {
    pub(crate) fn new(budget: usize, config: &ClientConfig, credentials: &Credentials) -> Self {
        let account = format!("{}@{}", credentials.user_id(), credentials.org_id());
        Self {
            budget,
            inner: Mutex::new(CacheInner::default()),
            kept: (!credentials.is_demo())
                .then(|| Arc::new(Kept::open(&config.data_dir, &account))),
            downloads: Downloads::default(),
            open_chats: Mutex::default(),
        }
    }

    fn opened(&self, chat_id: &str, stop: CancellationToken) -> Option<CancellationToken> {
        lock(&self.open_chats).insert(chat_id.to_owned(), stop)
    }

    /// From memory or this device's disk.
    async fn find(&self, device_id: &str, path: &str) -> Option<HostFile> {
        if let Some(hit) = self.held(device_id, path) {
            return Some(hit);
        }
        let (kept, name) = (self.kept.clone()?, format!("{device_id}\n{path}"));
        let file = tokio::task::spawn_blocking(move || kept.get(&name))
            .await
            .ok()??;
        self.hold(device_id, path, file.clone());
        Some(file)
    }

    async fn keep(&self, device_id: &str, path: &str, file: &HostFile) {
        self.hold(device_id, path, file.clone());
        if let Some(kept) = self.kept.clone() {
            let (name, file) = (format!("{device_id}\n{path}"), file.clone());
            let _ = tokio::task::spawn_blocking(move || kept.put(&name, &file)).await;
        }
    }

    async fn forget(&self, device_id: &str, path: &str) {
        let key = (device_id.to_owned(), path.to_owned());
        {
            let mut inner = lock(&self.inner);
            if let Some(old) = inner.map.remove(&key) {
                inner.bytes -= old.bytes.len();
                inner.order.retain(|k| *k != key);
            }
        }
        if let Some(kept) = self.kept.clone() {
            let name = format!("{device_id}\n{path}");
            let _ = tokio::task::spawn_blocking(move || kept.forget(&name)).await;
        }
    }

    pub(crate) fn get(&self, device_id: &str, path: &str) -> Option<Arc<Vec<u8>>> {
        self.held(device_id, path).map(|file| file.bytes)
    }

    fn held(&self, device_id: &str, path: &str) -> Option<HostFile> {
        let mut inner = lock(&self.inner);
        let key = (device_id.to_owned(), path.to_owned());
        let hit = inner.map.get(&key).cloned()?;
        if let Some(at) = inner.order.iter().position(|k| *k == key) {
            inner.order.remove(at);
        }
        inner.order.push_back(key);
        Some(hit)
    }

    /// This device's own file on its way to a host: held, not kept.
    pub(crate) fn put(&self, device_id: &str, path: &str, data: Arc<Vec<u8>>) {
        self.hold(device_id, path, HostFile::lasting(data));
    }

    fn hold(&self, device_id: &str, path: &str, file: HostFile) {
        let mut inner = lock(&self.inner);
        let key = (device_id.to_owned(), path.to_owned());
        inner.bytes += file.bytes.len();
        if let Some(old) = inner.map.insert(key.clone(), file) {
            inner.bytes -= old.bytes.len();
            if let Some(at) = inner.order.iter().position(|k| *k == key) {
                inner.order.remove(at);
            }
        }
        inner.order.push_back(key);
        while inner.bytes > self.budget && inner.order.len() > 1 {
            let Some(oldest) = inner.order.pop_front() else {
                break;
            };
            if let Some(evicted) = inner.map.remove(&oldest) {
                inner.bytes -= evicted.bytes.len();
            }
        }
    }

    pub(crate) fn clear(&self) {
        *lock(&self.inner) = CacheInner::default();
        if let Some(kept) = &self.kept {
            kept.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailer_round_trips() {
        let paths = vec!["/tmp/a.png".to_owned(), pending_ref("u1", "b.png")];
        let text = with_attachments("look", &paths);
        let parsed = parse_user_message(&text);
        assert_eq!(parsed.text, "look");
        assert_eq!(parsed.images.len(), 2);
        assert_eq!(parsed.images[1].name, "b.png");
        assert_eq!(parse_pending_ref(&paths[1]), Some(("u1", "b.png")));
        let only = with_attachments("", &paths[..1]);
        assert_eq!(parse_user_message(&only).text, "");
        assert_eq!(queue_visible_text(&only, &paths[..1]), ATTACHMENT_ONLY_TEXT);
        let files = format!(
            "{FILE_ATTACHMENT_ONLY_TEXT}\n\n{ATTACHMENT_MARKER}\n- /tmp/ab12cd34-notes.zip"
        );
        assert_eq!(parse_user_message(&files).text, "");
        let paste = vec![pending_ref("u2", "Pasted_text_1.txt")];
        assert!(with_attachments(" ", &paste).starts_with(FILE_ATTACHMENT_ONLY_TEXT));
        assert_eq!(queue_visible_text(&with_attachments("", &paste), &paste), FILE_ATTACHMENT_ONLY_TEXT);
    }

    #[test]
    fn appshot_context_stays_hidden() {
        let text = format!(
            "Compare.{APPSHOT_MARKER}\n<appshot app=\"Notes\" window-title=\"Plan\" image=\"/a.png\">SECRET</appshot>"
        );
        let full = with_attachments(&text, &["/a.png".to_owned()]);
        let parsed = parse_user_message(&full);
        assert_eq!(parsed.text, "Compare.");
        assert_eq!(parsed.images[0].appshot.as_ref().unwrap().app_name, "Notes");
        assert!(!parsed.text.contains("SECRET"));
    }

    #[test]
    fn cache_evicts_oldest_over_budget() {
        let demo = Credentials::Demo(Default::default());
        let cache = AttachmentCache::new(10, &ClientConfig::new("", ""), &demo);
        cache.put("d", "a", Arc::new(vec![0; 6]));
        cache.put("d", "b", Arc::new(vec![0; 6]));
        assert!(cache.get("d", "a").is_none());
        assert!(cache.get("d", "b").is_some());
    }
}
