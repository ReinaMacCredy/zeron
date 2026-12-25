//! A thread's agent page shown in other chats of the workspace. The page, what was picked on it and
//! whether it is open live in its own thread's transcript. A chat that shows it keeps its own copy of
//! the bytes and of that state, written only here, on the chat's host.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::json;
use zeron_proto::html_render::{
    ClosePickPageParams, HtmlRenderRef, MAX_PAGE_BYTES, PageAnswer, PageFrom, PageNewsParams, Pick,
    SharePageParams, SharedPage, title_key,
};
use zeron_rpc::methods;

use super::delegation::{TITLE_CHARS, one_line};
use super::*;
use crate::html_render::{Shown, shown_pages};
use crate::project_actions::persist_json;

const STORE_FILE: &str = "shown-pages.json";
const DEVICE_CALL: Duration = Duration::from_secs(20);
/// How often news a sleeping device missed is offered again.
const NEWS_RETRY: Duration = Duration::from_secs(30);
/// A tool call binds the page it took within this; after it the page counts as not shown.
const TAKE_WINDOW: Duration = Duration::from_secs(60);
/// A start brings up to date the pages of threads used this lately; the others when they next change.
const RECENT_DAYS: i64 = 2;

/// Thread to the chats that show a page of it, on the hosts of both.
type Links = BTreeMap<String, BTreeSet<String>>;
/// A chat and the thread whose pages it shows.
type Pair = (String, String);
/// What a thread's transcript says of its pages.
type Pages = (Vec<Shown>, Vec<PageAnswer>);

pub struct ShownPages {
    path: PathBuf,
    links: Mutex<Links>,
    /// Pages a running tool call shows itself, by the part that made each once that is known.
    taking: Mutex<HashMap<Pair, (Instant, Option<String>)>>,
    /// Pairs being brought up to date; `true` asks for another round.
    busy: Mutex<HashMap<Pair, bool>>,
    /// Pairs whose chat's device did not hear the last news: it is offered again.
    unheard: Mutex<HashSet<Pair>>,
    /// One writer at a time decides on a chat's cards and titles.
    cards: Mutex<()>,
    /// Deleted threads whose cards were closed.
    gone: Mutex<HashSet<String>>,
    followed: AtomicBool,
}

impl ShownPages {
    pub fn open(root: &Path) -> Result<Self, EngineError> {
        std::fs::create_dir_all(root)?;
        let path = root.join(STORE_FILE);
        let links = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(path = %path.display(), %error, "unreadable shown pages; starting empty");
                Links::new()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Links::new(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            path,
            links: Mutex::new(links),
            taking: Mutex::default(),
            busy: Mutex::default(),
            unheard: Mutex::default(),
            cards: Mutex::default(),
            gone: Mutex::default(),
            followed: AtomicBool::new(false),
        })
    }

    fn change(&self, change: impl FnOnce(&mut Links)) {
        let mut links = lock(&self.links);
        let mut next = links.clone();
        change(&mut next);
        next.retain(|_, chats| !chats.is_empty());
        if next == *links {
            return;
        }
        if let Err(error) = persist_json(&self.path, &next) {
            tracing::warn!(%error, "saving the pages shown in other chats failed");
        }
        *links = next;
    }

    fn link(&self, chat: &str, thread: &str) {
        self.change(|links| {
            links
                .entry(thread.to_owned())
                .or_default()
                .insert(chat.to_owned());
        });
    }

    fn unlink(&self, chat: &str, thread: &str) {
        self.change(|links| {
            if let Some(chats) = links.get_mut(thread) {
                chats.remove(chat);
            }
        });
    }

    fn chats_of(&self, thread: &str) -> Vec<String> {
        lock(&self.links)
            .get(thread)
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    fn threads_in(&self, chat: &str) -> Vec<String> {
        lock(&self.links)
            .iter()
            .filter(|(_, chats)| chats.contains(chat))
            .map(|(thread, _)| thread.clone())
            .collect()
    }

    /// Whether the caller is the one to work on `pair`; if not, whoever does goes round again.
    fn begin(&self, pair: &Pair) -> bool {
        let mut busy = lock(&self.busy);
        if let Some(again) = busy.get_mut(pair) {
            *again = true;
            return false;
        }
        busy.insert(pair.clone(), false);
        true
    }

    fn goes_round_again(&self, pair: &Pair) -> bool {
        let mut busy = lock(&self.busy);
        match busy.get_mut(pair) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                busy.remove(pair);
                false
            }
        }
    }

    /// Whether a running call shows `pair`'s page itself: `part`'s, or any with none given.
    fn taken_by_a_call(&self, pair: &Pair, part: Option<&str>) -> bool {
        let mut taking = lock(&self.taking);
        taking.retain(|_, (since, _)| since.elapsed() < TAKE_WINDOW);
        taking
            .get(pair)
            .is_some_and(|(_, taken)| match (taken, part) {
                (Some(taken), Some(part)) => taken == part,
                _ => true,
            })
    }
}

/// A page as another device is told of it.
fn shared(shown: &Shown) -> SharedPage {
    SharedPage {
        entry: shown.entry.clone(),
        part: shown.part.clone(),
        page: HtmlRenderRef {
            closed: shown.closed(),
            ..shown.page.clone()
        },
        sent: shown.sent.clone(),
    }
}

/// What the person answered on one page, as the chat's line and its agent read it.
fn picks_words(picks: &[Pick]) -> String {
    let words: Vec<String> = picks
        .iter()
        .map(|pick| match &pick.group {
            Some(group) => format!("{group} = {} ({})", pick.code, pick.label),
            None => pick.label.clone(),
        })
        .collect();
    words.join(", ")
}

impl DocHost {
    pub fn set_shown_pages(&self, pages: ShownPages) {
        let _ = self.inner.shown_pages.set(pages);
    }

    fn shown_pages(&self) -> Option<&ShownPages> {
        self.inner.shown_pages.get()
    }

    /// The pages of `thread` as this device's copy has them, messages still on their way in
    /// included, and the messages that answered some.
    fn pages_of(&self, thread: &str) -> Result<Pages, EngineError> {
        let handle = self.open(thread)?;
        let entries = handle.doc.read_entries_shared()?;
        let said: HashSet<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        let mut waiting: Vec<String> = handle
            .doc
            .read_queue()?
            .into_iter()
            .filter(|row| from_the_person(row) && !said.contains(row.id.as_str()))
            .map(|row| row.text)
            .collect();
        for command in handle.doc.read_commands()? {
            if command.status != SessionCommandStatus::Pending {
                continue;
            }
            match command.payload {
                SessionCommandPayload::Run {
                    request,
                    message_id,
                } if !said.contains(message_id.as_str()) => {
                    waiting.push(request.prompt);
                }
                SessionCommandPayload::Steer { prompt, message_id }
                    if !message_id.as_deref().is_some_and(|id| said.contains(id)) =>
                {
                    waiting.push(prompt);
                }
                _ => {}
            }
        }
        let answers = entries
            .iter()
            .filter(|e| e.role == MessageRole::User && e.from_chat_id.is_none() && !e.fork_import)
            .filter_map(|e| {
                let picks = zeron_proto::html_render::sent_picks(&crate::sessions::entry_text(e));
                (!picks.is_empty()).then(|| (e.id.clone(), picks))
            })
            .collect();
        Ok((shown_pages(entries.iter().map(|e| &**e), &waiting), answers))
    }

    /// The chats a new page of `chat` also shows in. `asked` is the agent's word on the chat that
    /// opened this one; left out, a delegated chat's pages show there, and a page that takes
    /// another's place shows where that one did.
    pub(crate) fn page_audience(
        &self,
        chat: &str,
        asked: Option<bool>,
        title: &str,
        closing: &[String],
        live_url: bool,
    ) -> Result<Vec<String>, EngineError> {
        let row = self.workspace().and_then(|w| w.chat(chat).ok().flatten());
        let opener = row
            .as_ref()
            .and_then(|row| row.delegated_by().or(row.created_by_chat_id.as_deref()))
            .filter(|id| {
                *id != chat
                    && !zeron_proto::is_supervisor_chat(id)
                    && !zeron_proto::is_client_chat(id)
            })
            .filter(|id| {
                self.workspace()
                    .is_some_and(|w| matches!(w.chat(id), Ok(Some(_))))
            })
            .map(str::to_owned);
        if asked == Some(false) {
            return Ok(Vec::new());
        }
        if asked == Some(true) && opener.is_none() {
            return Err(EngineError::Other(
                "No chat opened this thread, so there is no other chat to show the page in: leave `inOpener` out.".into(),
            ));
        }
        if live_url && asked == Some(true) && opener.as_ref().is_some_and(|id| !self.is_host(id)) {
            return Err(EngineError::Other(
                "The chat that opened this thread is on another device, which cannot reach a dev server here: show it an `html` or `path` page, or leave `inOpener` out.".into(),
            ));
        }
        // (A chat in a comparison answers in its own pane of the card.)
        let delegated = row.is_some_and(|row| {
            row.child_kind == Some(zeron_proto::ChildKind::Subagent)
                && row.delegation.as_ref().is_none_or(|d| d.compare.is_none())
        });
        let mut audience: Vec<String> = opener
            .filter(|_| asked == Some(true) || delegated)
            .into_iter()
            .collect();
        if self
            .shown_pages()
            .is_some_and(|pages| !pages.chats_of(chat).is_empty())
        {
            let keys: Vec<String> = closing
                .iter()
                .map(String::as_str)
                .chain([title])
                .map(title_key)
                .collect();
            for page in self.pages_of(chat)?.0.into_iter().filter(|p| !p.replaced) {
                if keys.contains(&title_key(&page.page.title)) {
                    audience.extend(page.page.shown_in);
                }
            }
            audience.sort();
            audience.dedup();
        }
        audience.retain(|id| !live_url || self.is_host(id));
        Ok(audience)
    }

    /// Refuses a page that copies the one a thread this chat opened or read has open: picks on the copy
    /// would not reach that thread. `holders` are the chats that keep the same document.
    pub(crate) fn check_copy(&self, chat: &str, page: &HtmlRenderRef, holders: Vec<String>) -> Result<(), EngineError> {
        if holders.is_empty() {
            return Ok(());
        }
        // (Chats in a comparison may well draw the same page, and each is picked on for itself.)
        let row = |id: &str| self.workspace().and_then(|w| w.chat(id).ok().flatten());
        let apart = |id: &str| {
            row(id).is_none_or(|row| row.archived || row.delegation.is_some_and(|d| d.compare.is_some()))
        };
        let file = |page: &HtmlRenderRef| std::path::Path::new(&page.path).file_name().map(std::ffi::OsStr::to_owned);
        let same = |shown: &Shown| file(&shown.page) == file(page);
        if apart(chat) || self.pages_of(chat)?.0.iter().any(|p| same(p) && p.page.from.is_none()) {
            return Ok(());
        }
        let handle = self.open(chat)?;
        let entries = handle.doc.read_entries_shared()?;
        // (Two chats that show one file on their own are each picked on for themselves.)
        let knows = |id: &str| {
            row(id).is_some_and(|row| row.created_by_chat_id.as_deref() == Some(chat) || row.delegated_by() == Some(chat))
                || entries.iter().flat_map(|e| &e.parts).any(|part| {
                    matches!(part, MessagePart::Tool {
                        call: zeron_proto::ToolCall::Mcp { input: Some(input), .. } | zeron_proto::ToolCall::Unknown { input: Some(input), .. },
                        ..
                    } if input["threadId"] == *id)
                })
        };
        for id in holders {
            if apart(&id) || !self.is_host(&id) {
                continue;
            }
            let Some(open) = self.pages_of(&id).ok().and_then(|(pages, _)| pages.into_iter().find(|p| !p.closed() && same(p))) else {
                continue;
            };
            let known = knows(&id);
            let thread = open.page.from.map_or(id, |from| from.chat);
            if thread != chat && (known || knows(&thread)) {
                return Err(EngineError::Other(format!(
                    "This is the page thread {thread} (\"{}\") has open, and picks on a copy would not reach that thread. To show that page here, call html_render {}. If the person asked for a separate copy, change its html.",
                    self.chat_names(std::slice::from_ref(&thread)).join(""),
                    json!({ "thread": thread, "title": open.page.title })
                )));
            }
        }
        Ok(())
    }

    /// The names of the chats in `audience`, for the agent that shows a page there.
    pub(crate) fn chat_names(&self, chats: &[String]) -> Vec<String> {
        chats
            .iter()
            .map(|id| {
                self.workspace()
                    .and_then(|w| w.chat(id).ok().flatten())
                    .and_then(|chat| chat.title)
                    .map_or_else(|| id.clone(), |title| one_line(&title, TITLE_CHARS))
            })
            .collect()
    }

    /// Tells the chats `page` also shows in, once the transcript of `chat` has it.
    pub(crate) fn announce_page(&self, chat: &str, page: &HtmlRenderRef) {
        let Some(pages) = self.shown_pages().filter(|_| !page.shown_in.is_empty()) else {
            return;
        };
        for shown_in in &page.shown_in {
            pages.link(shown_in, chat);
        }
        let (host, chat, page) = (self.clone(), chat.to_owned(), page.clone());
        self.spawn_worker(async move {
            for _ in 0..80 {
                let there = host
                    .open(&chat)
                    .ok()
                    .and_then(|h| h.doc.read_entries_shared().ok())
                    .is_some_and(|entries| {
                        entries
                            .iter()
                            .rev()
                            .take(4)
                            .flat_map(|e| &e.parts)
                            .any(|part| {
                                part.html_page().is_some_and(|p| {
                                    p.path == page.path
                                        && p.title == page.title
                                        && p.shown_in == page.shown_in
                                })
                            })
                    });
                if there {
                    // (The page this one replaces may have taken the link with it as it closed.)
                    if let Some(pages) = host.shown_pages() {
                        for shown_in in &page.shown_in {
                            pages.link(shown_in, &chat);
                        }
                    }
                    host.page_news(&chat);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            tracing::warn!(chat = %chat, "a page shown elsewhere never reached its own transcript");
        });
    }

    /// Something changed on the pages of `thread`: the chats that show one hear of it.
    pub(crate) fn page_news(&self, thread: &str) {
        let Some(pages) = self.shown_pages() else {
            return;
        };
        for chat in pages.chats_of(thread) {
            if self.is_host(&chat) {
                self.follow_pages(&chat, thread);
            } else if self.is_host(thread) {
                self.tell_device((chat, thread.to_owned()));
            }
        }
    }

    /// Gives the chat's device where the pages of the pair's thread stand; what it does not hear is offered again.
    fn tell_device(&self, pair: Pair) {
        if !self.shown_pages().is_some_and(|pages| pages.begin(&pair)) {
            return;
        }
        let host = self.clone();
        self.spawn_worker(async move {
            let Some(pages) = host.shown_pages() else {
                return;
            };
            loop {
                match host.send_page_news(&pair).await {
                    Ok(open) => {
                        lock(&pages.unheard).remove(&pair);
                        if open {
                            pages.link(&pair.0, &pair.1);
                        } else {
                            pages.unlink(&pair.0, &pair.1);
                        }
                    }
                    Err(error) => {
                        tracing::info!(chat = %pair.0, thread = %pair.1, %error, "page news waits for the other device");
                        if lock(&pages.unheard).insert(pair.clone()) {
                            host.offer_again(pair.clone());
                        }
                    }
                }
                if !pages.goes_round_again(&pair) {
                    return;
                }
            }
        });
    }

    /// Whether the chat still shows an open page, as its device says.
    async fn send_page_news(&self, (chat, from): &Pair) -> Result<bool, EngineError> {
        let Some(device) = self.remote_host_for(chat) else {
            return Ok(false);
        };
        let (shown, answers) = self.pages_of(from)?;
        let news = PageNewsParams {
            chat_id: chat.clone(),
            from: from.clone(),
            pages: shown.iter().map(shared).collect(),
            answers,
        };
        let reply = self
            .call_device(&device, methods::PAGE_NEWS, json!(news))
            .await?;
        Ok(reply["open"].as_bool() != Some(false))
    }

    fn offer_again(&self, pair: Pair) {
        let host = self.clone();
        self.spawn_worker(async move {
            tokio::time::sleep(NEWS_RETRY).await;
            let Some(pages) = host.shown_pages() else {
                return;
            };
            if lock(&pages.unheard).remove(&pair)
                && host.is_host(&pair.1)
                && pages.chats_of(&pair.1).contains(&pair.0)
            {
                host.tell_device(pair);
            }
        });
    }

    /// At boot and as chats change: what the last run left unsaid, and threads that are gone.
    pub(crate) fn follow_shown_pages(&self, chats: &[zeron_proto::Chat]) {
        let Some(pages) = self.shown_pages() else {
            return;
        };
        let links = lock(&pages.links).clone();
        let first = !pages.followed.swap(true, Ordering::AcqRel);
        let recent = chrono::Utc::now() - chrono::Duration::days(RECENT_DAYS);
        for (thread, shown_in) in &links {
            let gone = self.workspace().is_some_and(|w| w.chat_deleted(thread))
                && lock(&pages.gone).insert(thread.clone());
            let used_lately = chats
                .iter()
                .any(|c| c.id == *thread && c.last_message_at.is_some_and(|at| at > recent));
            for chat in shown_in {
                if self.workspace().is_some_and(|w| w.chat_deleted(chat)) {
                    pages.unlink(chat, thread);
                } else if self.is_host(chat) {
                    if gone || (first && used_lately) {
                        self.follow_pages(chat, thread);
                    }
                } else if gone {
                    pages.unlink(chat, thread);
                } else if first && self.is_host(thread) {
                    self.tell_device((chat.clone(), thread.clone()));
                }
            }
        }
    }

    /// Another device says `from`'s pages changed: whether `chat_id`, hosted here, still shows an open one.
    pub(crate) async fn hear_page_news(&self, p: PageNewsParams) -> Result<bool, EngineError> {
        if !self.is_host(&p.chat_id) {
            return Err(EngineError::Other(format!(
                "this device no longer hosts chat {}",
                p.chat_id
            )));
        }
        if let Some(pages) = self.shown_pages() {
            pages.link(&p.chat_id, &p.from);
        }
        let shown = p.pages.into_iter().map(|s| Shown {
            entry: s.entry,
            part: s.part,
            page: s.page,
            sent: s.sent,
            replaced: false,
        });
        self.sync_pages(&p.chat_id, &p.from, Some((shown.collect(), p.answers)))
            .await
    }

    /// Brings the pages of `thread` that `chat` shows up to date, one round at a time.
    fn follow_pages(&self, chat: &str, thread: &str) {
        let pair = (chat.to_owned(), thread.to_owned());
        if !self.shown_pages().is_some_and(|pages| pages.begin(&pair)) {
            return;
        }
        let host = self.clone();
        self.spawn_worker(async move {
            loop {
                if let Err(error) = host.sync_pages(&pair.0, &pair.1, None).await {
                    tracing::warn!(chat = %pair.0, thread = %pair.1, %error, "a page of another thread is not up to date");
                }
                if !host.shown_pages().is_some_and(|pages| pages.goes_round_again(&pair)) {
                    return;
                }
            }
        });
    }

    /// Whether `chat` still shows an open page of `thread`, once what it shows is as `news` has it:
    /// the thread's own device's word, or this device's copy of its transcript.
    async fn sync_pages(
        &self,
        chat: &str,
        thread: &str,
        news: Option<Pages>,
    ) -> Result<bool, EngineError> {
        let Some(pages) = self.shown_pages() else {
            return Ok(false);
        };
        if !self.is_host(chat) {
            return Err(EngineError::Other(format!(
                "this device no longer hosts chat {chat}"
            )));
        }
        let row = self.workspace().and_then(|w| w.chat(thread).ok().flatten());
        let Some(row) = row else {
            // (A row this device has not loaded yet says nothing.)
            if !self.workspace().is_some_and(|w| w.chat_deleted(thread)) {
                return Ok(true);
            }
            let handle = self.open(chat)?;
            let closed = handle.writer().update_html_pages(|_, page| {
                let ours = !page.closed && page.from.as_ref().is_some_and(|f| f.chat == thread);
                page.closed |= ours;
                ours
            })?;
            if closed > 0 {
                handle.publish_messages_if_watched();
            }
            return Ok(self.keep_or_unlink(&handle, thread));
        };
        // A synced copy of the thread may lag behind what its own device said: it only adds.
        let whole = news.is_some() || self.is_host(thread);
        let (theirs, answers) = match news {
            Some(news) => news,
            None => self.pages_of(thread)?,
        };
        let handle = self.open(chat)?;
        let ours: HashMap<String, HtmlRenderRef> = self.cards_from(&handle, thread)?;
        let mut taken = Vec::new();
        for shown in &theirs {
            let new = !shown.closed()
                && shown.page.shown_in.iter().any(|c| c == chat)
                && !ours.contains_key(&shown.part)
                && (shown.page.url.is_none() || self.is_host(thread));
            let pair = (chat.to_owned(), thread.to_owned());
            if new && !pages.taken_by_a_call(&pair, Some(&shown.part)) {
                let path = self.keep_page(chat, &row.device_id, &shown.page).await?;
                taken.push((shown, path));
            }
        }
        let name = one_line(row.title.as_deref().unwrap_or("Untitled"), TITLE_CHARS);
        let _cards = lock(&pages.cards);
        let mut changed = handle.writer().update_html_pages(|_, page| {
            let Some(from) = page.from.as_mut().filter(|f| f.chat == thread) else {
                return false;
            };
            let Some(now) = theirs.iter().find(|p| p.part == from.part) else {
                // (Its thread was taken back to before it.)
                let ends = whole && !page.closed;
                page.closed |= ends;
                return ends;
            };
            let closed = page.closed || now.closed();
            let mut sent = if whole { Vec::new() } else { from.sent.clone() };
            for pick in &now.sent {
                if whole || !sent.contains(pick) {
                    sent.push(pick.clone());
                }
            }
            if from.sent == sent && page.closed == closed {
                return false;
            }
            from.sent = sent;
            page.closed = closed;
            true
        })?;
        for (shown, path) in taken {
            if self.cards_from(&handle, thread)?.contains_key(&shown.part) {
                continue;
            }
            let page = self.card(&handle, thread, &name, shown, path)?;
            let id = format!("page-{chat}-{thread}-{}", shown.part);
            let label = format!(
                "{name} showed a page: {}",
                one_line(&page.title, TITLE_CHARS)
            );
            let part = MessagePart::Page {
                id: format!("{id}-page"),
                html_render: page,
            };
            handle.write_labelled(&id, label.clone(), part, now_ms())?;
            if let Some(workspace) = self.workspace() {
                workspace.note_message(chat, &label);
            }
            changed += 1;
        }
        changed += self.write_page_answers(&handle, thread, &name, &theirs, &answers)?;
        if changed > 0 {
            handle.publish_messages_if_watched();
            self.save_snapshot(&handle);
        }
        Ok(self.keep_or_unlink(&handle, thread))
    }

    /// The pages of `thread` that `handle`'s chat shows, by the part that made each.
    fn cards_from(
        &self,
        handle: &ChatDocHandle,
        thread: &str,
    ) -> Result<HashMap<String, HtmlRenderRef>, EngineError> {
        Ok(handle
            .doc
            .read_entries_shared()?
            .iter()
            .flat_map(|e| &e.parts)
            .filter_map(|part| {
                let page = part.html_page()?;
                let from = page.from.as_ref().filter(|f| f.chat == thread)?;
                Some((from.part.clone(), page.clone()))
            })
            .collect())
    }

    /// What `handle`'s chat keeps of another thread's page. Two threads may name their pages alike,
    /// and a chat tells its pages apart by title.
    fn card(
        &self,
        handle: &ChatDocHandle,
        thread: &str,
        name: &str,
        shown: &Shown,
        path: String,
    ) -> Result<HtmlRenderRef, EngineError> {
        let key = title_key(&shown.page.title);
        let entries = handle.doc.read_entries_shared()?;
        let taken = shown_pages(entries.iter().map(|e| &**e), &[])
            .into_iter()
            .any(|p| {
                !p.closed()
                    && title_key(&p.page.title) == key
                    && p.page.from.as_ref().map(|f| f.chat.as_str()) != Some(thread)
            });
        let title = if taken {
            format!("{} ({name})", shown.page.title)
        } else {
            shown.page.title.clone()
        };
        let mut page = HtmlRenderRef {
            path,
            title,
            height: shown.page.height,
            url: shown.page.url.clone(),
            groups: shown.page.groups.clone(),
            closed: shown.closed(),
            shown_in: Vec::new(),
            from: Some(Box::new(PageFrom {
                chat: thread.to_owned(),
                entry: shown.entry.clone(),
                part: shown.part.clone(),
                title: shown.page.title.clone(),
                name: name.to_owned(),
                sent: shown.sent.clone(),
                before: shown.sent.iter().map(|p| p.code.clone()).collect(),
                told: None,
            })),
        };
        let news = page.news();
        if let Some(from) = &mut page.from
            && !from.sent.is_empty()
        {
            from.told = Some(news);
        }
        Ok(page)
    }

    /// A line in the chat for each message that answered a page it shows.
    fn write_page_answers(
        &self,
        handle: &ChatDocHandle,
        thread: &str,
        name: &str,
        theirs: &[Shown],
        answers: &[PageAnswer],
    ) -> Result<usize, EngineError> {
        let cards = self.cards_from(handle, thread)?;
        let entries = handle.doc.read_entries_shared()?;
        let mut written = 0;
        for (message, picked) in answers {
            for (title, picks) in picked {
                let key = title_key(title);
                let card = theirs
                    .iter()
                    .filter(|p| title_key(&p.page.title) == key)
                    .filter(|p| picks.iter().all(|pick| p.sent.contains(pick)))
                    .find_map(|p| cards.get(&p.part));
                let Some(from) = card.and_then(|page| page.from.as_deref()) else {
                    continue;
                };
                let id = format!("page-answer-{message}-{}", from.part);
                if entries.iter().any(|e| e.id == id)
                    || picks.iter().all(|p| from.before.contains(&p.code))
                {
                    continue;
                }
                let codes: Vec<&str> = picks.iter().map(|p| p.code.as_str()).collect();
                let label = format!("Sent to {name}: {}", codes.join(", "));
                let part = MessagePart::PageAnswer {
                    id: format!("{id}-part"),
                    page_from: PageFrom {
                        name: name.to_owned(),
                        sent: picks.clone(),
                        before: Vec::new(),
                        told: None,
                        ..from.clone()
                    },
                };
                handle.write_labelled(&id, label, part, now_ms())?;
                written += 1;
            }
        }
        Ok(written)
    }

    /// Keeps the link while a page is open, and drops it once the agent has heard how each ended.
    fn keep_or_unlink(&self, handle: &ChatDocHandle, thread: &str) -> bool {
        let (Some(pages), Ok(cards)) = (self.shown_pages(), self.cards_from(handle, thread)) else {
            return true;
        };
        let pair = (handle.chat_id.clone(), thread.to_owned());
        let open = cards.values().any(|page| !page.closed);
        let taken = pages.taken_by_a_call(&pair, None);
        let owed = cards.values().any(|page| {
            page.from
                .as_ref()
                .is_some_and(|f| f.told.as_deref() != Some(page.news().as_str()))
        });
        if open {
            pages.link(&handle.chat_id, thread);
        } else if !taken && !owed {
            pages.unlink(&handle.chat_id, thread);
        }
        open || taken
    }

    /// This chat's own copy of a page's bytes, so it shows with the other device asleep and the other chat gone.
    async fn keep_page(
        &self,
        chat: &str,
        device: &str,
        page: &HtmlRenderRef,
    ) -> Result<String, EngineError> {
        if page.url.is_some() {
            return Ok(String::new());
        }
        let uploads = self
            .inner
            .uploads
            .get()
            .ok_or_else(|| EngineError::Other("uploads not wired".into()))?
            .clone();
        let chat = chat.to_owned();
        let gone =
            || EngineError::Other(format!("the page \"{}\" is no longer stored", page.title));
        if device == self.device_id() {
            let path = page.path.clone();
            return tokio::task::spawn_blocking(move || {
                crate::html_render::adopt_file(&uploads, &chat, &path)
            })
            .await
            .map_err(|e| EngineError::Other(e.to_string()))?
            .ok_or_else(gone);
        }
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            let chunk = self
                .call_device(
                    device,
                    methods::READ_ATTACHMENT_CHUNK,
                    json!({ "path": page.path, "offset": bytes.len() }),
                )
                .await?;
            let data = chunk["data"].as_str().unwrap_or_default();
            let data = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|e| EngineError::Other(e.to_string()))?;
            let done = chunk["done"].as_bool() == Some(true);
            if (data.is_empty() && !done) || bytes.len() + data.len() > MAX_PAGE_BYTES {
                return Err(gone());
            }
            bytes.extend(data);
            if done {
                break;
            }
        }
        tokio::task::spawn_blocking(move || crate::html_render::store_page(&uploads, &chat, &bytes))
            .await
            .map_err(|e| EngineError::Other(e.to_string()))?
            .map_err(EngineError::from)
    }

    /// Hands a page of `chat_id`, hosted here, to the chat `to`: the newest one still open, or the one titled.
    pub(crate) fn share_page(&self, p: &SharePageParams) -> Result<SharedPage, EngineError> {
        let (shown, _) = self.pages_of(&p.chat_id)?;
        let live = || shown.iter().filter(|s| !s.replaced).rev();
        let page = match p.title.as_deref().map(title_key).filter(|t| !t.is_empty()) {
            Some(key) => live().find(|s| title_key(&s.page.title) == key),
            None => live()
                .find(|s| !s.page.closed && !s.groups_left().is_empty())
                .or_else(|| live().next()),
        };
        let Some(page) = page else {
            let titles: Vec<String> = live().map(|s| format!("\"{}\"", s.page.title)).collect();
            return Err(EngineError::Other(if titles.is_empty() {
                format!("thread {} has shown no page", p.chat_id)
            } else {
                format!(
                    "thread {} has no page of that title; it showed {}",
                    p.chat_id,
                    titles.join(", ")
                )
            }));
        };
        if let Some(from) = &page.page.from {
            return Err(EngineError::Other(format!(
                "that page belongs to thread {} (\"{}\"): pass that thread's id",
                from.chat, from.name
            )));
        }
        let handle = self.open(&p.chat_id)?;
        handle.writer().update_html_pages(|part, at| {
            let add = part == page.part && !at.shown_in.contains(&p.to);
            if add {
                at.shown_in.push(p.to.clone());
            }
            add
        })?;
        if let Some(pages) = self.shown_pages() {
            pages.link(&p.to, &p.chat_id);
        }
        Ok(shared(page))
    }

    /// A chat that copied another's history shows the other threads' pages in it as well.
    pub(crate) fn share_with_copy(&self, chat: &str) {
        let Ok(entries) = self
            .open(chat)
            .and_then(|h| Ok(h.doc.read_entries_shared()?))
        else {
            return;
        };
        let pages: Vec<PageFrom> = entries
            .iter()
            .flat_map(|e| &e.parts)
            .filter_map(|part| {
                let page = part.html_page().filter(|p| !p.closed)?;
                page.from.as_deref().cloned()
            })
            .collect();
        for from in pages {
            let (host, chat) = (self.clone(), chat.to_owned());
            self.spawn_worker(async move {
                let ask = SharePageParams {
                    chat_id: from.chat.clone(),
                    to: chat.clone(),
                    title: Some(from.title),
                };
                // (Another device knows the copy only once its row has synced there.)
                let mut wait = Duration::from_secs(2);
                let shared = loop {
                    let Some(device) = host.remote_host_for(&from.chat) else {
                        break host.share_page(&ask).map(|_| ());
                    };
                    let asked = host.call_device(&device, methods::SHARE_PAGE, json!(ask)).await;
                    if asked.is_ok() || wait > Duration::from_secs(60) {
                        break asked.map(|_| ());
                    }
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                };
                match (shared, host.shown_pages()) {
                    (Ok(()), Some(pages)) => {
                        pages.link(&chat, &from.chat);
                        host.follow_pages(&chat, &from.chat);
                    }
                    (Err(error), _) => {
                        tracing::info!(%chat, thread = %from.chat, %error, "a copied page keeps the state it was copied with");
                    }
                    _ => {}
                }
            });
        }
    }

    /// `html_render` `thread`: another thread's page for `chat` to show in its running reply.
    pub(crate) async fn take_page(
        &self,
        chat: &str,
        thread: &str,
        title: Option<String>,
    ) -> Result<HtmlRenderRef, EngineError> {
        let row = self
            .workspace()
            .and_then(|w| w.chat(thread).ok().flatten())
            .filter(|row| !row.is_system() && !zeron_proto::is_supervisor_chat(&row.id))
            .ok_or_else(|| EngineError::Other(format!("no thread {thread} in this workspace")))?;
        if thread == chat {
            return Err(EngineError::Other(
                "that is this chat: pass its page as `html` or `path`".into(),
            ));
        }
        let pages = self
            .shown_pages()
            .ok_or_else(|| EngineError::Other("shown pages not wired".into()))?;
        let pair = (chat.to_owned(), thread.to_owned());
        lock(&pages.taking).insert(pair.clone(), (Instant::now(), None));
        let taken = self.fetch_page(chat, &row, title).await;
        if taken.is_err() {
            lock(&pages.taking).remove(&pair);
        }
        taken
    }

    async fn fetch_page(
        &self,
        chat: &str,
        row: &zeron_proto::Chat,
        title: Option<String>,
    ) -> Result<HtmlRenderRef, EngineError> {
        let ask = SharePageParams {
            chat_id: row.id.clone(),
            to: chat.to_owned(),
            title,
        };
        let shared = if row.device_id == self.device_id() {
            self.share_page(&ask)?
        } else {
            let reply = self
                .call_device(&row.device_id, methods::SHARE_PAGE, json!(ask))
                .await?;
            serde_json::from_value(reply).map_err(|e| EngineError::Other(e.to_string()))?
        };
        if shared.page.url.is_some() && row.device_id != self.device_id() {
            return Err(EngineError::Other(
                "that page is a dev server running on another device, which only that device can show".into(),
            ));
        }
        if let Some(pages) = self.shown_pages()
            && let Some((_, part)) = lock(&pages.taking).get_mut(&(chat.to_owned(), row.id.clone()))
        {
            *part = Some(shared.part.clone());
        }
        let path = self.keep_page(chat, &row.device_id, &shared.page).await?;
        if let Some(pages) = self.shown_pages() {
            pages.link(chat, &row.id);
        }
        let handle = self.open(chat)?;
        let name = one_line(row.title.as_deref().unwrap_or("Untitled"), TITLE_CHARS);
        let shown = Shown {
            entry: shared.entry,
            part: shared.part,
            page: shared.page,
            sent: shared.sent,
            replaced: false,
        };
        let mut page = self.card(&handle, &row.id, &name, &shown, path)?;
        let news = page.news();
        if let Some(from) = &mut page.from {
            from.told = Some(news);
        }
        Ok(page)
    }

    /// `chat` shows a page of its own by `title`: a chat tells its pages apart by title, so another
    /// thread's open page of that name takes its thread's.
    pub(crate) fn make_way(&self, chat: &str, title: &str) -> Result<(), EngineError> {
        if !self
            .shown_pages()
            .is_some_and(|p| !p.threads_in(chat).is_empty())
        {
            return Ok(());
        }
        let key = title_key(title);
        let handle = self.open(chat)?;
        let renamed = handle.writer().update_html_pages(|_, page| {
            let Some(from) = page
                .from
                .as_ref()
                .filter(|_| !page.closed && title_key(&page.title) == key)
            else {
                return false;
            };
            page.title = format!("{} ({})", from.title, from.name);
            true
        })?;
        if renamed > 0 {
            handle.publish_messages_if_watched();
        }
        Ok(())
    }

    /// Closes pages by title, each in its own thread too.
    pub(crate) fn close_pages(&self, chat: &str, titles: &[String]) -> Result<usize, EngineError> {
        let keys: Vec<String> = titles.iter().map(|t| title_key(t)).collect();
        let handle = self.open(chat)?;
        let mut away = Vec::new();
        let closed = handle.writer().update_html_pages(|_, page| {
            if page.closed || !keys.contains(&title_key(&page.title)) {
                return false;
            }
            page.closed = true;
            away.extend(page.from.as_deref().cloned());
            true
        })?;
        if closed > 0 {
            handle.publish_messages_if_watched();
        }
        for from in away {
            self.close_page_away(from);
        }
        self.page_news(chat);
        Ok(closed)
    }

    fn close_page_away(&self, from: PageFrom) {
        let host = self.clone();
        self.spawn_worker(async move {
            let params = ClosePickPageParams { chat_id: from.chat.clone(), title: from.title.clone() };
            if let Some(device) = host.remote_host_for(&from.chat)
                && host.call_device(&device, methods::CLOSE_PICK_PAGE, json!(params)).await.is_ok()
            {
                return;
            }
            // Its host is this device, or asleep: then the close waits in the synced transcript.
            let closed = host
                .open(&from.chat)
                .and_then(|handle| Ok(handle.writer().close_html_pages(&[from.title])?));
            match closed {
                Ok(_) => {
                    host.nudge_remote_host(&from.chat);
                    host.page_news(&from.chat);
                }
                Err(error) => tracing::warn!(thread = %from.chat, %error, "a page was not closed in its own thread"),
            }
        });
    }

    /// The chats that show the pages `text` answers.
    pub(super) fn answered_from(&self, thread: &str, text: &str) -> Vec<String> {
        let Some(pages) = self
            .shown_pages()
            .filter(|p| !p.chats_of(thread).is_empty())
        else {
            return Vec::new();
        };
        let keys: Vec<String> = zeron_proto::html_render::sent_picks(text)
            .iter()
            .map(|(card, _)| title_key(card))
            .collect();
        if keys.is_empty() {
            return Vec::new();
        }
        let linked = pages.chats_of(thread);
        self.pages_of(thread)
            .map(|(shown, _)| {
                shown
                    .into_iter()
                    .filter(|p| !p.replaced && keys.contains(&title_key(&p.page.title)))
                    .flat_map(|p| p.page.shown_in)
                    .filter(|chat| linked.contains(chat))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What `chat`'s agent has not heard of the pages other threads show here. Rides the next message.
    pub(crate) fn pages_reminder(&self, chat: &str) -> Option<String> {
        let pages = self.shown_pages()?;
        let threads = pages.threads_in(chat);
        if threads.is_empty() || !self.is_host(chat) {
            return None;
        }
        let handle = self.open(chat).ok()?;
        let mut lines = Vec::new();
        let told = handle.writer().update_html_pages(|_, page| {
            let news = page.news();
            let closed = page.closed;
            let title = page.title.clone();
            let Some(from) = page.from.as_mut().filter(|f| f.told.as_deref() != Some(news.as_str())) else {
                return false;
            };
            let who = format!("thread {} (\"{}\")", from.chat, from.name);
            lines.push(if !from.sent.is_empty() {
                let left: Vec<&str> = page
                    .groups
                    .iter()
                    .filter(|group| !closed && !from.sent.iter().any(|pick| pick.group.as_ref() == Some(*group)))
                    .map(String::as_str)
                    .collect();
                let rest = if left.is_empty() {
                    String::new()
                } else {
                    format!(" What is left on it ({}) they pick here in this chat too.", left.join(", "))
                };
                format!(
                    "The person answered the page \"{title}\" of {who}: {}. It went to that thread as their message, with any words they wrote: don't relay it or act on it.{rest}",
                    picks_words(&from.sent)
                )
            } else if closed {
                format!("The page \"{title}\" of {who}, shown in this chat, was closed without an answer.")
            } else {
                format!(
                    "Zeron shows the page \"{title}\" of {who} in this chat, above your reply, for the person to pick on. Their picks go to that thread by themselves. Where to pick is here in this chat, not in that thread: don't send the person there, don't write to that thread about it, and don't describe the page."
                )
            });
            from.told = Some(news);
            true
        });
        if let Err(error) = told {
            tracing::warn!(chat = %chat, %error, "page news not marked as told");
        }
        for thread in threads {
            self.keep_or_unlink(&handle, &thread);
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    async fn call_device(
        &self,
        device: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, EngineError> {
        let name = self
            .workspace()
            .and_then(|w| w.read_devices().ok())
            .into_iter()
            .flatten()
            .find(|d| d.id == device)
            .map_or_else(|| device.to_owned(), |d| d.name);
        let offline = || {
            EngineError::Other(format!(
                "{name} can't be reached: Zeron there must be running and signed in"
            ))
        };
        let links = self.inner.links.get().ok_or_else(offline)?;
        let client = links.client(device).await.map_err(|_| offline())?;
        match tokio::time::timeout(DEVICE_CALL, client.call(method, params)).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(zeron_rpc::RpcError::Failed(why))) => Err(EngineError::Other(why)),
            Ok(Err(error)) => {
                links.invalidate(device);
                Err(EngineError::Other(format!("{name}: {error}")))
            }
            Err(_) => {
                links.invalidate(device);
                Err(offline())
            }
        }
    }
}
