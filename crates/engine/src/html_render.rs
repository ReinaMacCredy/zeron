//! `html_render`: an agent publishes a self-contained HTML page into its own
//! chat. The page is stored under the profile's uploads (the doc only carries
//! a reference), with local images inlined so it survives the files moving.

use std::path::PathBuf;
use std::sync::OnceLock;

use base64::Engine as _;
use regex::Regex;
use sha2::{Digest, Sha256};
use zeron_proto::html_render::{
    HtmlPreview, HtmlPreviewRequest, HtmlRenderRef, MAX_HTML_BYTES, MAX_IMAGE_BYTES,
    MAX_PAGE_BYTES, MAX_TITLE_CHARS, Pick, PreviewAppearance, PreviewInspect, clamp_height,
};

use crate::uploads::Uploads;

#[derive(Debug, PartialEq)]
pub enum PrepareError {
    /// Every message tells the agent what to do next.
    Invalid(String),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PrepareError::Invalid(message) => f.write_str(message),
        }
    }
}

const MIB: f64 = 1024.0 * 1024.0;
const MAX_IMAGE_PATH: usize = 2048;

fn image_mime(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        _ => return None,
    })
}

/// An absolute image path that is a whole quoted string, or an unquoted CSS
/// `url(…)`. URLs, data:, blob: and relative paths never match (t3's rule).
fn local_image_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        let ext = "png|jpe?g|gif|webp|avif|svg|bmp|ico";
        let abs = r"(?:/[^/\s]|[A-Za-z]:[\\/])";
        Regex::new(&format!(
            r#"(?i)"({abs}[^"\r\n]*?\.(?:{ext}))"|'({abs}[^'\r\n]*?\.(?:{ext}))'|`({abs}[^`\r\n]*?\.(?:{ext}))`|url\(\s*({abs}[^\s"'`()]*?\.(?:{ext}))\s*\)"#
        ))
        .expect("valid local image pattern")
    })
}

/// Whether file bytes are an image whatever the file is named, so a renamed
/// file or symlink cannot carry other data (a secret) into a page.
fn is_image_bytes(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(12)];
    head.starts_with(b"\x89PNG")
        || head.starts_with(b"\xff\xd8\xff")
        || head.starts_with(b"GIF8")
        || head.starts_with(b"\0\0\x01\0")
        || (head.starts_with(b"BM") && head.get(6..10) == Some(b"\0\0\0\0"))
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP"))
        || matches!(
            head.get(4..12),
            Some(b"ftypavif" | b"ftypavis" | b"ftypmif1")
        )
        || has_svg_root(&bytes[..bytes.len().min(4096)])
}

fn has_svg_root(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("<?") {
            let Some(end) = after.find("?>") else {
                return false;
            };
            rest = after[end + 2..].trim_start();
        } else if let Some(after) = rest.strip_prefix("<!--") {
            let Some(end) = after.find("-->") else {
                return false;
            };
            rest = after[end + 3..].trim_start();
        } else if rest
            .get(..9)
            .is_some_and(|head| head.eq_ignore_ascii_case("<!doctype"))
        {
            let Some(end) = rest.find('>') else {
                return false;
            };
            rest = rest[end + 1..].trim_start();
        } else {
            return rest.strip_prefix("<svg").is_some_and(|after| {
                after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
            });
        }
    }
}

/// Inline local images as data URIs. `strict` (publish) refuses a page with
/// unreadable images; a preview keeps going and reports them.
pub fn inline_local_images(
    html: &str,
    strict: bool,
) -> Result<(String, Vec<String>), PrepareError> {
    let mut out = String::with_capacity(html.len());
    let mut missing = Vec::new();
    let mut last = 0;
    let mut cache: std::collections::HashMap<String, Option<String>> = Default::default();
    for captures in local_image_pattern().captures_iter(html) {
        let Some(found) = (1..=4).find_map(|i| captures.get(i)) else {
            continue;
        };
        let reference = found.as_str();
        if reference.len() > MAX_IMAGE_PATH {
            continue;
        }
        let path = if reference.as_bytes().get(1) == Some(&b':') {
            reference.replace("\\\\", "\\")
        } else {
            reference.to_owned()
        };
        let data = match cache.get(&path) {
            Some(data) => data.clone(),
            None => {
                let data = read_image(&path)?;
                cache.insert(path.clone(), data.clone());
                data
            }
        };
        let Some(data) = data else {
            if !missing.contains(&path) {
                missing.push(path);
            }
            continue;
        };
        out.push_str(&html[last..found.start()]);
        out.push_str(&data);
        last = found.end();
        if out.len() + html.len() - last > MAX_PAGE_BYTES {
            return Err(page_too_large(out.len() + html.len() - last));
        }
    }
    out.push_str(&html[last..]);
    if strict && !missing.is_empty() {
        return Err(PrepareError::Invalid(format!(
            "These local images could not be read: {}. Use absolute paths to existing image files, or remove them.",
            missing.join(", ")
        )));
    }
    if out.len() > MAX_PAGE_BYTES {
        return Err(page_too_large(out.len()));
    }
    Ok((out, missing))
}

fn page_too_large(bytes: usize) -> PrepareError {
    PrepareError::Invalid(format!(
        "With its images inlined the page is {:.1} MiB; the limit is {:.1} MiB. Use smaller images.",
        bytes as f64 / MIB,
        MAX_PAGE_BYTES as f64 / MIB
    ))
}

/// One open file: its size and kind are checked on the handle that is read,
/// so a file swapped between the checks cannot slip through.
fn read_image(path: &str) -> Result<Option<String>, PrepareError> {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return Ok(None);
    };
    let Ok(meta) = file.metadata() else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err(PrepareError::Invalid(format!(
            "{path} is {:.1} MiB; each local image must be at most {:.1} MiB.",
            meta.len() as f64 / MIB,
            MAX_IMAGE_BYTES as f64 / MIB
        )));
    }
    let mut head = Vec::with_capacity(4096);
    if (&mut file).take(4096).read_to_end(&mut head).is_err() || !is_image_bytes(&head) {
        return Ok(None);
    }
    let mut bytes = head;
    if file
        .take((MAX_IMAGE_BYTES + 1 - bytes.len()) as u64)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_IMAGE_BYTES
    {
        return Ok(None);
    }
    let mime = image_mime(path).unwrap_or("application/octet-stream");
    let (bytes, mime) = match shrink(&bytes) {
        Some((smaller, mime)) if smaller.len() < bytes.len() => (smaller, mime),
        _ => (bytes, mime),
    };
    Ok(Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )))
}

const MAX_INLINE_SIDE: u32 = 2048;
const KEEP_INLINE_BYTES: usize = 256 * 1024;

/// Phones read pages over the relay, where a full-resolution screenshot costs megabytes.
fn shrink(bytes: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    use image::{ImageDecoder, ImageEncoder};
    let reader = std::io::Cursor::new(bytes);
    let limits = image::Limits::default();
    let format = image::guess_format(bytes).ok()?;
    let (width, height) = image::ImageReader::with_format(reader.clone(), format)
        .into_dimensions()
        .ok()?;
    if bytes.len() <= KEEP_INLINE_BYTES && width.max(height) <= MAX_INLINE_SIDE {
        return None;
    }
    let (mut image, icc) = match format {
        image::ImageFormat::Png => {
            let mut decoder = image::codecs::png::PngDecoder::with_limits(reader, limits).ok()?;
            if decoder.is_apng().ok()? {
                return None;
            }
            let icc = decoder.icc_profile().ok().flatten();
            (image::DynamicImage::from_decoder(decoder).ok()?, icc)
        }
        image::ImageFormat::Jpeg => {
            let mut decoder = image::codecs::jpeg::JpegDecoder::new(reader).ok()?;
            decoder.set_limits(limits).ok()?;
            let orientation = decoder.orientation().ok()?;
            let icc = decoder.icc_profile().ok().flatten();
            let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
            image.apply_orientation(orientation);
            (image, icc)
        }
        _ => return None,
    };
    if image.width().max(image.height()) > MAX_INLINE_SIDE {
        image = image.resize(
            MAX_INLINE_SIDE,
            MAX_INLINE_SIDE,
            image::imageops::FilterType::Lanczos3,
        );
    }
    let mut out = Vec::new();
    let opaque = !image.color().has_alpha() || image.to_rgba8().pixels().all(|p| p.0[3] == 255);
    if opaque {
        let rgb = image.to_rgb8();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
        if let Some(icc) = icc {
            let _ = encoder.set_icc_profile(icc);
        }
        encoder
            .write_image(
                &rgb,
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some((out, "image/jpeg"))
    } else {
        let rgba = image.to_rgba8();
        let mut encoder = image::codecs::png::PngEncoder::new_with_quality(
            &mut out,
            image::codecs::png::CompressionType::Best,
            image::codecs::png::FilterType::Adaptive,
        );
        if let Some(icc) = icc {
            let _ = encoder.set_icc_profile(icc);
        }
        encoder
            .write_image(
                &rgba,
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        Some((out, "image/png"))
    }
}

/// Checks the agent's arguments before anything touches disk.
pub fn validate(html: &str, title: &str) -> Result<String, PrepareError> {
    if html.trim().is_empty() {
        return Err(PrepareError::Invalid(
            "html is empty; pass a complete HTML document.".into(),
        ));
    }
    if html.len() > MAX_HTML_BYTES {
        return Err(PrepareError::Invalid(format!(
            "html is {} bytes; the limit is {MAX_HTML_BYTES}. Move large data out of the page or inline less.",
            html.len()
        )));
    }
    page_title(title)
}

fn page_title(title: &str) -> Result<String, PrepareError> {
    let title: String = title.trim().chars().take(MAX_TITLE_CHARS).collect();
    if title.is_empty() {
        return Err(PrepareError::Invalid(
            "title is empty; give the page a short name.".into(),
        ));
    }
    Ok(title)
}

/// The key the engine matches a published page to its tool call by: the
/// agent's own html, before images were inlined.
pub fn html_key(html: &str) -> String {
    format!("{:x}", Sha256::digest(html.as_bytes()))
}

fn chat_dir(uploads: &Uploads, chat_id: &str) -> PathBuf {
    let plain = chat_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let name = if plain {
        chat_id.to_owned()
    } else {
        chat_id.bytes().map(|b| format!("{b:02x}")).collect()
    };
    uploads.dir().join("html").join(name)
}

/// Stores a prepared page for `chat_id` and returns its reference.
pub fn publish(
    uploads: &Uploads,
    chat_id: &str,
    html: &str,
    title: &str,
    height: f64,
) -> Result<HtmlRenderRef, PrepareError> {
    let title = validate(html, title)?;
    // (Trimmed, so an agent that writes out a file it read makes the file's page: see `holders`.)
    let (page, _) = inline_local_images(html.trim(), true)?;
    let path = store_page(uploads, chat_id, page.as_bytes())
        .map_err(|_| PrepareError::Invalid("The page could not be saved. Try again.".into()))?;
    Ok(HtmlRenderRef {
        path,
        title,
        height: clamp_height(height),
        url: None,
        groups: zeron_proto::html_render::pick_groups(&page),
        closed: false,
        shown_in: Vec::new(),
        from: None,
    })
}

/// A running local dev server shown live; nothing is stored.
pub fn live_page(url: &str, title: &str, height: f64) -> Result<HtmlRenderRef, PrepareError> {
    let live = zeron_proto::html_render::live_url(url).map_err(PrepareError::Invalid)?;
    Ok(HtmlRenderRef {
        path: String::new(),
        title: page_title(title)?,
        height: clamp_height(height),
        url: Some(live.url.to_owned()),
        groups: Vec::new(),
        closed: false,
        shown_in: Vec::new(),
        from: None,
    })
}

/// A chat that copies another's history (fork, side chat) gets its own copy
/// of each page, so deleting either chat never takes the other's pages. The chats that show the
/// original do not show the copy.
pub fn adopt_pages(uploads: &Uploads, chat_id: &str, entry: &mut zeron_doc::SessionMessageEntry) {
    for part in &mut entry.parts {
        let (zeron_doc::MessagePart::Tool {
            html_render: Some(page),
            ..
        }
        | zeron_doc::MessagePart::Page {
            html_render: page, ..
        }) = part
        else {
            continue;
        };
        page.shown_in.clear();
        if let Some(path) = adopt_file(uploads, chat_id, &page.path) {
            page.path = path;
        }
    }
}

/// `chat_id`'s own copy of a page stored on this device.
pub fn adopt_file(uploads: &Uploads, chat_id: &str, path: &str) -> Option<String> {
    let source = PathBuf::from(path);
    let name = source
        .starts_with(uploads.dir().join("html"))
        .then(|| source.file_name())
        .flatten()?;
    let dir = chat_dir(uploads, chat_id);
    let target = dir.join(name);
    let copied = target.exists()
        || (std::fs::create_dir_all(&dir).is_ok()
            && (std::fs::hard_link(&source, &target).is_ok()
                || std::fs::copy(&source, &target).is_ok()));
    copied.then(|| target.to_string_lossy().into_owned())
}

/// Stores a finished page read from another device.
pub fn store_page(uploads: &Uploads, chat_id: &str, page: &[u8]) -> std::io::Result<String> {
    use std::io::Write;
    let dir = chat_dir(uploads, chat_id);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{:x}.html", Sha256::digest(page)));
    let mut temporary = tempfile::NamedTempFile::new_in(&dir)?;
    temporary.write_all(page)?;
    temporary.as_file().sync_all()?;
    temporary.persist(&path)?;
    Ok(path.to_string_lossy().into_owned())
}

/// The other chats that hold this very document, the first to store it first.
pub fn holders(uploads: &Uploads, page: &HtmlRenderRef) -> Vec<String> {
    let path = std::path::Path::new(&page.path);
    let (Some(own), Some(file)) = (path.parent(), path.file_name()) else {
        return Vec::new();
    };
    let Ok(chats) = std::fs::read_dir(uploads.dir().join("html")) else {
        return Vec::new();
    };
    let mut found: Vec<_> = chats
        .flatten()
        .filter(|chat| chat.path() != own)
        .filter_map(|chat| {
            let at = std::fs::metadata(chat.path().join(file)).ok()?.modified().ok()?;
            Some((at, chat.file_name().to_string_lossy().into_owned()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, chat)| chat).collect()
}

/// A deleted chat takes its pages with it.
pub fn remove_chat_pages(uploads: &Uploads, chat_id: &str) {
    if chat_id.is_empty() {
        return;
    }
    let dir = chat_dir(uploads, chat_id);
    if dir.exists()
        && let Err(error) = std::fs::remove_dir_all(&dir)
    {
        tracing::warn!(chat = %chat_id, %error, "html render pages not removed");
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenPage {
    pub title: String,
    pub groups_left: Vec<String>,
}

/// A page as its chat's transcript leaves it.
#[derive(Debug, Clone)]
pub struct Shown {
    pub entry: String,
    pub part: String,
    pub page: HtmlRenderRef,
    pub sent: Vec<Pick>,
    /// A later page of the same title took its place.
    pub replaced: bool,
}

impl Shown {
    pub fn closed(&self) -> bool {
        self.replaced || self.page.closed
    }

    pub fn groups_left(&self) -> Vec<String> {
        let sent = |group: &String| self.sent.iter().any(|p| p.group.as_ref() == Some(group));
        self.page
            .groups
            .iter()
            .filter(|g| !sent(g))
            .cloned()
            .collect()
    }
}

/// Every page of a transcript with what was sent on it, oldest first; `waiting` are messages
/// still on their way into it.
pub fn shown_pages<'a>(
    entries: impl IntoIterator<Item = &'a zeron_doc::SessionMessageEntry>,
    waiting: &[String],
) -> Vec<Shown> {
    use zeron_doc::{MessagePart, MessageRole};
    use zeron_proto::html_render::{sent_picks, title_key};
    let mut pages: Vec<Shown> = Vec::new();
    let take = |pages: &mut Vec<Shown>, text: &str| {
        for (card, picks) in sent_picks(text) {
            let key = title_key(&card);
            if let Some(page) = pages
                .iter_mut()
                .find(|p| !p.replaced && title_key(&p.page.title) == key)
            {
                page.sent.extend(picks);
            }
        }
    };
    for entry in entries {
        for part in &entry.parts {
            match (&entry.role, part) {
                (MessageRole::User, MessagePart::Text { text, .. }) => take(&mut pages, text),
                (MessageRole::Assistant | MessageRole::System, part) => {
                    let Some(page) = part.html_page() else {
                        continue;
                    };
                    let key = title_key(&page.title);
                    for earlier in &mut pages {
                        earlier.replaced |= title_key(&earlier.page.title) == key;
                    }
                    pages.push(Shown {
                        entry: entry.continuation_of.as_ref().unwrap_or(&entry.id).clone(),
                        part: part.id().to_owned(),
                        sent: page
                            .from
                            .as_ref()
                            .map(|f| f.sent.clone())
                            .unwrap_or_default(),
                        page: page.clone(),
                        replaced: false,
                    });
                }
                _ => {}
            }
        }
    }
    for text in waiting {
        take(&mut pages, text);
    }
    pages
}

/// Pages with groups left that nobody closed; a page shown before groups were recorded never counts.
pub fn open_pages(entries: &[zeron_doc::SessionMessageEntry]) -> Vec<OpenPage> {
    shown_pages(entries, &[])
        .into_iter()
        .filter(|page| !page.closed())
        .map(|page| OpenPage {
            groups_left: page.groups_left(),
            title: page.page.title,
        })
        .filter(|page| !page.groups_left.is_empty())
        .collect()
}

pub fn open_pages_words(open: &[OpenPage]) -> String {
    if open.is_empty() {
        return "No pages are open.".into();
    }
    let pages: Vec<String> = open
        .iter()
        .map(|p| format!("\"{}\" ({} left)", p.title, p.groups_left.join(", ")))
        .collect();
    format!("Open pages: {}.", pages.join(", "))
}

pub fn check_close(
    entries: &[zeron_doc::SessionMessageEntry],
    close: &[String],
) -> Result<(), String> {
    let shown = shown_pages(entries, &[]);
    let unknown: Vec<&str> = close
        .iter()
        .map(|t| t.trim())
        .filter(|t| {
            let key = zeron_proto::html_render::title_key(t);
            !shown
                .iter()
                .any(|p| zeron_proto::html_render::title_key(&p.page.title) == key)
        })
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(format!(
        "`close` names no page shown in this chat: \"{}\". {}",
        unknown.join("\", \""),
        open_pages_words(&open_pages(entries))
    ))
}

const NO_PREVIEW_HOST: &str = "html_preview needs the Zeron desktop app open on this machine, so the page was not checked. html_render still works.";
const PREVIEW_HOST_LOST: &str =
    "The Zeron desktop app closed before the preview finished. Try again.";
const PREVIEW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

type PreviewReply = Result<HtmlPreview, String>;

struct LivePreviewHost {
    id: u64,
    items: tokio::sync::mpsc::UnboundedSender<HtmlPreviewRequest>,
    pending: std::collections::HashMap<String, tokio::sync::oneshot::Sender<PreviewReply>>,
}

/// Hands pages to the attached desktop app, which owns the web engine, and
/// waits for its screenshot. The newest app to attach serves previews.
#[derive(Default)]
pub struct PreviewHost {
    live: std::sync::Mutex<Option<LivePreviewHost>>,
    next_id: std::sync::atomic::AtomicU64,
}

struct PreviewRegistration {
    host: std::sync::Arc<PreviewHost>,
    id: u64,
}

impl PreviewHost {
    fn live(&self) -> std::sync::MutexGuard<'_, Option<LivePreviewHost>> {
        self.live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn fail_all(host: LivePreviewHost) {
        for (_, pending) in host.pending {
            let _ = pending.send(Err(PREVIEW_HOST_LOST.into()));
        }
    }

    /// The desktop app's request stream; the registration ends with it. A
    /// second app is refused while one is attached, so nothing else can take
    /// over the pages (and inlined local images) being previewed.
    pub fn register(
        self: &std::sync::Arc<Self>,
    ) -> Result<futures::stream::BoxStream<'static, HtmlPreviewRequest>, String> {
        use futures::StreamExt;
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1;
        let (items, received) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut live = self.live();
            if live.is_some() {
                return Err(
                    "Another Zeron desktop app already previews pages for this engine.".into(),
                );
            }
            *live = Some(LivePreviewHost {
                id,
                items,
                pending: Default::default(),
            });
        }
        let registration = PreviewRegistration {
            host: self.clone(),
            id,
        };
        Ok(futures::stream::unfold(
            (received, registration),
            |(mut received, registration)| async move {
                received
                    .recv()
                    .await
                    .map(|item| (item, (received, registration)))
            },
        )
        .boxed())
    }

    pub fn respond(&self, id: &str, reply: PreviewReply) {
        let sender = self
            .live()
            .as_mut()
            .and_then(|live| live.pending.remove(id));
        if let Some(sender) = sender {
            let _ = sender.send(reply);
        }
    }

    pub async fn preview(
        &self,
        html: String,
        width: u32,
        appearance: PreviewAppearance,
        inspect: PreviewInspect,
    ) -> PreviewReply {
        self.request(html, None, width, appearance, inspect).await
    }

    async fn request(
        &self,
        html: String,
        url: Option<String>,
        width: u32,
        appearance: PreviewAppearance,
        inspect: PreviewInspect,
    ) -> PreviewReply {
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            let mut live = self.live();
            let live = live.as_mut().ok_or(NO_PREVIEW_HOST)?;
            let request = HtmlPreviewRequest {
                id: id.clone(),
                html,
                url,
                width,
                appearance,
                inspect,
            };
            if live.items.send(request).is_err() {
                return Err(NO_PREVIEW_HOST.into());
            }
            live.pending.insert(id.clone(), tx);
        }
        match tokio::time::timeout(PREVIEW_TIMEOUT, rx).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => Err(PREVIEW_HOST_LOST.into()),
            Err(_) => {
                if let Some(live) = self.live().as_mut() {
                    live.pending.remove(&id);
                }
                Err("The preview took longer than 30 seconds. Simplify the page or check its scripts, then try again.".into())
            }
        }
    }
}

impl Drop for PreviewRegistration {
    fn drop(&mut self) {
        let lost = {
            let mut live = self.host.live();
            match live.as_ref() {
                Some(current) if current.id == self.id => live.take(),
                _ => None,
            }
        };
        if let Some(lost) = lost {
            PreviewHost::fail_all(lost);
        }
    }
}

pub use zeron_proto::html_render::workspace_page;

/// Inlines what images it can and lays the page out in the desktop app.
pub async fn preview(
    host: &PreviewHost,
    html: String,
    width: Option<u32>,
    appearance: Option<PreviewAppearance>,
    inspect: PreviewInspect,
) -> Result<HtmlPreview, String> {
    validate(&html, "preview").map_err(|e| e.to_string())?;
    inspect.validate()?;
    let (page, missing) = tokio::task::spawn_blocking(move || inline_local_images(&html, false))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let mut preview = host
        .preview(
            page,
            zeron_proto::html_render::preview_width(width),
            appearance.unwrap_or_default(),
            inspect,
        )
        .await?;
    preview.missing_images = missing;
    Ok(preview)
}

/// Lays out a running local dev server the way `html_render` `url` shows it.
pub async fn preview_url(
    host: &PreviewHost,
    url: &str,
    width: Option<u32>,
    appearance: Option<PreviewAppearance>,
    inspect: PreviewInspect,
) -> Result<HtmlPreview, String> {
    let live = zeron_proto::html_render::live_url(url)?;
    inspect.validate()?;
    host.request(
        String::new(),
        Some(live.url.to_owned()),
        zeron_proto::html_render::preview_width(width),
        appearance.unwrap_or_default(),
        inspect,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";

    #[test]
    fn local_images_inline_in_every_spelling_and_urls_stay() {
        let dir = tempfile::tempdir().unwrap();
        let shot = dir.path().join("shot.png");
        std::fs::write(&shot, PNG).unwrap();
        let p = shot.to_string_lossy();
        let html = format!(
            r#"<img src="{p}"><div style="background:url({p})"></div><script>let s='{p}';</script><img src="https://cdn.test/a.png"><img src="rel/b.png">"#
        );
        let (out, missing) = inline_local_images(&html, true).unwrap();
        assert!(missing.is_empty());
        assert_eq!(out.matches("data:image/png;base64,").count(), 3);
        assert!(out.contains("https://cdn.test/a.png"));
        assert!(out.contains("rel/b.png"));
        assert!(!out.contains(&*p));
    }

    #[test]
    fn large_screenshots_inline_downsized_and_transparency_stays_png() {
        let dir = tempfile::tempdir().unwrap();
        let opaque = dir.path().join("shot.png");
        let mut shot = image::RgbaImage::new(3456, 2234);
        for (x, y, px) in shot.enumerate_pixels_mut() {
            *px = image::Rgba([
                (x * 7 % 251) as u8,
                (y * 13 % 241) as u8,
                ((x ^ y) % 239) as u8,
                255,
            ]);
        }
        shot.save(&opaque).unwrap();
        let clear = dir.path().join("cutout.png");
        let mut cutout = image::RgbaImage::from_pixel(2400, 600, image::Rgba([40, 90, 200, 255]));
        cutout.put_pixel(10, 10, image::Rgba([0, 0, 0, 0]));
        cutout.save(&clear).unwrap();
        let html = format!(
            r#"<img src="{}"><img src="{}">"#,
            opaque.display(),
            clear.display()
        );
        let (out, _) = inline_local_images(&html, true).unwrap();
        let images: Vec<(String, image::DynamicImage)> = out
            .split("data:")
            .skip(1)
            .map(|uri| {
                let (mime, rest) = uri.split_once(";base64,").unwrap();
                let data = rest.split('"').next().unwrap();
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .unwrap();
                (mime.to_owned(), image::load_from_memory(&bytes).unwrap())
            })
            .collect();
        assert_eq!(images[0].0, "image/jpeg");
        assert_eq!((images[0].1.width(), images[0].1.height()), (2048, 1324));
        assert_eq!(images[1].0, "image/png");
        assert_eq!((images[1].1.width(), images[1].1.height()), (2048, 512));
        assert!(
            out.len() < std::fs::metadata(&opaque).unwrap().len() as usize / 2,
            "page is {} bytes",
            out.len()
        );
    }

    #[test]
    fn a_renamed_secret_never_rides_in_as_an_image() {
        let dir = tempfile::tempdir().unwrap();
        let secret = dir.path().join("id_rsa.png");
        std::fs::write(&secret, b"-----BEGIN OPENSSH PRIVATE KEY-----").unwrap();
        let html = format!(r#"<img src="{}">"#, secret.display());
        assert!(
            matches!(inline_local_images(&html, true), Err(PrepareError::Invalid(m)) if m.contains("could not be read"))
        );
        let (out, missing) = inline_local_images(&html, false).unwrap();
        assert_eq!(out, html);
        assert_eq!(missing, vec![secret.to_string_lossy().into_owned()]);
    }

    #[test]
    fn svg_is_recognized_by_its_root_element() {
        assert!(is_image_bytes(
            b"<?xml version=\"1.0\"?><!-- x --><svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ));
        assert!(!is_image_bytes(b"<html><svg></svg></html>"));
    }

    #[test]
    fn publish_stores_the_page_per_chat_and_delete_removes_it() {
        let root = tempfile::tempdir().unwrap();
        let uploads = Uploads::from_root(root.path());
        let page = publish(&uploads, "c/1", "<p>hi</p>", "  Chart  ", 5000.0).unwrap();
        assert_eq!(page.title, "Chart");
        assert_eq!(page.height, 2000);
        let path = PathBuf::from(&page.path);
        assert!(path.starts_with(root.path().join("html").join("632f31")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "<p>hi</p>");
        remove_chat_pages(&uploads, "");
        assert!(
            path.exists(),
            "an empty chat id never removes every chat's pages"
        );
        let mut entry = zeron_doc::SessionMessageEntry {
            id: "e1".into(),
            role: zeron_doc::MessageRole::Assistant,
            parts: vec![zeron_doc::MessagePart::Tool {
                chats: Vec::new(),
                privacy_suppressed: false,
                execution_key: None,
                id: "p1".into(),
                call: zeron_proto::ToolCall::Mcp {
                    server: "zeron".into(),
                    tool: "html_render".into(),
                    input: None,
                },
                is_error: false,
                resolved: true,
                output: None,
                diff: None,
                output_ref: None,
                output_bytes: None,
                review: None,
                diff_ref: None,
                diff_stats: None,
                subagent_ref: None,
                subagent_status: None,
                subagent_tail: None,
                html_render: Some(page.clone()),
                delegate_route: None,
                exit_code: None,
                output_truncated: false,
                output_lines: None,
                preview_paths: Vec::new(),
                called_at_ms: None,
                script: None,
            }],
            created_at: 0,
            device_id: "dev".into(),
            status: None,
            continuation_of: None,
            from_chat_id: None,
            fork_import: false,
            answers_request_id: None,
            duration_ms: None,
        };
        adopt_pages(&uploads, "fork-1", &mut entry);
        let zeron_doc::MessagePart::Tool {
            html_render: Some(adopted),
            ..
        } = &entry.parts[0]
        else {
            panic!("tool part");
        };
        assert!(adopted.path.contains("fork-1"));
        remove_chat_pages(&uploads, "c/1");
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(&adopted.path).unwrap(),
            "<p>hi</p>",
            "the fork keeps its page after the source chat is deleted"
        );
    }

    #[test]
    fn svg_sniffing_never_panics_on_multibyte_text() {
        assert!(!is_image_bytes("<!dé".as_bytes()));
        assert!(!is_image_bytes("é<svg".as_bytes()));
    }

    #[tokio::test]
    async fn previews_reach_the_attached_desktop_app_and_fail_cleanly_without_one() {
        use futures::StreamExt;
        let host = std::sync::Arc::new(PreviewHost::default());
        assert_eq!(
            preview(&host, "<p>x</p>".into(), None, None, Default::default()).await,
            Err(NO_PREVIEW_HOST.into())
        );
        let first = host.register().unwrap();
        assert!(host.register().is_err(), "a second app never takes over");
        drop(first);
        let mut second = host.register().unwrap();
        let answer = {
            let host = host.clone();
            tokio::spawn(async move {
                let request = second.next().await.unwrap();
                assert_eq!(request.width, zeron_proto::html_render::MAX_PREVIEW_WIDTH);
                assert_eq!(request.appearance, PreviewAppearance::Dark);
                host.respond(
                    &request.id,
                    Ok(HtmlPreview {
                        width: request.width,
                        content_height: 300,
                        captured_height: 300,
                        console_messages: vec![],
                        missing_images: vec![],
                        png: "iVBOR".into(),
                        tree: None,
                        crop: None,
                        steps: vec![],
                    }),
                );
                second
            })
        };
        let shot = preview(
            &host,
            r#"<img src="/nope/a.png">"#.into(),
            Some(10_000),
            None,
            Default::default(),
        )
        .await
        .unwrap();
        assert_eq!(shot.content_height, 300);
        assert_eq!(shot.missing_images, vec!["/nope/a.png".to_string()]);
        let second = answer.await.unwrap();
        let pending = {
            let host = host.clone();
            tokio::spawn(async move {
                host.preview(
                    "<p>y</p>".into(),
                    400,
                    PreviewAppearance::Light,
                    Default::default(),
                )
                .await
            })
        };
        tokio::task::yield_now().await;
        drop(second);
        assert_eq!(pending.await.unwrap(), Err(PREVIEW_HOST_LOST.into()));
    }

    #[test]
    fn a_workspace_page_never_reads_past_the_chat_folder() {
        use zeron_proto::html_render::{CHAT_FOLDER, CURRENT_FOLDER};
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("repo");
        std::fs::create_dir_all(root.join("mock")).unwrap();
        std::fs::write(root.join("mock/a.html"), "<p>a</p>").unwrap();
        std::fs::write(root.join("notes.txt"), "secret").unwrap();
        std::fs::write(outer.path().join("b.html"), "<p>b</p>").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outer.path().join("b.html"), root.join("link.html")).unwrap();
        let page = |home: Option<&std::path::Path>, path: &str| {
            workspace_page(&root, home, CHAT_FOLDER, path)
        };
        assert_eq!(page(None, "mock/a.html").unwrap(), "<p>a</p>");
        let abs = root.join("mock/a.html");
        assert_eq!(page(None, abs.to_str().unwrap()).unwrap(), "<p>a</p>");
        for outside in ["../b.html", outer.path().join("b.html").to_str().unwrap()] {
            assert!(
                page(None, outside)
                    .unwrap_err()
                    .contains("outside this chat's folder")
            );
        }
        assert!(
            workspace_page(&root, None, CURRENT_FOLDER, "../b.html")
                .unwrap_err()
                .contains("outside the current folder")
        );
        #[cfg(unix)]
        assert!(
            page(None, "link.html").unwrap_err().contains("outside"),
            "a link out of the folder is outside it"
        );
        assert!(page(None, "notes.txt").is_err());
        assert!(page(None, "mock").is_err());
        assert!(page(None, "nope.html").is_err());
        assert!(
            page(Some(&root), "mock/a.html")
                .unwrap_err()
                .contains("this chat's folder is your home folder")
        );
    }

    #[tokio::test]
    async fn preview_inspection_is_checked_before_the_app_sees_it() {
        let host = PreviewHost::default();
        let inspect = PreviewInspect {
            steps: vec![
                serde_json::json!({"wait": 1});
                zeron_proto::html_render::MAX_PREVIEW_STEPS + 1
            ],
            ..Default::default()
        };
        assert!(
            preview(&host, "<p>x</p>".into(), None, None, inspect)
                .await
                .unwrap_err()
                .contains("at most")
        );
        let inspect = PreviewInspect {
            rect: Some(zeron_proto::html_render::PreviewRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 5.0,
            }),
            ..Default::default()
        };
        assert!(
            preview(&host, "<p>x</p>".into(), None, None, inspect)
                .await
                .unwrap_err()
                .contains("rect")
        );
    }

    #[test]
    fn open_pages_are_those_with_groups_left_that_nobody_closed() {
        let page = |id: &str, title: &str, groups: &[&str], closed: bool| {
            serde_json::json!({
                "kind": "tool", "id": id, "resolved": true,
                "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": { "title": title } },
                "htmlRender": { "path": format!("html/{id}.html"), "title": title, "height": 400, "groups": groups, "closed": closed },
            })
        };
        let entry = |id: &str, role: &str, parts: Vec<serde_json::Value>| {
            serde_json::from_value::<zeron_doc::SessionMessageEntry>(serde_json::json!({
                "id": id, "role": role, "parts": parts, "createdAt": 1, "deviceId": "d",
            }))
            .unwrap()
        };
        let said = |id: &str, text: &str| {
            entry(
                id,
                "user",
                vec![serde_json::json!({ "kind": "text", "id": "t", "text": text })],
            )
        };
        let mut entries = vec![
            entry(
                "a1",
                "assistant",
                vec![
                    page("p1", "Gom trang vòng 1", &["A", "B"], false),
                    page("p0", "Notes", &[], false),
                ],
            ),
            said("u1", "discuss it again"),
            entry(
                "a2",
                "assistant",
                vec![page("p2", "Vòng 2", &["A", "B"], false)],
            ),
            said(
                "u2",
                "ok\n\nĐã chọn trong \"Vòng 2\":\nA = A1 (x)\nB = B2 (y)\n\n[a quote]",
            ),
        ];
        let open = open_pages(&entries);
        assert_eq!(
            open,
            [OpenPage {
                title: "Gom trang vòng 1".into(),
                groups_left: vec!["A".into(), "B".into()],
            }]
        );
        let refused = check_close(&entries, &["Vòng 3".into(), "Vòng 2".into()]).unwrap_err();
        assert!(refused.contains("\"Vòng 3\""), "{refused}");
        assert!(
            refused.contains("Open pages: \"Gom trang vòng 1\" (A, B left)."),
            "{refused}"
        );
        assert!(check_close(&entries, &["Notes".into(), " Vòng 2 ".into()]).is_ok());
        entries[0] = entry(
            "a1",
            "assistant",
            vec![page("p1", "Gom trang vòng 1", &["A", "B"], true)],
        );
        assert!(open_pages(&entries).is_empty());
        entries.push(entry(
            "a3",
            "assistant",
            vec![page("p3", "Gom trang vòng 1", &["A"], false)],
        ));
        assert_eq!(open_pages(&entries)[0].groups_left, ["A"]);
        assert_eq!(open_pages_words(&[]), "No pages are open.");
    }

    #[test]
    fn arguments_are_checked_with_actionable_messages() {
        assert!(validate("", "t").is_err());
        assert!(validate("<p>x</p>", "  ").is_err());
        assert!(validate(&"x".repeat(MAX_HTML_BYTES + 1), "t").is_err());
        assert_eq!(
            validate("<p>x</p>", &"t".repeat(300)).unwrap().len(),
            MAX_TITLE_CHARS
        );
        let live = live_page(
            "http://localhost:5391/?capture=zeron-tray",
            " Tray ",
            9_999.0,
        )
        .unwrap();
        assert_eq!(
            live.url.as_deref(),
            Some("http://localhost:5391/?capture=zeron-tray")
        );
        assert_eq!((live.path.as_str(), live.title.as_str()), ("", "Tray"));
        assert_eq!(live.height, zeron_proto::html_render::MAX_HEIGHT);
        assert!(live_page("https://example.com/", "T", 400.0).is_err());
        assert!(live_page("http://localhost:5391/", " ", 400.0).is_err());
    }
}
