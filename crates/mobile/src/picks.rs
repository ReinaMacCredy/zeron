//! Options picked on an agent's page (html_render `data-zeron-pick`), as the desktop's
//! ds/html_picks.luau and screens/chat/pages.luau have them: the page's script, what a
//! tap sends, what was sent on each page, and the blocks a prompt carries to the agent.

use std::sync::Arc;

use serde_json::Value;
use zeron_doc::{MessagePart, MessageRole, SessionMessageEntry};
use zeron_proto::html_render::{self as shared, Pick, PickGroup};

/// Runs in its own content world, so the page's scripts can neither reach its channel nor replace what it calls.
const PICK_SCRIPT: &str = r#"(function(){var W=window,D=document,M=W.webkit&&W.webkit.messageHandlers&&W.webkit.messageHandlers.zeronPicks;if(!M)return;function send(m){try{M.postMessage(JSON.stringify(m));}catch(e){}}var st={chosen:[],sent:[],locked:[],count:"",closed:false};function g(b){return b.getAttribute("data-zeron-group")||"";}function label(b){return b.getAttribute("data-zeron-label")||(b.textContent||"").replace(/\s+/g," ").trim().slice(0,80);}function has(l,gr,c){for(var i=0;i<l.length;i++){if(l[i][0]===gr&&l[i][1]===c)return true;}return false;}function menu(){var out=[],at={},all=D.querySelectorAll("[data-zeron-pick]");for(var i=0;i<all.length;i++){var b=all[i],gr=g(b);if(!gr)continue;var e=at[gr];if(!e){var l=b.closest("[data-zeron-group-label]");e=at[gr]={code:gr,name:(l&&l.getAttribute("data-zeron-group-label"))||gr,options:[]};out.push(e);}e.options.push({code:b.getAttribute("data-zeron-pick"),label:label(b),desc:b.getAttribute("data-zeron-desc")||b.getAttribute("title")||""});}return out;}function apply(){var all=D.querySelectorAll("[data-zeron-pick]");for(var i=0;i<all.length;i++){var b=all[i],gr=g(b),c=b.getAttribute("data-zeron-pick"),sent=has(st.sent,gr,gr?c:label(b)),on=sent||has(st.chosen,gr,c),locked=st.closed||(gr?st.locked.indexOf(gr)>=0:sent);if(on)b.setAttribute("data-zeron-chosen","");else b.removeAttribute("data-zeron-chosen");if(locked)b.setAttribute("data-zeron-locked","");else b.removeAttribute("data-zeron-locked");b.setAttribute("aria-pressed",on?"true":"false");}var n=D.querySelectorAll("[data-zeron-count]");for(var j=0;j<n.length;j++)n[j].textContent=st.count;}W.__zeronPicks=function(next){if(next)st=next;apply();};W.__zeronSelection=function(){var s=W.getSelection();return s&&!s.isCollapsed?String(s).slice(0,4000):"";};D.addEventListener("click",function(e){if(!e.isTrusted)return;var b=e.target&&e.target.closest?e.target.closest("[data-zeron-pick]"):null;if(!b)return;e.preventDefault();if(st.closed)return;send({pick:{group:g(b),code:b.getAttribute("data-zeron-pick"),label:label(b),menu:menu()}});},true);function ready(){if(!D.getElementById("zeron-picks")){var css=D.createElement("style");css.id="zeron-picks";css.textContent="[data-zeron-pick]{cursor:pointer}[data-zeron-pick][data-zeron-chosen]{box-shadow:inset 0 0 0 1.5px var(--zeron-pick,var(--accent))}[data-zeron-pick][data-zeron-locked]{cursor:default}[data-zeron-pick][data-zeron-locked]:not([data-zeron-chosen]){opacity:.45}";(D.head||D.documentElement).appendChild(css);}apply();send({ready:menu()});}D.addEventListener("DOMContentLoaded",ready);W.addEventListener("load",ready);})();"#;

/// What reads the page's selection, in the pick script's world.
const SELECTION_CALL: &str = "window.__zeronSelection?window.__zeronSelection():\"\"";

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickOption {
    pub code: String,
    pub label: String,
    pub desc: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickMenuGroup {
    pub code: String,
    pub name: String,
    pub options: Vec<PickOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PageMessage {
    Pick {
        group: String,
        code: String,
        label: String,
        menu: Vec<PickMenuGroup>,
    },
    Ready {
        menu: Vec<PickMenuGroup>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SentPick {
    pub group: String,
    pub code: String,
    pub label: String,
}

/// The thread a page belongs to when this chat only shows it: its picks go there.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickThread {
    pub chat_id: String,
    /// Its name when the page was shown.
    pub name: String,
    /// The page's title over there.
    pub page_title: String,
}

/// A page in the transcript as its picks stand. `card` is its row's id; `sent` counts queued
/// and not yet adopted sends, and `closed` a page a later one of the same title replaced.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickPage {
    pub thread: Option<PickThread>,
    pub card: String,
    pub title: String,
    pub groups: Vec<String>,
    pub closed: bool,
    pub sent: Vec<SentPick>,
    pub locked: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DraftPick {
    pub card: String,
    pub title: String,
    pub group: String,
    pub code: String,
    pub label: String,
}

/// What the draft says to one other thread: the words, its pages' picks and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageAnswer {
    pub chat_id: String,
    pub name: String,
    pub text: String,
    pub cards: Vec<String>,
}

/// The groups a loaded page reported (names and options), by card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageMenu {
    pub card: String,
    pub groups: Vec<PickMenuGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WaitingPage {
    pub card: String,
    pub title: String,
    pub left: u32,
    pub total: u32,
    /// "2 groups left", "all picked".
    pub left_label: String,
}

#[uniffi::export]
pub fn html_pick_script() -> String {
    PICK_SCRIPT.to_owned()
}

#[uniffi::export]
pub fn html_selection_call() -> String {
    SELECTION_CALL.to_owned()
}

// One line, as `extract_picks` reads it back (desktop html_card `word`).
fn word(value: Option<&Value>, most: usize) -> Option<String> {
    let text = value?.as_str()?;
    let spaced: String = text
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect();
    let mut out = spaced
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if out.len() > most {
        out.truncate(out.floor_char_boundary(most));
    }
    Some(out)
}

fn code_of(value: Option<&Value>) -> Option<String> {
    word(value, 32).filter(|c| !c.is_empty() && !c.contains(char::is_whitespace))
}

fn menu_of(value: Option<&Value>) -> Vec<PickMenuGroup> {
    let Some(list) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .take(12)
        .filter_map(|group| {
            let code = code_of(group.get("code"))?;
            let name = word(group.get("name"), 60)
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| code.clone());
            let options = group
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .take(24)
                        .filter_map(|o| {
                            let code = code_of(o.get("code"))?;
                            let label = word(o.get("label"), 120)
                                .filter(|l| !l.is_empty())
                                .unwrap_or_else(|| code.clone());
                            Some(PickOption {
                                code,
                                label,
                                desc: word(o.get("desc"), 160).unwrap_or_default(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(PickMenuGroup {
                code,
                name,
                options,
            })
        })
        .collect()
}

/// What the pick script posted, cleaned as the desktop cleans it; nil for anything else.
#[uniffi::export]
pub fn page_message(body: String) -> Option<PageMessage> {
    let value: Value = serde_json::from_str(&body).ok()?;
    if let Some(pick) = value.get("pick") {
        let code = code_of(pick.get("code"))?;
        let group = word(pick.get("group"), 32).unwrap_or_default();
        if group.contains(char::is_whitespace) {
            return None;
        }
        let label = word(pick.get("label"), 120)
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| code.clone());
        return Some(PageMessage::Pick {
            group,
            code,
            label,
            menu: menu_of(pick.get("menu")),
        });
    }
    value.get("ready").map(|menu| PageMessage::Ready {
        menu: menu_of(Some(menu)),
    })
}

fn sent_pick(pick: &Pick) -> SentPick {
    SentPick {
        group: pick.group.clone().unwrap_or_default(),
        code: pick.code.clone(),
        label: pick.label.clone(),
    }
}

/// A page with picks this device sent to its thread, until that thread's word on them arrives.
#[uniffi::export]
pub fn page_answered(page: PickPage, picks: Vec<DraftPick>) -> PickPage {
    let mut page = page;
    for pick in picks {
        if !page
            .sent
            .iter()
            .any(|s| s.group == pick.group && s.code == pick.code)
        {
            if !pick.group.is_empty() && !page.locked.contains(&pick.group) {
                page.locked.push(pick.group.clone());
            }
            page.sent.push(SentPick {
                group: pick.group,
                code: pick.code,
                label: pick.label,
            });
        }
    }
    page
}

/// What one message does to the pages of its chat: it shows some, or tells what the person sent on those before it.
#[derive(Default)]
struct PageStep {
    shown: Vec<(String, PickPage)>,
    sent: Vec<(String, Vec<Pick>)>,
}

impl PageStep {
    fn of(entry: &SessionMessageEntry) -> Self {
        let mut step = Self::default();
        match entry.role {
            MessageRole::Assistant | MessageRole::System => {
                for part in &entry.parts {
                    let (id, page) = match part {
                        MessagePart::Tool {
                            id,
                            call,
                            html_render: Some(page),
                            ..
                        } if call.is_html_render() => (id, page),
                        MessagePart::Page { id, html_render } => (id, html_render),
                        _ => continue,
                    };
                    if page.url.is_some() {
                        continue;
                    }
                    let sent: Vec<SentPick> = page
                        .from
                        .iter()
                        .flat_map(|from| &from.sent)
                        .map(sent_pick)
                        .collect();
                    step.shown.push((
                        shared::title_key(&page.title),
                        PickPage {
                            thread: page.from.as_ref().map(|from| PickThread {
                                chat_id: from.chat.clone(),
                                name: from.name.clone(),
                                page_title: from.title.clone(),
                            }),
                            card: format!("{}#html-{id}", entry.id),
                            title: page.title.clone(),
                            groups: page.groups.clone(),
                            closed: page.closed,
                            locked: sent
                                .iter()
                                .map(|s| s.group.clone())
                                .filter(|g| !g.is_empty())
                                .collect(),
                            sent,
                        },
                    ));
                }
            }
            MessageRole::User => {
                let text: Vec<&str> = entry
                    .parts
                    .iter()
                    .filter_map(|p| match p {
                        MessagePart::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                step.sent = shared::sent_picks(&text.join("\n\n"));
            }
            _ => {}
        }
        step
    }
}

fn take_sent(pages: &mut [(String, PickPage)], sent: &[(String, Vec<Pick>)]) {
    for (card, picks) in sent {
        let key = shared::title_key(card);
        let Some((_, page)) = pages.iter_mut().rev().find(|(k, _)| *k == key) else {
            continue;
        };
        for pick in picks {
            let group = pick.group.clone().unwrap_or_default();
            if !group.is_empty() && !page.locked.contains(&group) {
                page.locked.push(group);
            }
            page.sent.push(sent_pick(pick));
        }
    }
}

/// The pages of a chat, which reads a message once for as long as it stands.
#[derive(Default)]
pub(crate) struct Pages(zeron_client::session::Memo<SessionMessageEntry, PageStep>);

impl Pages {
    pub fn after<'a>(
        &mut self,
        entries: impl IntoIterator<Item = &'a Arc<SessionMessageEntry>>,
        queued: impl IntoIterator<Item = &'a str>,
    ) -> Vec<PickPage> {
        let steps = self.0.follow(entries, |entry, _| PageStep::of(entry));
        pages_after(steps.iter().map(|(_, step)| step), queued)
    }
}

/// The pages of a transcript and what each user message, then each queued one, sent on them.
fn pages_after<'s, 'q>(
    steps: impl IntoIterator<Item = &'s PageStep>,
    queued: impl IntoIterator<Item = &'q str>,
) -> Vec<PickPage> {
    let mut pages: Vec<(String, PickPage)> = Vec::new();
    let mut replaced = Vec::new();
    for step in steps {
        for (key, page) in &step.shown {
            // (Desktop `sent_of`: a later page of the same title takes what is sent from then.)
            if let Some(at) = pages.iter().position(|(k, _)| k == key) {
                let (_, mut earlier) = pages.remove(at);
                earlier.closed = true;
                replaced.push(earlier);
            }
            pages.push((key.clone(), page.clone()));
        }
        take_sent(&mut pages, &step.sent);
    }
    for text in queued {
        take_sent(&mut pages, &shared::sent_picks(text));
    }
    replaced.extend(pages.into_iter().map(|(_, page)| page));
    replaced
}

#[cfg(test)]
pub(crate) fn pick_pages<'a>(
    entries: impl IntoIterator<Item = &'a SessionMessageEntry>,
    queued: impl IntoIterator<Item = &'a str>,
) -> Vec<PickPage> {
    let steps: Vec<PageStep> = entries.into_iter().map(PageStep::of).collect();
    pages_after(&steps, queued)
}

fn groups_of(page: Option<&PickPage>, card: &str, menus: &[PageMenu]) -> Vec<PickGroup> {
    if let Some(menu) = menus
        .iter()
        .rev()
        .find(|m| m.card == card && !m.groups.is_empty())
    {
        return menu
            .groups
            .iter()
            .map(|g| PickGroup {
                code: g.code.clone(),
                name: g.name.clone(),
            })
            .collect();
    }
    page.map(|p| {
        p.groups
            .iter()
            .map(|g| PickGroup {
                code: g.clone(),
                name: g.clone(),
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The draft after a tap on `pick`: added, swapped within its group, or taken back (desktop `Pages.place`).
#[uniffi::export]
pub fn place_pick(draft: Vec<DraftPick>, page: PickPage, pick: DraftPick) -> Vec<DraftPick> {
    let group = pick.group.as_str();
    if page.closed || (!group.is_empty() && page.locked.iter().any(|g| g == group)) {
        return draft;
    }
    if group.is_empty()
        && page
            .sent
            .iter()
            .any(|s| s.group.is_empty() && s.label == pick.label)
    {
        return draft;
    }
    let mut draft = draft;
    let at = draft.iter().rposition(|d| {
        d.card == pick.card && d.group == group && (!group.is_empty() || d.code == pick.code)
    });
    match at {
        Some(i) if !group.is_empty() && draft[i].code != pick.code => draft[i] = pick,
        Some(i) => {
            draft.remove(i);
        }
        None => draft.push(pick),
    }
    draft
}

fn count(groups: &[PickGroup], chosen: usize, page: &PickPage) -> String {
    let total = groups.len();
    if total == 0 {
        return if !page.sent.is_empty() && chosen == 0 {
            "Sent".into()
        } else if chosen > 0 {
            format!("{chosen} chosen")
        } else {
            String::new()
        };
    }
    let locked = groups
        .iter()
        .filter(|g| page.locked.contains(&g.code))
        .count();
    if locked >= total {
        "Sent".into()
    } else if locked > 0 && chosen > 0 {
        format!("{locked}/{total} sent · {chosen} chosen")
    } else if locked > 0 {
        format!("{locked}/{total} sent")
    } else if chosen >= total {
        format!("All {total} chosen")
    } else {
        format!("{chosen}/{total} chosen")
    }
}

/// The call that marks a loaded page's options (chosen, sent, locked) and fills its `data-zeron-count`.
#[uniffi::export]
pub fn page_picks_script(
    page: PickPage,
    draft: Vec<DraftPick>,
    menu: Vec<PickMenuGroup>,
) -> String {
    let chosen: Vec<&DraftPick> = draft.iter().filter(|d| d.card == page.card).collect();
    let menus = [PageMenu {
        card: page.card.clone(),
        groups: menu,
    }];
    let groups = groups_of(Some(&page), &page.card, &menus);
    let state = serde_json::json!({
        "chosen": chosen.iter().map(|d| [&d.group, &d.code]).collect::<Vec<_>>(),
        "sent": page.sent.iter().map(|s| [&s.group, if s.group.is_empty() { &s.label } else { &s.code }]).collect::<Vec<_>>(),
        "locked": page.locked,
        "count": count(&groups, chosen.len(), &page),
        "closed": page.closed,
    });
    format!("window.__zeronPicks&&window.__zeronPicks({state});")
}

/// The page whose options are still to pick, for the composer's pill and tray (desktop `Pages.waiting`):
/// the focused one, else the latest with picks in the draft, else the latest with groups left.
#[uniffi::export]
pub fn waiting_page(
    pages: Vec<PickPage>,
    draft: Vec<DraftPick>,
    menus: Vec<PageMenu>,
    focus: Option<String>,
) -> Option<WaitingPage> {
    let mut best: Option<(WaitingPage, bool)> = None;
    for page in pages.iter().filter(|p| !p.closed) {
        let groups = groups_of(Some(page), &page.card, &menus);
        let drafted = draft.iter().any(|d| d.card == page.card);
        let left = groups
            .iter()
            .filter(|g| {
                !page.locked.contains(&g.code)
                    && !draft
                        .iter()
                        .any(|d| d.card == page.card && d.group == g.code)
            })
            .count();
        if left == 0 && !drafted {
            continue;
        }
        let it = WaitingPage {
            card: page.card.clone(),
            title: page.title.clone(),
            left: left as u32,
            total: groups.len() as u32,
            left_label: match left {
                0 => "all picked".into(),
                1 => "1 group left".into(),
                n => format!("{n} groups left"),
            },
        };
        if focus.as_deref() == Some(page.card.as_str()) {
            return Some(it);
        }
        if best.as_ref().is_none_or(|(_, was)| drafted || !was) {
            best = Some((it, drafted));
        }
    }
    best.map(|(it, _)| it)
}

/// Each card the draft picks on, in the order picked: its picks and the groups it left.
fn picked_cards(
    pages: &[PickPage],
    draft: &[DraftPick],
    menus: &[PageMenu],
) -> Vec<(String, Vec<Pick>, Vec<PickGroup>)> {
    let mut order: Vec<&str> = Vec::new();
    for d in draft {
        if !order.contains(&d.card.as_str()) {
            order.push(&d.card);
        }
    }
    let pick = |d: &DraftPick| Pick {
        group: (!d.group.is_empty()).then(|| d.group.clone()),
        code: d.code.clone(),
        label: d.label.clone(),
    };
    order
        .into_iter()
        .map(|card| {
            let list: Vec<&DraftPick> = draft.iter().filter(|d| d.card == card).collect();
            let page = pages.iter().find(|p| p.card == card);
            let groups = groups_of(page, card, menus);
            let locked = |g: &str| page.is_some_and(|p| p.locked.iter().any(|l| l == g));
            let mut picks = Vec::new();
            let mut missing = Vec::new();
            for g in &groups {
                match list.iter().find(|d| d.group == g.code) {
                    Some(d) => picks.push(pick(d)),
                    None if !locked(&g.code) => missing.push(g.clone()),
                    None => {}
                }
            }
            picks.extend(
                list.iter()
                    .filter(|d| !d.group.is_empty() && !groups.iter().any(|g| g.code == d.group))
                    .map(|d| pick(d)),
            );
            picks.extend(list.iter().filter(|d| d.group.is_empty()).map(|d| pick(d)));
            (card.to_owned(), picks, missing)
        })
        .collect()
}

/// The prompt with the draft's picks and the open pages' note, as the desktop sends them
/// (`with_picks`, then `with_open_pages`; quotes and the rest go after). Pages of other threads
/// are theirs to hear of ([`page_answers`]).
#[uniffi::export]
pub fn with_page_picks(
    words: String,
    pages: Vec<PickPage>,
    draft: Vec<DraftPick>,
    menus: Vec<PageMenu>,
) -> String {
    let own: Vec<PickPage> = pages.into_iter().filter(|p| p.thread.is_none()).collect();
    let draft: Vec<DraftPick> = draft
        .into_iter()
        .filter(|d| own.iter().any(|p| p.card == d.card))
        .collect();
    let cards: Vec<(String, Vec<Pick>, Vec<PickGroup>)> = picked_cards(&own, &draft, &menus)
        .into_iter()
        .map(|(card, picks, missing)| {
            let title = draft
                .iter()
                .find(|d| d.card == card)
                .map(|d| d.title.clone())
                .unwrap_or_default();
            (title, picks, missing)
        })
        .collect();
    let text = shared::with_picks(&words, &cards);
    let mut open: Vec<(String, Vec<PickGroup>)> = Vec::new();
    for page in own.iter().filter(|p| !p.closed) {
        let left: Vec<PickGroup> = groups_of(Some(page), &page.card, &menus)
            .into_iter()
            .filter(|g| !page.locked.contains(&g.code))
            .collect();
        if left.is_empty() {
            continue;
        }
        open.retain(|(title, _)| *title != page.title);
        if !draft.iter().any(|d| d.card == page.card) {
            open.push((page.title.clone(), left));
        }
    }
    shared::with_open_pages(&text, &open)
}

/// The messages the draft's picks on other threads' pages are, one to each thread: what was typed
/// goes with them, as an answer given over there would.
#[uniffi::export]
pub fn page_answers(
    words: String,
    pages: Vec<PickPage>,
    draft: Vec<DraftPick>,
    menus: Vec<PageMenu>,
) -> Vec<PageAnswer> {
    let mut answers: Vec<(PageAnswer, Vec<(String, Vec<Pick>, Vec<PickGroup>)>)> = Vec::new();
    for (card, picks, missing) in picked_cards(&pages, &draft, &menus) {
        let Some(thread) = pages
            .iter()
            .find(|p| p.card == card)
            .and_then(|p| p.thread.as_ref())
        else {
            continue;
        };
        let block = (thread.page_title.clone(), picks, missing);
        match answers
            .iter_mut()
            .find(|(a, _)| a.chat_id == thread.chat_id)
        {
            Some((answer, blocks)) => {
                answer.cards.push(card);
                blocks.push(block);
            }
            None => answers.push((
                PageAnswer {
                    chat_id: thread.chat_id.clone(),
                    name: thread.name.clone(),
                    text: String::new(),
                    cards: vec![card],
                },
                vec![block],
            )),
        }
    }
    answers
        .into_iter()
        .map(|(answer, blocks)| PageAnswer {
            text: shared::with_picks(&words, &blocks),
            ..answer
        })
        .collect()
}

/// A prompt's own words, without the pick blocks and the open pages' note written for the agent.
pub(crate) fn prompt_words(text: &str) -> &str {
    shared::split_picks(text).0
}

/// A queued prompt as its row reads it: its words, or what it holds when it carries only picks.
pub(crate) fn queued_words(text: &str) -> String {
    match prompt_words(crate::visual::label::split(text).0) {
        "" if !text.trim().is_empty() => "Picked options".into(),
        words => words.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(card: &str, title: &str, group: &str, code: &str, label: &str) -> DraftPick {
        DraftPick {
            card: card.into(),
            title: title.into(),
            group: group.into(),
            code: code.into(),
            label: label.into(),
        }
    }

    fn entry(id: &str, role: &str, parts: Vec<Value>) -> SessionMessageEntry {
        serde_json::from_value(serde_json::json!({ "id": id, "role": role, "createdAt": 1000, "deviceId": "mac", "parts": parts })).unwrap()
    }

    fn page_part(id: &str, title: &str, groups: &[&str], closed: bool) -> Value {
        serde_json::json!({
            "kind": "tool", "id": id, "resolved": true, "isError": false,
            "call": { "kind": "mcp", "server": "zeron", "tool": "html_render", "input": {} },
            "htmlRender": { "path": "/p.html", "title": title, "height": 400, "groups": groups, "closed": closed },
        })
    }

    #[test]
    fn a_draft_goes_out_as_the_desktop_writes_it_and_locks_its_groups_from_the_queue_on() {
        let entries = [entry(
            "a1",
            "assistant",
            vec![page_part("h1", "Tray", &["A", "B"], false)],
        )];
        let pages = pick_pages(entries.iter(), []);
        assert_eq!(pages[0].card, "a1#html-h1");
        let group = |code: &str, name: &str| PickMenuGroup {
            code: code.into(),
            name: name.into(),
            options: vec![],
        };
        let menus = vec![PageMenu {
            card: "a1#html-h1".into(),
            groups: vec![group("A", "Placement"), group("B", "Motion")],
        }];
        let mut picks = place_pick(
            vec![],
            pages[0].clone(),
            draft("a1#html-h1", "Tray", "A", "A1", "Floating"),
        );
        picks = place_pick(
            picks,
            pages[0].clone(),
            draft("a1#html-h1", "Tray", "A", "A2", "Docked"),
        );
        assert_eq!(picks.len(), 1, "one pick per group: a second tap swaps it");
        assert_eq!(picks[0].code, "A2");
        let sent = with_page_picks("go".into(), pages.clone(), picks.clone(), menus.clone());
        assert_eq!(
            sent,
            "go\n\nĐã chọn trong \"Tray\":\nA = A2 (Docked)\nChưa chọn: B (Motion)"
        );
        assert_eq!(prompt_words(&sent), "go");
        assert_eq!(
            queued_words(&with_page_picks(
                String::new(),
                pages.clone(),
                picks.clone(),
                menus.clone()
            )),
            "Picked options"
        );
        let quoted =
            zeron_proto::quotes::with_quotes(&sent, &[zeron_proto::quotes::Quote::new("agents")]);
        let (rest, badges) = zeron_proto::badges::split(&quoted);
        assert_eq!(badges.len(), 1, "the quote reads as its badge");
        let (words, cards) = shared::extract_picks(&rest);
        assert_eq!(
            (words.as_str(), cards.len()),
            ("go", 1),
            "and the picks under it still read back"
        );
        let queued = pick_pages(entries.iter(), [sent.as_str()]);
        assert_eq!(
            queued[0].locked,
            ["A"],
            "a queued message has sent its picks"
        );
        assert!(
            place_pick(
                vec![],
                queued[0].clone(),
                draft("a1#html-h1", "Tray", "A", "A1", "Floating")
            )
            .is_empty()
        );
        let next = with_page_picks("and".into(), queued.clone(), vec![], menus.clone());
        assert_eq!(
            next,
            format!("and\n\n{}\n\"Tray\": B (Motion)", shared::OPEN_PAGES)
        );
        assert_eq!(prompt_words(&next), "and");
        let waiting = waiting_page(queued, vec![], menus, None).unwrap();
        assert_eq!(
            (waiting.left, waiting.total, waiting.left_label.as_str()),
            (1, 2, "1 group left")
        );
        let mut theirs = page_part("h2", "Tray (Quota)", &["A", "B"], false);
        theirs["htmlRender"]["from"] = serde_json::json!({ "chat": "t1", "entry": "e9", "part": "p9", "title": "Tray", "name": "Quota", "sent": [{ "group": "B", "code": "B2", "label": "Slow" }] });
        let shown = entry(
            "s1",
            "system",
            vec![
                serde_json::json!({ "kind": "text", "id": "t0", "text": "Quota showed a page: Tray" }),
                {
                    let mut part = serde_json::json!({ "kind": "page", "id": "h2" });
                    part["htmlRender"] = theirs["htmlRender"].clone();
                    part
                },
            ],
        );
        let both = pick_pages([&entries[0], &shown], []);
        assert_eq!(
            both[1].locked,
            ["B"],
            "what its own thread was sent is locked here too"
        );
        let mut picks = place_pick(
            vec![],
            both[0].clone(),
            draft("a1#html-h1", "Tray", "A", "A2", "Docked"),
        );
        picks = place_pick(
            picks,
            both[1].clone(),
            draft("s1#html-h2", "Tray (Quota)", "A", "A1", "Floating"),
        );
        let answers = page_answers("go".into(), both.clone(), picks.clone(), vec![]);
        assert_eq!(answers.len(), 1);
        assert_eq!(
            (answers[0].chat_id.as_str(), answers[0].text.as_str()),
            ("t1", "go\n\nĐã chọn trong \"Tray\":\nA = A1 (Floating)")
        );
        assert_eq!(
            with_page_picks("go".into(), both, picks, vec![]),
            "go\n\nĐã chọn trong \"Tray\":\nA = A2 (Docked)\nChưa chọn: B (B)",
            "this chat hears of its own page alone"
        );
    }

    #[test]
    fn a_closed_or_replaced_page_takes_no_picks_and_waits_for_none() {
        let entries = [
            entry(
                "a1",
                "assistant",
                vec![page_part("h1", "Tray", &["A"], false)],
            ),
            entry(
                "u1",
                "user",
                vec![serde_json::json!({ "kind": "text", "id": "t", "text": "no" })],
            ),
            entry(
                "a2",
                "assistant",
                vec![
                    page_part("h2", "Tray", &["A"], false),
                    page_part("h3", "Other", &["X"], true),
                ],
            ),
        ];
        let pages = pick_pages(entries.iter(), []);
        let state: Vec<(&str, bool)> = pages.iter().map(|p| (p.card.as_str(), p.closed)).collect();
        assert_eq!(
            state,
            [
                ("a1#html-h1", true),
                ("a2#html-h2", false),
                ("a2#html-h3", true)
            ]
        );
        assert!(
            place_pick(
                vec![],
                pages[0].clone(),
                draft("a1#html-h1", "Tray", "A", "A1", "x")
            )
            .is_empty()
        );
        assert_eq!(
            waiting_page(pages, vec![], vec![], None).unwrap().card,
            "a2#html-h2"
        );
    }

    #[test]
    fn a_tap_is_cleaned_as_the_desktop_cleans_it() {
        let got = page_message(r#"{"pick":{"group":"A","code":"A2","label":"  Nổi\nsát   đỉnh ","menu":[{"code":"A","name":"Vị trí","options":[{"code":"A2","label":"Nổi"}]},{"code":"bad code"}]}}"#.into());
        let Some(PageMessage::Pick {
            group,
            code,
            label,
            menu,
        }) = got
        else {
            panic!("{got:?}")
        };
        assert_eq!(
            (group.as_str(), code.as_str(), label.as_str()),
            ("A", "A2", "Nổi sát đỉnh")
        );
        assert_eq!(menu.len(), 1);
        assert_eq!(menu[0].options[0].label, "Nổi");
        assert!(page_message(r#"{"pick":{"group":"A","code":"two words"}}"#.into()).is_none());
        assert!(page_message("{}".into()).is_none());
    }
}
