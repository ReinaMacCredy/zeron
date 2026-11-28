use std::time::{Duration, Instant};

use objc2::MainThreadMarker;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::{WKContentWorld, WKWebView};
use serde::Deserialize;
use serde_json::{Value, json};

const WALK_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_RESULT: usize = 1024 * 1024;
const TEXT_CAP: usize = 80;
const LISTED: usize = 10;
const NEAR: usize = 5;
const POLL: Duration = Duration::from_millis(50);
const WAIT_TIMEOUT_MS: u64 = 5000;
const GENERIC: &[&str] = &["GenericContainer", "Unknown", "Group", "Section", "Pane"];
const ROLES: &[&str] = &[
    "WebView",
    "GenericContainer",
    "Alert",
    "AlertDialog",
    "Article",
    "Banner",
    "Button",
    "Cell",
    "CheckBox",
    "ColorWell",
    "ColumnHeader",
    "ComboBox",
    "Complementary",
    "ContentInfo",
    "DateInput",
    "Dialog",
    "DisclosureTriangle",
    "EmailInput",
    "Form",
    "Grid",
    "GridCell",
    "Group",
    "Heading",
    "Image",
    "Label",
    "Link",
    "List",
    "ListBox",
    "ListBoxOption",
    "ListItem",
    "Main",
    "Menu",
    "MenuBar",
    "MenuItem",
    "MenuItemCheckBox",
    "MenuItemRadio",
    "Meter",
    "MultilineTextInput",
    "Navigation",
    "NumberInput",
    "Paragraph",
    "PasswordInput",
    "PhoneNumberInput",
    "ProgressIndicator",
    "RadioButton",
    "RadioGroup",
    "Region",
    "Row",
    "RowHeader",
    "Search",
    "SearchInput",
    "Slider",
    "SpinButton",
    "Status",
    "Switch",
    "Tab",
    "Table",
    "TabList",
    "TabPanel",
    "TextInput",
    "TimeInput",
    "Toolbar",
    "Tooltip",
    "Tree",
    "TreeItem",
    "UrlInput",
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Bounds {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

impl Bounds {
    fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Node {
    pub(super) id: String,
    pub(super) role: String,
    pub(super) label: Option<String>,
    pub(super) value: Option<String>,
    pub(super) description: Option<String>,
    pub(super) placeholder: Option<String>,
    pub(super) bounds: Option<Bounds>,
    pub(super) actions: Vec<String>,
    pub(super) focused: bool,
    pub(super) selected: Option<bool>,
    pub(super) expanded: Option<bool>,
    pub(super) toggled: Option<String>,
    pub(super) disabled: bool,
    pub(super) depth: usize,
    pub(super) parent: Option<usize>,
}

impl Node {
    fn named(&self) -> bool {
        [&self.label, &self.value, &self.description]
            .into_iter()
            .any(|text| text.as_deref().is_some_and(|text| !text.trim().is_empty()))
    }

    fn hidden(&self) -> bool {
        if self.parent.is_none() || self.focused {
            return false;
        }
        let generic =
            GENERIC.contains(&self.role.as_str()) && !self.named() && self.actions.is_empty();
        let empty = self.bounds.is_none_or(|bounds| bounds.is_empty()) && self.label.is_none();
        generic || empty
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Tree {
    pub(super) title: String,
    pub(super) size: (f32, f32),
    pub(super) nodes: Vec<Node>,
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(TEXT_CAP) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_owned(),
    }
}

pub(super) fn line(node: &Node) -> String {
    let mut out = format!("{} {}", node.id, node.role);
    if let Some(label) = &node.label {
        out += &format!(" {:?}", clip(label));
    }
    match (&node.value, &node.placeholder) {
        (Some(value), _) => out += &format!(" value={:?}", clip(value)),
        (None, Some(placeholder)) => out += &format!(" placeholder={:?}", clip(placeholder)),
        (None, None) => {}
    }
    if let (None, Some(description)) = (&node.label, &node.description) {
        out += &format!(" desc={:?}", clip(description));
    }
    if let Some(b) = node.bounds {
        out += &format!(
            " @{},{} {}x{}",
            b.x.round(),
            b.y.round(),
            b.w.round(),
            b.h.round()
        );
    }
    if node.focused {
        out += " focused";
    }
    if node.selected == Some(true) {
        out += " selected";
    }
    if let Some(expanded) = node.expanded {
        out += &format!(" expanded={expanded}");
    }
    if let Some(toggled) = &node.toggled {
        out += &format!(" toggled={toggled}");
    }
    if node.disabled {
        out += " disabled";
    }
    if !node.actions.is_empty() {
        out += &format!(" [{}]", node.actions.join(","));
    }
    out + " web"
}

fn contains(field: &Option<String>, needle: &str) -> bool {
    field
        .as_deref()
        .is_some_and(|text| text.to_lowercase().contains(needle))
}

pub(super) fn render(tree: &Tree) -> String {
    let shown: Vec<bool> = (0..tree.nodes.len())
        .map(|i| i == 0 || !tree.nodes[i].hidden())
        .collect();
    let mut level = vec![0usize; tree.nodes.len()];
    for i in 1..tree.nodes.len() {
        let parent = tree.nodes[i].parent.unwrap_or(0);
        level[i] = level[parent] + usize::from(shown[parent]);
    }
    let rows: Vec<usize> = (0..tree.nodes.len()).filter(|&i| shown[i]).collect();
    let focus = tree
        .nodes
        .iter()
        .find(|node| node.focused)
        .map(|node| node.id.as_str());
    let mut out = format!(
        "page {:?} {}x{} nodes={}/{} focus={}",
        tree.title,
        tree.size.0.round(),
        tree.size.1.round(),
        rows.len(),
        tree.nodes.len(),
        focus.unwrap_or("none")
    );
    for i in rows {
        out.push('\n');
        out.push_str(&"  ".repeat(level[i]));
        out.push_str(&line(&tree.nodes[i]));
    }
    out
}

fn role_name(word: &str) -> Option<String> {
    ROLES
        .iter()
        .find(|role| role.eq_ignore_ascii_case(word))
        .map(|role| (*role).to_owned())
}

#[derive(Debug, Clone, PartialEq)]
enum Selector {
    Ref(String),
    Match {
        role: Option<String>,
        text: Option<String>,
    },
}

impl Selector {
    fn parse(raw: &str) -> Result<Self, String> {
        let bad = |why: &str| {
            format!(
                "bad selector `{raw}`: {why}; expected `#e12`, `#w1-3`, `Role`, `\"text\"` or `Role \"text\"`"
            )
        };
        let raw = raw.trim();
        if let Some(id) = raw.strip_prefix('#') {
            let digits = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            let native = id.strip_prefix('e').is_some_and(digits);
            let web = id
                .strip_prefix('w')
                .and_then(|rest| rest.split_once('-'))
                .is_some_and(|(view, n)| digits(view) && digits(n));
            return if native || web {
                Ok(Selector::Ref(id.to_owned()))
            } else {
                Err(bad(
                    "a ref is `#e` and a number, or a web ref such as `#w1-3`",
                ))
            };
        }
        let (word, rest) = raw.split_at(raw.find('"').unwrap_or(raw.len()));
        let word = word.trim();
        let role = match word {
            "" => None,
            word if word.chars().all(|c| c.is_ascii_alphabetic()) => {
                Some(role_name(word).ok_or_else(|| {
                    bad(&format!("`{word}` is not a role a page's elements have"))
                })?)
            }
            _ => return Err(bad("the role is one word, the text goes in double quotes")),
        };
        let text = match rest {
            "" => None,
            rest => {
                let inner = rest
                    .strip_prefix('"')
                    .and_then(|rest| rest.strip_suffix('"'))
                    .filter(|_| rest.len() >= 2)
                    .ok_or_else(|| bad("the text must be one double-quoted string at the end"))?;
                let text = inner.replace("\\\"", "\"").replace("\\\\", "\\");
                if text.is_empty() {
                    return Err(bad("the quoted text is empty"));
                }
                Some(text)
            }
        };
        if role.is_none() && text.is_none() {
            return Err(bad("it is empty"));
        }
        Ok(Selector::Match { role, text })
    }

    fn hits(&self, nodes: &[Node]) -> Vec<usize> {
        let (role, text) = match self {
            Selector::Ref(id) => {
                return nodes
                    .iter()
                    .position(|node| &node.id == id)
                    .into_iter()
                    .collect();
            }
            Selector::Match { role, text } => (role, text),
        };
        let candidates: Vec<usize> = (0..nodes.len())
            .filter(|&i| role.as_ref().is_none_or(|role| &nodes[i].role == role))
            .collect();
        let Some(text) = text else {
            return candidates;
        };
        let text = text.to_lowercase();
        let exact = |field: &Option<String>| {
            field
                .as_deref()
                .is_some_and(|field| field.to_lowercase() == text)
        };
        let tiers: [&dyn Fn(&Node) -> bool; 4] = [
            &|node| exact(&node.label),
            &|node| contains(&node.label, &text),
            &|node| contains(&node.value, &text),
            &|node| contains(&node.placeholder, &text) || contains(&node.description, &text),
        ];
        tiers
            .iter()
            .map(|tier| {
                candidates
                    .iter()
                    .copied()
                    .filter(|&i| tier(&nodes[i]))
                    .collect::<Vec<_>>()
            })
            .find(|hits| !hits.is_empty())
            .unwrap_or_default()
    }

    fn near(&self, nodes: &[Node]) -> Vec<usize> {
        let Selector::Match { role, text } = self else {
            return Vec::new();
        };
        let words: Vec<String> = text
            .iter()
            .flat_map(|text| text.split_whitespace())
            .filter(|word| word.chars().count() >= 2)
            .map(str::to_lowercase)
            .collect();
        (0..nodes.len())
            .filter(|&i| {
                let node = &nodes[i];
                role.as_ref().is_some_and(|role| &node.role == role)
                    || node.label.as_deref().is_some_and(|label| {
                        let label = label.to_lowercase();
                        words.iter().any(|word| label.contains(word))
                    })
            })
            .take(NEAR)
            .collect()
    }
}

fn listing(nodes: &[Node], hits: &[usize]) -> String {
    let mut out: String = hits
        .iter()
        .take(LISTED)
        .map(|&i| format!("\n  {}", line(&nodes[i])))
        .collect();
    if hits.len() > LISTED {
        out += &format!("\n  … and {} more", hits.len() - LISTED);
    }
    out
}

fn resolve(
    nodes: &[Node],
    raw: &str,
    selector: &Selector,
    nth: Option<usize>,
) -> Result<usize, String> {
    let hits = selector.hits(nodes);
    match (hits.len(), nth) {
        (0, _) if matches!(selector, Selector::Ref(_)) => Err(format!(
            "`{raw}` is not in the current tree (gone); read `tree` again"
        )),
        (0, _) => {
            let near = selector.near(nodes);
            let tail = if near.is_empty() {
                String::new()
            } else {
                format!("; near:{}", listing(nodes, &near))
            };
            Err(format!("no element matches `{raw}`{tail}"))
        }
        (_, Some(n)) => hits.get(n).copied().ok_or_else(|| {
            format!(
                "`{raw}` nth {n} is out of range, {} matches:{}",
                hits.len(),
                listing(nodes, &hits)
            )
        }),
        (1, None) => Ok(hits[0]),
        (count, None) => Err(format!(
            "`{raw}` matches {count} elements; pass `nth` (0-based) or a narrower selector:{}",
            listing(nodes, &hits)
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    untagged,
    expecting = "an element: \"ref\" (e12) or \"select\" (Role \"text\") with optional \"nth\""
)]
enum Element {
    Ref {
        #[serde(rename = "ref")]
        id: String,
    },
    Select {
        select: String,
        #[serde(default)]
        nth: Option<usize>,
    },
}

impl Element {
    fn selector(&self) -> Result<(Selector, Option<usize>, String), String> {
        match self {
            Element::Ref { id } => {
                let raw = format!("#{}", id.strip_prefix('#').unwrap_or(id));
                Ok((Selector::parse(&raw)?, None, raw))
            }
            Element::Select { select, nth } => Ok((Selector::parse(select)?, *nth, select.clone())),
        }
    }

    fn find<'a>(&self, tree: &'a Tree) -> Result<&'a Node, String> {
        let (selector, nth, raw) = self.selector()?;
        resolve(&tree.nodes, &raw, &selector, nth).map(|i| &tree.nodes[i])
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
enum Keys {
    One(String),
    Many(Vec<String>),
}

impl Keys {
    fn strokes(&self) -> Vec<&str> {
        match self {
            Keys::One(keys) => keys.split_whitespace().collect(),
            Keys::Many(keys) => keys.iter().flat_map(|k| k.split_whitespace()).collect(),
        }
    }
}

fn wait_timeout() -> u64 {
    WAIT_TIMEOUT_MS
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "for", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Seen {
    Select {
        #[serde(flatten)]
        element: Element,
        #[serde(default = "wait_timeout")]
        timeout_ms: u64,
    },
    Gone {
        #[serde(flatten)]
        absent: Absent,
        #[serde(default = "wait_timeout")]
        timeout_ms: u64,
    },
    Text {
        text: String,
        #[serde(default = "wait_timeout")]
        timeout_ms: u64,
    },
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(
    untagged,
    expecting = "what must be gone: \"ref\", \"select\" (with optional \"nth\") or \"text\""
)]
enum Absent {
    Element(Element),
    Text { text: String },
}

impl Seen {
    fn timeout_ms(&self) -> u64 {
        match self {
            Seen::Select { timeout_ms, .. }
            | Seen::Gone { timeout_ms, .. }
            | Seen::Text { timeout_ms, .. } => *timeout_ms,
        }
    }
}

fn check(seen: &Seen, tree: &Tree) -> Result<(), String> {
    match seen {
        Seen::Select { element, .. } => element.find(tree).map(drop),
        Seen::Gone { absent, .. } => {
            let (hits, raw) = match absent {
                Absent::Element(element) => {
                    let (selector, _, raw) = element.selector()?;
                    (selector.hits(&tree.nodes), raw)
                }
                Absent::Text { text } => (holding(&tree.nodes, text).collect(), text.clone()),
            };
            if hits.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "`{raw}` still matches {}:{}",
                    hits.len(),
                    listing(&tree.nodes, &hits)
                ))
            }
        }
        Seen::Text { text, .. } => holding(&tree.nodes, text).next().map(drop).ok_or_else(|| {
            format!(
                "no label, value or description among {} nodes contains {text:?}",
                tree.nodes.len()
            )
        }),
    }
}

fn holding<'a>(nodes: &'a [Node], text: &str) -> impl Iterator<Item = usize> + 'a {
    let needle = text.to_lowercase();
    (0..nodes.len()).filter(move |&i| {
        let node = &nodes[i];
        [&node.label, &node.value, &node.description]
            .into_iter()
            .any(|field| contains(field, &needle))
    })
}

#[derive(Debug, Default, Deserialize)]
struct Walk {
    #[serde(default)]
    title: String,
    #[serde(default)]
    nodes: Vec<WalkNode>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Debug, Deserialize)]
struct WalkNode {
    n: u64,
    parent: i64,
    role: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    placeholder: String,
    #[serde(default)]
    description: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    #[serde(default)]
    focused: bool,
    toggled: Option<String>,
    selected: Option<bool>,
    expanded: Option<bool>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    actions: Vec<String>,
}

fn text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn overlaps(a: &Bounds, b: &Bounds) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

const VIEW: u64 = 1;

fn nodes(walk: &Walk, clip: Bounds) -> Vec<Node> {
    let mut out = vec![Node {
        id: format!("w{VIEW}-0"),
        role: "WebView".into(),
        label: text(&walk.title),
        description: walk
            .truncated
            .then(|| format!("only the first {} page nodes", walk.nodes.len())),
        bounds: Some(clip),
        ..Node::default()
    }];
    let mut placed: Vec<Option<usize>> = Vec::with_capacity(walk.nodes.len());
    for raw in &walk.nodes {
        let up = usize::try_from(raw.parent)
            .ok()
            .and_then(|p| placed.get(p).copied().flatten())
            .unwrap_or(0);
        let bounds = Bounds {
            x: raw.x,
            y: raw.y,
            w: raw.w,
            h: raw.h,
        };
        if !overlaps(&bounds, &clip) {
            placed.push(Some(up));
            continue;
        }
        placed.push(Some(out.len()));
        out.push(Node {
            id: format!("w{VIEW}-{}", raw.n),
            role: role_name(&raw.role).unwrap_or_else(|| "GenericContainer".into()),
            label: text(&raw.name),
            value: text(&raw.value),
            description: text(&raw.description),
            placeholder: text(&raw.placeholder),
            bounds: Some(bounds),
            actions: raw.actions.clone(),
            focused: raw.focused,
            selected: raw.selected,
            expanded: raw.expanded,
            toggled: raw.toggled.clone(),
            disabled: raw.disabled,
            depth: out[up].depth + 1,
            parent: Some(up),
        });
    }
    out
}

fn parse_ref(id: &str) -> Option<(u64, u64)> {
    let (view, n) = id.strip_prefix('w')?.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !(digits(view) && digits(n)) {
        return None;
    }
    Some((view.parse().ok()?, n.parse().ok()?))
}

pub(super) async fn evaluate(
    view: &WKWebView,
    body: &str,
    page_world: bool,
) -> Option<Result<Value, String>> {
    let Some(mtm) = MainThreadMarker::new() else {
        return Some(Err("pages are read on the main thread".into()));
    };
    let (tx, mut rx) = zgx::task::latest::<Result<Value, String>>();
    let tx = std::cell::RefCell::new(Some(tx));
    let completion = block2::RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
        let result = if let Some(error) = unsafe { error.as_ref() } {
            Err(error.localizedDescription().to_string())
        } else {
            unsafe { value.as_ref() }
                .and_then(|value| value.downcast_ref::<NSString>())
                .ok_or_else(|| "The page did not answer with JSON text.".to_string())
                .and_then(|text| {
                    let text = text.to_string();
                    if text.len() > MAX_RESULT {
                        return Err("The page's answer exceeds 1 MiB.".into());
                    }
                    serde_json::from_str(&text).map_err(|e| e.to_string())
                })
        };
        if let Some(tx) = tx.borrow_mut().take() {
            tx.send(result);
        }
    });
    unsafe {
        let world = if page_world {
            WKContentWorld::pageWorld(mtm)
        } else {
            WKContentWorld::defaultClientWorld(mtm)
        };
        view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(body),
            None,
            None,
            &world,
            Some(&completion),
        );
    }
    rx.recv().await
}

fn script(request: &Value) -> String {
    format!(
        "return JSON.stringify({});",
        include_str!("web.js").replace("__REQUEST__", &request.to_string())
    )
}

async fn ask(view: &WKWebView, request: Value) -> Result<Value, String> {
    match super::within(WALK_TIMEOUT, evaluate(view, &script(&request), false)).await {
        Some(answer) => answer.unwrap_or_else(|| Err("the page dropped the request".into())),
        None => Err(format!(
            "the page did not answer within {} ms",
            WALK_TIMEOUT.as_millis()
        )),
    }
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Step {
    Click {
        #[serde(flatten)]
        element: Element,
    },
    Type {
        text: String,
        #[serde(flatten)]
        element: Option<Element>,
    },
    Key {
        keys: Keys,
    },
    Wait(Until),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "for", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Until {
    Ms {
        ms: u64,
    },
    #[serde(untagged)]
    Seen(Seen),
}

// A windowless preview page takes no AppKit input, so its steps act through the DOM.
pub(super) struct Page<'a> {
    pub(super) view: &'a WKWebView,
    pub(super) size: (f32, f32),
}

impl Page<'_> {
    async fn read(&self) -> Result<Tree, String> {
        let walk: Walk = serde_json::from_value(ask(self.view, json!({ "op": "walk" })).await?)
            .map_err(|e| e.to_string())?;
        let clip = Bounds {
            x: 0.0,
            y: 0.0,
            w: self.size.0,
            h: self.size.1,
        };
        Ok(Tree {
            title: walk.title.clone(),
            size: self.size,
            nodes: nodes(&walk, clip),
        })
    }

    pub(super) async fn tree(&self) -> Result<String, String> {
        Ok(render(&self.read().await?))
    }

    pub(super) async fn bounds(
        &self,
        select: &str,
        nth: Option<usize>,
    ) -> Result<[f64; 4], String> {
        let tree = self.read().await?;
        let element = Element::Select {
            select: select.into(),
            nth,
        };
        let b = element
            .find(&tree)?
            .bounds
            .ok_or("that element has no bounds")?;
        Ok([b.x, b.y, b.w, b.h].map(f64::from))
    }

    async fn node(&self, element: &Element) -> Result<u64, String> {
        let tree = self.read().await?;
        let node = element.find(&tree)?;
        if node.disabled {
            return Err(format!("`#{}` is disabled: {}", node.id, line(node)));
        }
        parse_ref(&node.id)
            .map(|(_, n)| n)
            .filter(|&n| n > 0)
            .ok_or_else(|| format!("`#{}` is the page itself; pick an element in it", node.id))
    }

    pub(super) async fn step(&self, step: &Value) -> Result<(), String> {
        let step: Step =
            serde_json::from_value(step.clone()).map_err(|e| format!("invalid step: {e}"))?;
        let request = match step {
            Step::Click { element } => {
                json!({ "op": "act", "n": self.node(&element).await?, "do": "click" })
            }
            Step::Type { text, element } => {
                let n = match element {
                    Some(element) => Some(self.node(&element).await?),
                    None => None,
                };
                json!({ "op": "type", "n": n, "text": text })
            }
            Step::Key { keys } => json!({ "op": "key", "keys": keys.strokes() }),
            Step::Wait(Until::Ms { ms }) => {
                zgx::timer::sleep(Duration::from_millis(
                    ms.min(zeron_proto::ui_driver::MAX_WAIT_MS),
                ))
                .await;
                return Ok(());
            }
            Step::Wait(Until::Seen(seen)) => {
                let timeout = Duration::from_millis(
                    seen.timeout_ms().min(zeron_proto::ui_driver::MAX_WAIT_MS),
                );
                let started = Instant::now();
                loop {
                    match check(&seen, &self.read().await?) {
                        Ok(()) => return Ok(()),
                        Err(error) if started.elapsed() >= timeout => return Err(error),
                        Err(_) => zgx::timer::sleep(POLL).await,
                    }
                }
            }
        };
        ask(self.view, request).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, role: &str, label: Option<&str>) -> Node {
        Node {
            id: id.to_owned(),
            role: role.to_owned(),
            label: label.map(str::to_owned),
            bounds: Some(Bounds {
                x: 10.0,
                y: 20.0,
                w: 100.0,
                h: 30.0,
            }),
            ..Node::default()
        }
    }

    fn tree_of(specs: &[(usize, Node)]) -> Tree {
        let mut nodes = Vec::new();
        let mut path: Vec<usize> = Vec::new();
        for (depth, node) in specs {
            path.truncate(*depth);
            let mut node = node.clone();
            node.depth = *depth;
            node.parent = path.last().copied();
            path.push(nodes.len());
            nodes.push(node);
        }
        Tree {
            title: "Options".into(),
            size: (800.0, 600.0),
            nodes,
        }
    }

    fn sel(raw: &str) -> Selector {
        Selector::parse(raw).unwrap()
    }

    #[test]
    fn default_view_hoists_generic_and_empty_nodes() {
        let mut empty = node("w1-5", "Button", None);
        empty.bounds = Some(Bounds::default());
        let mut clickable = node("w1-6", "GenericContainer", None);
        clickable.actions = vec!["click".into()];
        let tree = tree_of(&[
            (0, node("w1-0", "WebView", Some("Options"))),
            (1, node("w1-2", "GenericContainer", None)),
            (2, node("w1-3", "Button", Some("New chat"))),
            (2, node("w1-4", "GenericContainer", Some("Sidebar"))),
            (3, empty),
            (3, clickable),
        ]);
        let text = render(&tree);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "page \"Options\" 800x600 nodes=4/6 focus=none",
                "w1-0 WebView \"Options\" @10,20 100x30 web",
                "  w1-3 Button \"New chat\" @10,20 100x30 web",
                "  w1-4 GenericContainer \"Sidebar\" @10,20 100x30 web",
                "    w1-6 GenericContainer @10,20 100x30 [click] web",
            ]
        );
    }

    #[test]
    fn page_nodes_drop_what_is_outside() {
        let page: Walk = serde_json::from_value(json!({
            "title": "Options",
            "nodes": [
                { "n": 3, "parent": -1, "role": "Button", "name": "Option B", "x": 10, "y": 20, "w": 80, "h": 24, "actions": ["click"] },
                { "n": 4, "parent": -1, "role": "List", "x": 0, "y": 900, "w": 100, "h": 50 },
                { "n": 5, "parent": 1, "role": "ListItem", "name": "kept", "x": 0, "y": 100, "w": 100, "h": 20 },
                { "n": 6, "parent": -1, "role": "<img onerror>", "name": "x", "x": 0, "y": 0, "w": 5, "h": 5 }
            ]
        }))
        .unwrap();
        let nodes = nodes(
            &page,
            Bounds {
                x: 0.0,
                y: 0.0,
                w: 400.0,
                h: 300.0,
            },
        );
        let ids: Vec<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["w1-0", "w1-3", "w1-5", "w1-6"]);
        assert_eq!(
            line(&nodes[1]),
            "w1-3 Button \"Option B\" @10,20 80x24 [click] web"
        );
        assert_eq!(
            nodes[2].parent,
            Some(0),
            "a dropped parent lifts its child to the root"
        );
        assert_eq!(
            nodes[3].role, "GenericContainer",
            "a page cannot print its own role text"
        );
    }

    #[test]
    fn every_role_the_walker_names_resolves() {
        let js = include_str!("web.js");
        let start = js.find("const ARIA").unwrap();
        let end = js.find("const SKIP").unwrap();
        let roles: Vec<&str> = js[start..end]
            .split('\'')
            .skip(1)
            .step_by(2)
            .filter(|word| word.starts_with(|c: char| c.is_ascii_uppercase()))
            .collect();
        assert!(roles.len() > 40, "{roles:?}");
        for role in roles {
            assert_eq!(role_name(role).as_deref(), Some(role));
        }
    }

    #[test]
    fn preview_steps_read_in_driver_syntax() {
        let step = |v: Value| serde_json::from_value::<Step>(v).map(|s| format!("{s:?}"));
        assert!(
            step(json!({ "action": "click", "select": "Button \"Option B\"" }))
                .unwrap()
                .starts_with("Click")
        );
        assert!(
            step(json!({ "action": "type", "text": "Ada" }))
                .unwrap()
                .contains("element: None")
        );
        assert!(
            step(json!({ "action": "type", "text": "Ada", "ref": "w1-4" }))
                .unwrap()
                .contains("w1-4")
        );
        assert!(
            step(json!({ "action": "key", "keys": "enter" }))
                .unwrap()
                .starts_with("Key")
        );
        assert!(
            step(json!({ "action": "wait", "for": "ms", "ms": 50 }))
                .unwrap()
                .contains("Ms")
        );
        assert!(
            step(json!({ "action": "wait", "for": "text", "text": "Picked" }))
                .unwrap()
                .contains("Text")
        );
        assert!(step(json!({ "action": "drag" })).is_err());
    }

    #[test]
    fn selector_parse() {
        assert_eq!(
            sel("button"),
            Selector::Match {
                role: Some("Button".into()),
                text: None
            }
        );
        assert_eq!(
            sel("\"New chat\""),
            Selector::Match {
                role: None,
                text: Some("New chat".into())
            }
        );
        assert_eq!(
            sel(" textinput  \"Say \\\"hi\\\"\" "),
            Selector::Match {
                role: Some("TextInput".into()),
                text: Some("Say \"hi\"".into())
            }
        );
        assert_eq!(sel("#e12"), Selector::Ref("e12".into()));
        assert_eq!(sel("#w1-3"), Selector::Ref("w1-3".into()));
        for bad in [
            "",
            "#12",
            "#e",
            "#e1x",
            "#w1",
            "#w-3",
            "#w1-",
            "Buton",
            "Button New",
            "Button \"open",
            "\"\"",
            "Button \"a\" extra",
            "\"",
        ] {
            let error = Selector::parse(bad).unwrap_err();
            assert!(error.starts_with("bad selector"), "{bad}: {error}");
        }
    }

    #[test]
    fn label_matches_before_value_and_placeholder() {
        let mut input = node("w1-2", "TextInput", None);
        input.value = Some("send this".into());
        let mut search = node("w1-3", "SearchInput", None);
        search.placeholder = Some("Search".into());
        let nodes = vec![node("w1-1", "Button", Some("Send")), input, search];
        assert_eq!(sel("\"send\"").hits(&nodes), vec![0]);
        assert_eq!(sel("TextInput \"send\"").hits(&nodes), vec![1]);
        assert_eq!(sel("\"this\"").hits(&nodes), vec![1]);
        assert_eq!(sel("\"search\"").hits(&nodes), vec![2]);
        assert_eq!(sel("Button").hits(&nodes), vec![0]);
        assert_eq!(sel("#w1-3").hits(&nodes), vec![2]);
        let switches = vec![
            node("w1-4", "Switch", Some("Compact model picker")),
            node("w1-5", "Switch", Some("Compact mode")),
        ];
        assert_eq!(sel("Switch \"compact MODE\"").hits(&switches), vec![1]);
        assert_eq!(sel("Switch \"compact\"").hits(&switches), vec![0, 1]);
    }

    #[test]
    fn text_and_gone_text_read_label_value_and_description() {
        let mut button = node("w1-1", "Button", Some("Send"));
        button.placeholder = Some("Ask anything".into());
        let mut status = node("w1-2", "Label", None);
        status.value = Some("Picked: Blue".into());
        let tree = tree_of(&[(0, button), (0, status)]);
        let gone = |text: &str| {
            check(
                &Seen::Gone {
                    absent: Absent::Text { text: text.into() },
                    timeout_ms: 0,
                },
                &tree,
            )
        };
        let seen = |text: &str| {
            check(
                &Seen::Text {
                    text: text.into(),
                    timeout_ms: 0,
                },
                &tree,
            )
        };
        for present in ["picked: blue", "send"] {
            let error = gone(present).unwrap_err();
            assert!(
                error.starts_with(&format!("`{present}` still matches 1:")),
                "{error}"
            );
            assert!(seen(present).is_ok());
        }
        for absent in ["ask anything", "Button"] {
            assert_eq!(gone(absent), Ok(()));
            assert!(seen(absent).is_err());
        }
    }

    #[test]
    fn nth_ambiguity_and_misses() {
        let nodes = vec![
            node("w1-1", "Button", Some("Open file")),
            node("w1-2", "Link", Some("Open")),
            node("w1-3", "Button", Some("Open folder")),
            node("w1-4", "Button", Some("Close")),
        ];
        let resolve = |raw: &str, nth| resolve(&nodes, raw, &sel(raw), nth);
        assert_eq!(resolve("Button \"open\"", Some(1)), Ok(2));
        assert_eq!(resolve("Link", None), Ok(1));
        let ambiguous = resolve("Button \"open\"", None).unwrap_err();
        assert!(ambiguous.contains("matches 2 elements"), "{ambiguous}");
        assert!(ambiguous.contains("w1-1 Button \"Open file\" @10,20 100x30"));
        assert!(ambiguous.contains("w1-3 Button \"Open folder\""));
        assert!(!ambiguous.contains("w1-2"), "{ambiguous}");
        let range = resolve("Button \"open\"", Some(2)).unwrap_err();
        assert!(
            range.contains("nth 2 is out of range, 2 matches"),
            "{range}"
        );
        let miss = resolve("Button \"open filez\"", None).unwrap_err();
        assert!(miss.starts_with("no element matches `Button \"open filez\"`; near:"));
        for id in ["w1-1", "w1-3", "w1-4"] {
            assert!(miss.contains(&format!("{id} Button")), "{miss}");
        }
        let gone = resolve("#w1-9", None).unwrap_err();
        assert!(gone.contains("gone"), "{gone}");
    }

    #[test]
    fn web_refs_name_a_view_and_a_node() {
        assert_eq!(parse_ref("w3-12"), Some((3, 12)));
        assert_eq!(parse_ref("w3"), None);
        assert_eq!(parse_ref("e3"), None);
        assert_eq!(parse_ref("w-1"), None);
    }
}
