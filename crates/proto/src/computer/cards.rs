use super::{
    ComputerConsentApp, ComputerConsentScope, ComputerPermission, list_computer_permissions,
    sort_computer_permissions,
};
use crate::names::plain_file;
use crate::{UserInputAnswer, UserInputQuestion};

pub const COMPUTER_CONSENT_ALLOW: &str = "Allow";
pub const COMPUTER_CONSENT_DECLINE: &str = "Deny";
pub const COMPUTER_CONSENT_ALWAYS_PREFIX: &str = "Always allow ";
/// An always-allowed site sits in the same list as the apps, told apart by this.
pub const COMPUTER_ALLOWED_SITE_PREFIX: &str = "site:";
/// The tool a consent card names when it asks for macOS permissions.
pub const COMPUTER_PERMISSIONS_TOOL: &str = "computer_permissions";
/// What `pane_consent_kind` calls that card.
pub const COMPUTER_PERMISSIONS_KIND: &str = "permissions";
/// What it calls the card for a browser profile the person is signed in with.
pub const COMPUTER_PROFILE_KIND: &str = "profile";
pub const COMPUTER_FOREGROUND_ALLOW: &str = "Allow for this turn";
pub const COMPUTER_FOREGROUND_DECLINE: &str = "No";
pub const COMPUTER_CONTROL_ON_DISCLOSURE: &str = "Computer control is on for this turn. If the user uses an app you are driving, input pauses: read fresh state and continue. If a computer tool returns user_revoked, the user pressed Stop: stop using computer tools and summarize.";
pub const COMPUTER_USER_PAUSE_NOTE_PREFIX: &str = "Paused while you used ";
pub const COMPUTER_ESCAPE_STOP_NOTICE: &str = "Computer use stopped: Escape was pressed";
pub const COMPUTER_DESKTOP_REVOKED_NOTE: &str = "Desktop access revoked by you";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevokeSource {
    Escape,
    Stop,
}

impl RevokeSource {
    pub fn hint(self) -> &'static str {
        match self {
            Self::Escape => "Esc",
            Self::Stop => "Stop",
        }
    }
}

pub fn consent_always_label(app: &ComputerConsentApp) -> Option<String> {
    app.verified()
        .then(|| format!("{COMPUTER_CONSENT_ALWAYS_PREFIX}{}", app.name))
}

pub fn site_always_label(origin: &str) -> String {
    format!("{COMPUTER_CONSENT_ALWAYS_PREFIX}{}", site_name(origin))
}

/// A site as the person reads it: only an address that is not https keeps its scheme.
pub fn site_name(origin: &str) -> &str {
    origin.strip_prefix("https://").unwrap_or(origin)
}

pub fn foreground_allowed(answers: &[UserInputAnswer]) -> Option<bool> {
    let labels: Vec<&str> = answers
        .iter()
        .flat_map(|answer| answer.labels.iter().map(String::as_str))
        .collect();
    if labels.is_empty() {
        None
    } else {
        Some(labels.contains(&COMPUTER_FOREGROUND_ALLOW))
    }
}

pub const COMPUTER_DENIED_TITLE: &str = "Computer is off for ordinary turns";
pub const COMPUTER_DENIED_HINT: &str =
    "Send this request with /computer-use to let the agent use the desktop once.";
pub const COMPUTER_DENIED_ACTION: &str = "Use for this request";
pub const COMPUTER_SETUP_NOTE: &str = "Computer control needs setup";
pub const COMPUTER_UNAVAILABLE_NOTE: &str = "Computer is unavailable for this turn";
const CAPABILITY_DENIED_CODE: &str = "capability_denied";
const LEGACY_CONTROL_ON_NOTE: &str = "Computer control ON for this turn: the agent is driving the desktop and the user can switch it off in Settings.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComputerNotice {
    Disclosure,
    Revoked,
    Paused,
    SetupRequired,
    Unavailable,
    ControlDenied,
    Foreground,
    LeftOpen,
}

pub fn left_open_app(note: &str) -> Option<&str> {
    let rest = note.strip_prefix("Left ")?;
    let rest = rest
        .strip_suffix(" windows open")
        .or_else(|| rest.strip_suffix(" window open"))?;
    let (count, app) = rest.split_once(' ')?;
    (count.parse::<usize>().is_ok_and(|count| count > 0) && !app.trim().is_empty()).then_some(app)
}

pub fn computer_notice(note: &str) -> Option<ComputerNotice> {
    if left_open_app(note).is_some() {
        return Some(ComputerNotice::LeftOpen);
    }
    if note
        .strip_prefix(COMPUTER_USER_PAUSE_NOTE_PREFIX)
        .is_some_and(|app| !app.is_empty())
    {
        return Some(ComputerNotice::Paused);
    }
    match note {
        COMPUTER_CONTROL_ON_DISCLOSURE | LEGACY_CONTROL_ON_NOTE => Some(ComputerNotice::Disclosure),
        COMPUTER_DESKTOP_REVOKED_NOTE | COMPUTER_ESCAPE_STOP_NOTICE => {
            Some(ComputerNotice::Revoked)
        }
        COMPUTER_SETUP_NOTE => Some(ComputerNotice::SetupRequired),
        COMPUTER_UNAVAILABLE_NOTE => Some(ComputerNotice::Unavailable),
        _ => None,
    }
}

pub fn revoked_label(text: &str, hint: Option<&str>) -> String {
    let escape = text == COMPUTER_ESCAPE_STOP_NOTICE || hint == Some(RevokeSource::Escape.hint());
    let suffix = if escape { " (Esc)" } else { "" };
    format!("{COMPUTER_DESKTOP_REVOKED_NOTE}{suffix}")
}

pub fn is_control_denied(is_error: bool, output: Option<&str>) -> bool {
    is_error && output.is_some_and(|output| output.contains(CAPABILITY_DENIED_CODE))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComputerRequest {
    EnableControl,
    OpenSetup(Vec<ComputerPermission>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentOutcome {
    Allowed,
    AlwaysAllowed,
    Declined,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsentChoice {
    Allow,
    AlwaysAllow(String),
    Decline,
}

impl ConsentChoice {
    pub fn answer_label(&self) -> &str {
        match self {
            Self::Allow => COMPUTER_CONSENT_ALLOW,
            Self::AlwaysAllow(label) => label,
            Self::Decline => COMPUTER_CONSENT_DECLINE,
        }
    }

    pub fn outcome(&self) -> ConsentOutcome {
        match self {
            Self::Allow => ConsentOutcome::Allowed,
            Self::AlwaysAllow(_) => ConsentOutcome::AlwaysAllowed,
            Self::Decline => ConsentOutcome::Declined,
        }
    }
}

pub fn consent_question(questions: &[UserInputQuestion]) -> Option<&UserInputQuestion> {
    questions.iter().find(|question| question.is_consent())
}

pub fn consent_app(question: &UserInputQuestion) -> Option<ComputerConsentApp> {
    match &question.kind {
        Some(crate::UserInputKind::Consent { app, .. }) => app.clone(),
        _ => None,
    }
}

pub fn consent_scope(question: &UserInputQuestion) -> ComputerConsentScope {
    match &question.kind {
        Some(crate::UserInputKind::Consent { scope, .. }) => *scope,
        _ => ComputerConsentScope::Task,
    }
}

pub fn foreground_outcome_label(
    questions: &[UserInputQuestion],
    answers: Option<&[UserInputAnswer]>,
) -> Option<String> {
    let app = questions.iter().find_map(|question| match &question.kind {
        Some(crate::UserInputKind::Foreground { app }) => Some(app.as_ref()),
        _ => None,
    })?;
    let app = app.map_or("the app", |app| app.name.as_str());
    Some(if foreground_allowed(answers?)? {
        format!("You allowed {app} to come to the front")
    } else {
        format!("You kept {app} in the background")
    })
}

pub const COMPUTER_FOREGROUND_DETAIL: &str =
    "Zeron needs it in front to type. It will cover your screen until the turn ends.";

pub fn foreground_title(app: Option<&str>) -> String {
    format!("Bring {} to the front?", app.unwrap_or("the app"))
}

fn consent_action(question: &UserInputQuestion) -> Option<(&str, Option<&str>)> {
    match &question.kind {
        Some(crate::UserInputKind::Consent {
            tool: Some(tool),
            params,
            ..
        }) => Some((tool.as_str(), params.as_deref())),
        _ => None,
    }
}

pub fn is_pane_consent(tool: &str, params: Option<&str>) -> bool {
    crate::tools::renamed(tool) == crate::tools::BROWSER_TOOL
        && params
            .and_then(|params| serde_json::from_str::<serde_json::Value>(params).ok())
            .is_some_and(|params| {
                matches!(
                    params["kind"].as_str(),
                    Some("origin" | "sign_in" | "upload" | "download")
                )
            })
}

pub fn pane_consent_kind(question: &UserInputQuestion) -> Option<String> {
    let (tool, params) = consent_action(question)?;
    if tool == COMPUTER_PERMISSIONS_TOOL {
        return Some(COMPUTER_PERMISSIONS_KIND.to_owned());
    }
    let fields = serde_json::from_str::<serde_json::Value>(params?).ok()?;
    if asks_profile(&fields) {
        return Some(COMPUTER_PROFILE_KIND.to_owned());
    }
    if !is_pane_consent(tool, params) {
        return None;
    }
    fields["kind"].as_str().map(str::to_owned)
}

fn asks_profile(params: &serde_json::Value) -> bool {
    params["strategy"] == "existing_profile"
}

pub fn consent_action_sentence(
    tool: &str,
    params: Option<&str>,
    app: Option<&ComputerConsentApp>,
) -> String {
    let params: Option<serde_json::Value> =
        params.and_then(|params| serde_json::from_str(params).ok());
    let tool = super::presentation::computer_tool_name(tool).unwrap_or(tool);
    let mut sentence = super::presentation::describe_computer_call(
        tool,
        params.as_ref().and_then(serde_json::Value::as_object),
    );
    if let Some(app) = app
        && !sentence.contains(app.name.as_str())
    {
        sentence.push_str(" in ");
        sentence.push_str(&app.name);
    }
    sentence
}

pub fn consent_outcome(
    resolved: bool,
    answers: Option<&[UserInputAnswer]>,
) -> Option<ConsentOutcome> {
    let labels: Vec<&str> = answers
        .unwrap_or_default()
        .iter()
        .flat_map(|answer| answer.labels.iter().map(String::as_str))
        .collect();
    if labels.contains(&COMPUTER_CONSENT_ALLOW) {
        Some(ConsentOutcome::Allowed)
    } else if labels
        .iter()
        .any(|label| label.starts_with(COMPUTER_CONSENT_ALWAYS_PREFIX))
    {
        Some(ConsentOutcome::AlwaysAllowed)
    } else if !labels.is_empty() {
        Some(ConsentOutcome::Declined)
    } else if resolved {
        Some(ConsentOutcome::Cancelled)
    } else {
        None
    }
}

pub fn consent_answers(question_id: &str, choice: &ConsentChoice) -> Vec<UserInputAnswer> {
    vec![UserInputAnswer {
        question_id: question_id.to_owned(),
        labels: vec![choice.answer_label().to_owned()],
        note: None,
    }]
}

/// A consent card's words, the same on every device: what it asks, and what a yes means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentCard {
    pub title: String,
    pub detail: String,
    pub choices: Vec<(ConsentChoice, String)>,
}

pub fn consent_card(question: &UserInputQuestion) -> ConsentCard {
    let scope = consent_scope(question);
    let app = consent_app(question);
    let title = consent_action(question)
        .and_then(|(tool, params)| consent_words(scope, app.as_ref(), tool, params))
        .map_or_else(|| consent_card_title(scope, app.as_ref()), |words| words.0);
    let pane = pane_consent_kind(question);
    let mut choices = consent_choices(scope, app.as_ref(), pane.as_deref());
    // An engine from before "Always" for a site reads that answer as a no.
    choices.retain(|(choice, _)| match choice {
        ConsentChoice::AlwaysAllow(label) if pane.is_some() => question.options.contains(label),
        _ => true,
    });
    ConsentCard {
        title,
        detail: consent_detail(question),
        choices,
    }
}

pub fn consent_detail(question: &UserInputQuestion) -> String {
    if let Some((tool, params)) = consent_action(question) {
        let app = consent_app(question);
        return consent_words(consent_scope(question), app.as_ref(), tool, params).map_or_else(
            || consent_action_sentence(tool, params, app.as_ref()),
            |words| words.1,
        );
    }
    let text = question.question.trim();
    match consent_scope(question) {
        ComputerConsentScope::Task => text
            .split_once("? ")
            .map_or(text, |(_, rest)| rest.trim_start())
            .to_owned(),
        ComputerConsentScope::Call => text.to_owned(),
    }
}

/// The title and detail of a card that asks for something lasting, a permission or a page's
/// action; `None` for the yes to one call, which says the call itself.
pub fn consent_words(
    scope: ComputerConsentScope,
    app: Option<&ComputerConsentApp>,
    tool: &str,
    params: Option<&str>,
) -> Option<(String, String)> {
    let fields: serde_json::Value = params
        .and_then(|params| serde_json::from_str(params).ok())
        .unwrap_or_default();
    if tool == COMPUTER_PERMISSIONS_TOOL {
        return Some(permission_words(&fields));
    }
    if is_pane_consent(tool, params) {
        return Some(pane_words(&fields, app));
    }
    if scope == ComputerConsentScope::Call {
        let tool = super::presentation::computer_tool_name(tool).unwrap_or(tool);
        return (tool == "computer_read_clipboard").then(|| {
            (
                "Let the agent read the clipboard?".to_owned(),
                "It reads what you copied last, this once.".to_owned(),
            )
        });
    }
    let detail = match app {
        Some(app) if asks_profile(&fields) => {
            return Some((
                format!("Let the agent use your {}?", app.name),
                "It reads and acts in the tabs you are signed in to.".to_owned(),
            ));
        }
        Some(app) => {
            let unconfirmed = if app.verified() {
                ""
            } else {
                " Zeron could not confirm which app this is, so a yes lasts for this reply only."
            };
            format!(
                "It sees and controls {} windows in the background. Your mouse and keyboard stay yours.{unconfirmed}",
                app.name
            )
        }
        None => "It sees and controls your apps in the background until this reply ends. Your mouse and keyboard stay yours.".to_owned(),
    };
    Some((consent_card_title(scope, app), detail))
}

fn pane_words(fields: &serde_json::Value, app: Option<&ComputerConsentApp>) -> (String, String) {
    let site = app.map_or("this site", |app| site_name(&app.name));
    let name = |name: &str| plain_file(&name.replace('"', ""), 80);
    match fields["kind"].as_str() {
        Some("sign_in") => (
            format!("Let the agent sign in on {site}?"),
            "It is about to type a password into this page in the Zeron browser.".to_owned(),
        ),
        Some("upload") => {
            let files: Vec<String> = fields["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(name)
                .collect();
            (
                format!("Let the agent upload to {site}?"),
                format!(
                    "\"{}\" goes to {}.",
                    files.join("\", \""),
                    fields["url"].as_str().unwrap_or(site)
                ),
            )
        }
        Some("download") => (
            format!("Save a file from {site}?"),
            format!(
                "\"{}\" goes into this chat's folder.",
                name(fields["name"].as_str().unwrap_or("The download"))
            ),
        ),
        _ => (
            format!("Let the agent use {site}?"),
            "It acts as you there, with your sign-in. Passwords and card numbers still wait for you.".to_owned(),
        ),
    }
}

/// What a permission card's params say: what is missing, and why System Settings did not open.
pub fn permission_params(missing: &[ComputerPermission], problem: Option<&str>) -> String {
    serde_json::json!({ "missing": missing, "problem": problem }).to_string()
}

fn permission_words(fields: &serde_json::Value) -> (String, String) {
    let missing: Vec<ComputerPermission> =
        serde_json::from_value(fields["missing"].clone()).unwrap_or_default();
    let missing = sort_computer_permissions(&missing);
    let need = |permission: &ComputerPermission| match permission {
        ComputerPermission::Accessibility => "click and type in your apps",
        ComputerPermission::ScreenRecording => "see the screen",
        ComputerPermission::InputMonitoring => "notice when you take over",
    };
    let title = if missing.is_empty() {
        "Turn on Zeron's macOS permission first".to_owned()
    } else {
        format!("Turn on {} first", list_computer_permissions(&missing))
    };
    let mut detail = match missing.as_slice() {
        [ComputerPermission::ScreenRecording] => {
            "Without it Zeron can't see the screen. The agent goes on by itself once it is on, or without pictures if you say not now.".to_owned()
        }
        [only] => format!(
            "Without it Zeron can't {}, so nothing has started. The agent goes on by itself once it is on.",
            need(only)
        ),
        [] => "Nothing has started. The agent goes on by itself once it is on.".to_owned(),
        several => {
            let each: Vec<String> = several
                .iter()
                .map(|permission| format!("{}: to {}.", permission.label(), need(permission)))
                .collect();
            format!(
                "{} Nothing has started. The agent goes on by itself once they are on.",
                each.join(" ")
            )
        }
    };
    if missing
        .iter()
        .any(|p| *p != ComputerPermission::Accessibility)
    {
        detail.push_str(" If macOS asks to quit and reopen Zeron, say yes: the agent waits.");
    }
    if let Some(problem) = fields["problem"].as_str() {
        detail = format!("{problem} {detail}");
    }
    (title, detail)
}

pub fn consent_title(scope: ComputerConsentScope) -> &'static str {
    match scope {
        ComputerConsentScope::Task => "Let the agent use this Mac?",
        ComputerConsentScope::Call => "Approve this tool call?",
    }
}

pub fn consent_card_title(scope: ComputerConsentScope, app: Option<&ComputerConsentApp>) -> String {
    match (scope, app) {
        (ComputerConsentScope::Task, Some(app)) => format!("Let the agent use {}?", app.name),
        _ => consent_title(scope).to_owned(),
    }
}

pub const COMPUTER_FIRST_USE_DISCLOSURE: &str = "Computer use lets Zeron use apps on your computer. It may take screenshots and act in the background. You can stop it at any time from the chat.";

pub fn consent_choices(
    scope: ComputerConsentScope,
    app: Option<&ComputerConsentApp>,
    pane: Option<&str>,
) -> Vec<(ConsentChoice, String)> {
    let always = match pane {
        Some("origin") => app.map(|app| site_always_label(&app.name)),
        None | Some(COMPUTER_PROFILE_KIND) if scope == ComputerConsentScope::Task => {
            app.and_then(consent_always_label)
        }
        _ => None,
    };
    let (allow, decline) = match (pane, scope) {
        (Some(COMPUTER_PERMISSIONS_KIND), _) => ("Open System Settings", "Not now"),
        (Some(COMPUTER_PROFILE_KIND), ComputerConsentScope::Task) => {
            ("Allow for this task", COMPUTER_CONSENT_DECLINE)
        }
        _ if always.is_some() => ("Allow in this chat", COMPUTER_CONSENT_DECLINE),
        (None, ComputerConsentScope::Task) => ("Allow for this task", COMPUTER_CONSENT_DECLINE),
        _ => ("Allow once", COMPUTER_CONSENT_DECLINE),
    };
    let mut choices = vec![(ConsentChoice::Allow, allow.to_owned())];
    choices.extend(always.map(|label| (ConsentChoice::AlwaysAllow(label), "Always".to_owned())));
    choices.push((ConsentChoice::Decline, decline.to_owned()));
    choices
}

pub fn consent_choice_key(choice: &ConsentChoice) -> &'static str {
    match choice {
        ConsentChoice::Allow => "allow",
        ConsentChoice::AlwaysAllow(_) => "always",
        ConsentChoice::Decline => "deny",
    }
}

const TERMINALS: &[&str] = &[
    "com.apple.terminal",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.warp-stable",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "io.alacritty",
    "com.github.wez.wezterm",
    "co.zeit.hyper",
    "terminal",
    "iterm",
    "iterm2",
    "ghostty",
    "warp",
    "kitty",
    "alacritty",
    "wezterm",
    "hyper",
];

const MESSAGING: &[&str] = &[
    "com.apple.mail",
    "com.apple.mobilesms",
    "com.tinyspeck.slackmacgap",
    "com.hnc.discord",
    "ru.keepcoder.telegram",
    "net.whatsapp.whatsapp",
    "com.microsoft.teams",
    "com.microsoft.teams2",
    "com.microsoft.outlook",
    "org.whispersystems.signal-desktop",
    "mail",
    "messages",
    "slack",
    "discord",
    "telegram",
    "whatsapp",
    "microsoft teams",
    "microsoft outlook",
    "outlook",
    "signal",
];

const BROWSERS: &[&str] = &[
    "com.apple.safari",
    "com.google.chrome",
    "com.google.chrome.canary",
    "org.mozilla.firefox",
    "com.microsoft.edgemac",
    "company.thebrowser.browser",
    "com.brave.browser",
    "com.operasoftware.opera",
    "com.vivaldi.vivaldi",
    "net.imput.helium",
    "company.thebrowser.dia",
    "safari",
    "google chrome",
    "chrome",
    "firefox",
    "microsoft edge",
    "arc",
    "brave browser",
    "opera",
    "vivaldi",
    "helium",
    "dia",
];

const FILES: &[&str] = &["com.apple.finder", "finder"];

pub fn elevated_risk(app: &ComputerConsentApp) -> Option<&'static str> {
    let bundle = app.bundle_id.as_deref().map(str::to_lowercase);
    let name = app.name.trim().to_lowercase();
    // One of two apps with this name carries its bundle id too.
    let name = bundle
        .as_deref()
        .and_then(|bundle| name.strip_suffix(&format!(" ({bundle})")))
        .unwrap_or(&name);
    let listed = |list: &[&str]| {
        list.iter()
            .any(|entry| bundle.as_deref() == Some(*entry) || name == *entry)
    };
    if listed(TERMINALS) {
        Some("Zeron could run commands that change files and settings on this Mac.")
    } else if listed(MESSAGING) {
        Some("Zeron could read your messages and send them as you.")
    } else if listed(BROWSERS) {
        Some("Zeron could act on websites where you are signed in.")
    } else if listed(FILES) {
        Some("Zeron could move, rename or delete your files.")
    } else {
        None
    }
}

pub fn consent_event_label(
    outcome: ConsentOutcome,
    scope: ComputerConsentScope,
    app: Option<&ComputerConsentApp>,
    pane: Option<&str>,
) -> String {
    let name = app.map(|app| app.name.as_str());
    if pane == Some(COMPUTER_PERMISSIONS_KIND) {
        let what = name.unwrap_or("a macOS permission");
        return match outcome {
            ConsentOutcome::Allowed | ConsentOutcome::AlwaysAllowed => {
                format!("Opened System Settings for {what}")
            }
            ConsentOutcome::Declined => format!("Left {what} off"),
            // The card closes unanswered when the permission comes on, too.
            ConsentOutcome::Cancelled => format!("Asked for {what}"),
        };
    }
    let profile = pane == Some(COMPUTER_PROFILE_KIND);
    if let Some(kind) = pane.filter(|_| !profile) {
        let site = name.map_or("this site", site_name);
        let what = match kind {
            "sign_in" => format!("sign-in on {site}"),
            "upload" => format!("upload to {site}"),
            "download" => format!("download from {site}"),
            _ => site.to_owned(),
        };
        return match outcome {
            ConsentOutcome::Allowed if kind == "origin" => format!("Allowed {what} in this chat"),
            ConsentOutcome::AlwaysAllowed if kind == "origin" => format!("Always allowed {what}"),
            ConsentOutcome::Allowed | ConsentOutcome::AlwaysAllowed => {
                format!("Allowed {what} once")
            }
            ConsentOutcome::Declined => format!("Declined {what}"),
            ConsentOutcome::Cancelled => "Cancelled".into(),
        };
    }
    match (outcome, scope, name) {
        (ConsentOutcome::Allowed, ComputerConsentScope::Task, Some(name))
            if !profile && app.is_some_and(ComputerConsentApp::verified) =>
        {
            format!("Allowed {name} in this chat")
        }
        (ConsentOutcome::Allowed, ComputerConsentScope::Task, Some(name)) => {
            format!("Allowed {name} for this task")
        }
        (ConsentOutcome::Allowed, ComputerConsentScope::Task, None) => {
            "Allowed Computer for this task".into()
        }
        (ConsentOutcome::Allowed, ComputerConsentScope::Call, Some(name)) => {
            format!("Allowed {name} once")
        }
        (ConsentOutcome::Allowed, ComputerConsentScope::Call, None) => "Allowed once".into(),
        (ConsentOutcome::AlwaysAllowed, _, Some(name)) => format!("Always allowed {name}"),
        (ConsentOutcome::AlwaysAllowed, _, None) => "Always allowed".into(),
        (ConsentOutcome::Declined, _, Some(name)) => format!("Declined {name}"),
        (ConsentOutcome::Declined, _, None) => "Declined".into(),
        (ConsentOutcome::Cancelled, _, _) => "Cancelled".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(labels: &[&str]) -> Vec<UserInputAnswer> {
        vec![UserInputAnswer {
            question_id: "consent".into(),
            labels: labels.iter().map(|l| l.to_string()).collect(),
            note: None,
        }]
    }

    #[test]
    fn engine_notes_map_to_their_cards_and_nothing_else_does() {
        assert_eq!(
            computer_notice(COMPUTER_CONTROL_ON_DISCLOSURE),
            Some(ComputerNotice::Disclosure)
        );
        assert_eq!(
            computer_notice(LEGACY_CONTROL_ON_NOTE),
            Some(ComputerNotice::Disclosure)
        );
        assert_eq!(
            computer_notice(COMPUTER_ESCAPE_STOP_NOTICE),
            Some(ComputerNotice::Revoked)
        );
        assert_eq!(
            computer_notice(COMPUTER_DESKTOP_REVOKED_NOTE),
            Some(ComputerNotice::Revoked)
        );
        assert_eq!(
            computer_notice("Computer control needs setup"),
            Some(ComputerNotice::SetupRequired)
        );
        assert_eq!(
            computer_notice("Computer is unavailable for this turn"),
            Some(ComputerNotice::Unavailable)
        );
        assert_eq!(computer_notice("Context compacted"), None);
    }

    #[test]
    fn a_takeover_note_is_a_paused_event_whatever_the_app() {
        for app in ["Ghostty", "the target window"] {
            assert_eq!(
                computer_notice(&format!("{COMPUTER_USER_PAUSE_NOTE_PREFIX}{app}")),
                Some(ComputerNotice::Paused)
            );
        }
        assert_eq!(computer_notice("Paused"), None);
    }

    #[test]
    fn a_revoke_row_says_who_took_the_desktop_and_how() {
        assert_eq!(
            revoked_label(COMPUTER_DESKTOP_REVOKED_NOTE, Some("Esc")),
            "Desktop access revoked by you (Esc)"
        );
        assert_eq!(
            revoked_label(COMPUTER_DESKTOP_REVOKED_NOTE, Some("Stop")),
            "Desktop access revoked by you"
        );
        assert_eq!(
            revoked_label(COMPUTER_ESCAPE_STOP_NOTICE, None),
            "Desktop access revoked by you (Esc)"
        );
    }

    #[test]
    fn consent_outcome_reads_the_persisted_answer() {
        assert_eq!(consent_outcome(false, None), None);
        assert_eq!(
            consent_outcome(true, Some(&answer(&["Allow"]))),
            Some(ConsentOutcome::Allowed)
        );
        assert_eq!(
            consent_outcome(true, Some(&answer(&["Deny"]))),
            Some(ConsentOutcome::Declined)
        );
        assert_eq!(
            consent_outcome(true, Some(&answer(&["Decline"]))),
            Some(ConsentOutcome::Declined),
            "cards answered before the Deny label still read as declined"
        );
        assert_eq!(
            consent_outcome(true, Some(&[])),
            Some(ConsentOutcome::Cancelled)
        );
        assert_eq!(consent_outcome(true, None), Some(ConsentOutcome::Cancelled));
    }

    #[test]
    fn terminals_messaging_browsers_and_finder_carry_an_elevated_risk() {
        let app = |name: &str, bundle: Option<&str>| ComputerConsentApp {
            name: name.into(),
            bundle_id: bundle.map(str::to_owned),
            pid: None,
        };
        for (name, bundle) in [
            ("Ghostty", Some("com.mitchellh.ghostty")),
            ("Terminal", None),
            ("Terminal (org.other.Terminal)", Some("org.other.Terminal")),
            ("iTerm2", Some("com.googlecode.iterm2")),
            ("Messages", Some("com.apple.MobileSMS")),
            ("Slack", None),
            ("Discord", Some("com.hnc.Discord")),
            ("Mail", Some("com.apple.mail")),
            ("Safari", Some("com.apple.Safari")),
            ("Google Chrome", None),
            ("Helium", Some("net.imput.helium")),
            ("Dia", Some("company.thebrowser.dia")),
            ("Finder", Some("com.apple.finder")),
        ] {
            assert!(
                elevated_risk(&app(name, bundle)).is_some(),
                "{name} is high risk"
            );
        }
        for (name, bundle) in [
            ("Calculator", Some("com.apple.calculator")),
            ("Notes", None),
            ("Terminally Chill", None),
        ] {
            assert_eq!(elevated_risk(&app(name, bundle)), None, "{name}");
        }
        assert_eq!(
            elevated_risk(&app("Ghostty", Some("com.mitchellh.ghostty"))),
            Some("Zeron could run commands that change files and settings on this Mac.")
        );
    }

    #[test]
    fn a_settled_consent_reads_as_its_outcome() {
        let app = safari(Some("com.apple.Safari"));
        let task = ComputerConsentScope::Task;
        let call = ComputerConsentScope::Call;
        let cases = [
            (
                ConsentOutcome::Allowed,
                task,
                Some(&app),
                "Allowed Safari in this chat",
            ),
            (
                ConsentOutcome::Allowed,
                task,
                None,
                "Allowed Computer for this task",
            ),
            (ConsentOutcome::Allowed, call, None, "Allowed once"),
            (
                ConsentOutcome::AlwaysAllowed,
                task,
                Some(&app),
                "Always allowed Safari",
            ),
            (
                ConsentOutcome::Declined,
                task,
                Some(&app),
                "Declined Safari",
            ),
            (ConsentOutcome::Declined, call, None, "Declined"),
            (ConsentOutcome::Cancelled, task, Some(&app), "Cancelled"),
        ];
        for (outcome, scope, app, expected) in cases {
            let label = consent_event_label(outcome, scope, app, None);
            assert_eq!(label, expected);
            assert!(
                !label.contains("com.apple") && !label.contains("42"),
                "{label}"
            );
        }
    }

    fn safari(bundle_id: Option<&str>) -> ComputerConsentApp {
        ComputerConsentApp {
            name: "Safari".into(),
            bundle_id: bundle_id.map(str::to_owned),
            pid: Some(42),
        }
    }

    #[test]
    fn an_app_and_a_site_offer_the_same_choices_and_always_only_when_known() {
        let verified = safari(Some("com.apple.Safari"));
        let task = ComputerConsentScope::Task;
        assert_eq!(
            consent_card_title(task, Some(&verified)),
            "Let the agent use Safari?"
        );
        let labels = |choices: Vec<(ConsentChoice, String)>| {
            choices
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>()
        };
        let lasting = ["Allow in this chat", "Always", "Deny"];
        assert_eq!(
            labels(consent_choices(task, Some(&verified), None)),
            lasting
        );
        let params = r#"{"kind":"origin","origin":"https://shop.example"}"#;
        let mut site = consent(
            ComputerConsentScope::Call,
            Some(ComputerConsentApp {
                name: "https://shop.example".into(),
                bundle_id: None,
                pid: None,
            }),
            Some("browser"),
            Some(params),
            "",
        );
        site.options = vec![
            "Allow".into(),
            "Always allow shop.example".into(),
            "Deny".into(),
        ];
        let card = consent_card(&site);
        assert_eq!(card.title, "Let the agent use shop.example?");
        assert_eq!(card.choices[1].0.answer_label(), site.options[1]);
        assert_eq!(labels(card.choices), lasting);
        site.options.remove(1);
        assert_eq!(
            labels(consent_card(&site).choices),
            ["Allow in this chat", "Deny"],
            "an engine that never offered Always would read it as a no"
        );
        let unverified = safari(None);
        assert_eq!(
            consent_card_title(task, Some(&unverified)),
            "Let the agent use Safari?"
        );
        assert_eq!(
            consent_choices(task, Some(&unverified), None)
                .into_iter()
                .map(|(choice, _)| choice)
                .collect::<Vec<_>>(),
            [ConsentChoice::Allow, ConsentChoice::Decline]
        );
        assert_eq!(
            labels(consent_choices(task, None, None)),
            ["Allow for this task", "Deny"]
        );
        let profile = consent(
            task,
            Some(verified.clone()),
            Some("computer_browser_prepare"),
            Some(r#"{"strategy":"existing_profile"}"#),
            "",
        );
        let kind = pane_consent_kind(&profile);
        assert_eq!(
            labels(consent_choices(task, Some(&verified), kind.as_deref())),
            ["Allow for this task", "Always", "Deny"]
        );
        assert_eq!(
            consent_event_label(
                ConsentOutcome::Allowed,
                task,
                Some(&verified),
                kind.as_deref()
            ),
            "Allowed Safari for this task"
        );
    }

    #[test]
    fn a_permission_card_names_what_is_missing_and_its_button_opens_settings() {
        use ComputerPermission::{Accessibility, InputMonitoring, ScreenRecording};
        let card = |missing: &[ComputerPermission]| {
            consent_card(&consent(
                ComputerConsentScope::Call,
                None,
                Some(COMPUTER_PERMISSIONS_TOOL),
                Some(&permission_params(missing, None)),
                "",
            ))
        };
        let one = card(&[InputMonitoring]);
        assert_eq!(one.title, "Turn on Input Monitoring first");
        assert!(
            one.detail
                .starts_with("Without it Zeron can't notice when you take over"),
            "{}",
            one.detail
        );
        let shown: Vec<(&str, &str)> = one
            .choices
            .iter()
            .map(|(choice, label)| (choice.answer_label(), label.as_str()))
            .collect();
        assert_eq!(
            shown,
            [("Allow", "Open System Settings"), ("Deny", "Not now")]
        );
        let all = card(&[InputMonitoring, ScreenRecording, Accessibility]);
        assert_eq!(
            all.title,
            "Turn on Accessibility, Screen Recording and Input Monitoring first"
        );
        assert!(
            card(&[ScreenRecording])
                .detail
                .contains("without pictures if you say not now")
        );
    }

    fn consent(
        scope: ComputerConsentScope,
        app: Option<ComputerConsentApp>,
        tool: Option<&str>,
        params: Option<&str>,
        question: &str,
    ) -> UserInputQuestion {
        UserInputQuestion {
            approval: false,
            note: None,
            id: "consent".into(),
            header: "Computer".into(),
            question: question.into(),
            options: vec!["Allow".into(), "Deny".into()],
            multi_select: false,
            kind: Some(crate::UserInputKind::Consent {
                scope,
                app,
                tool: tool.map(str::to_owned),
                params: params.map(str::to_owned),
            }),
            prefill: None,
            multiline: false,
            action: None,
            details: Vec::new(),
            allow_note: false,
            quick: false,
        }
    }

    #[test]
    fn the_task_question_drops_its_title_sentence() {
        let task = ComputerConsentScope::Task;
        assert_eq!(
            consent_detail(&consent(
                task,
                None,
                None,
                None,
                "Allow Computer for this task? The agent will use this Mac's apps until this response ends."
            )),
            "The agent will use this Mac's apps until this response ends."
        );
        assert_eq!(
            consent_detail(&consent(
                task,
                Some(safari(Some("com.apple.Safari"))),
                None,
                None,
                "Allow Computer to use Safari (com.apple.Safari)? The agent wants to run computer_click."
            )),
            "The agent wants to run computer_click.",
            "an old doc's title sentence drops even with its bundle id"
        );
        assert_eq!(
            consent_detail(&consent(
                ComputerConsentScope::Call,
                None,
                None,
                None,
                "Allow the agent to read the clipboard once?"
            )),
            "Allow the agent to read the clipboard once?"
        );
    }

    #[test]
    fn consent_body_names_the_action_never_the_tool_or_typed_text() {
        let ghostty = ComputerConsentApp {
            name: "Ghostty".into(),
            bundle_id: Some("com.mitchellh.ghostty".into()),
            pid: Some(4242),
        };
        let question = consent(
            ComputerConsentScope::Task,
            Some(ghostty.clone()),
            Some("computer_type_text"),
            Some(r#"{"window_id":"cua:4242:17","text":"hunter2"}"#),
            "Allow Computer to use Ghostty? The agent will use Ghostty until this response ends.",
        );
        let detail = consent_detail(&question);
        assert!(
            detail.starts_with("It sees and controls Ghostty windows in the background."),
            "{detail}"
        );
        for leak in ["computer_", "hunter2", "com.mitchellh", "4242"] {
            assert!(!detail.contains(leak), "{leak}: {detail}");
        }
        let launch = consent(
            ComputerConsentScope::Call,
            Some(ghostty),
            Some("mcp__zeron__computer_launch_app"),
            Some(r#"{"app":"Ghostty"}"#),
            "",
        );
        assert_eq!(consent_detail(&launch), "Open Ghostty");
        let site = ComputerConsentApp {
            name: "https://example.org".into(),
            bundle_id: None,
            pid: None,
        };
        let pane = consent(
            ComputerConsentScope::Call,
            Some(site.clone()),
            Some("browser"),
            Some(r#"{"kind":"sign_in","origin":"https://example.org"}"#),
            "",
        );
        assert_eq!(
            consent_card(&pane).title,
            "Let the agent sign in on example.org?"
        );
        let kind = pane_consent_kind(&pane);
        assert_eq!(
            consent_event_label(
                ConsentOutcome::Allowed,
                ComputerConsentScope::Call,
                Some(&site),
                kind.as_deref()
            ),
            "Allowed sign-in on example.org once"
        );
        assert_eq!(
            consent_event_label(
                ConsentOutcome::Allowed,
                ComputerConsentScope::Call,
                Some(&site),
                Some("origin")
            ),
            "Allowed example.org in this chat"
        );
        let call = consent(
            ComputerConsentScope::Call,
            Some(site),
            Some("computer_zeron_browser"),
            Some(r#"{"action":"click","ref":"a1:0"}"#),
            "Allow the agent to use https://example.org once?",
        );
        assert_ne!(
            consent_detail(&call),
            "Allow the agent to use https://example.org once?",
            "an ordinary call of the pane tool keeps its action sentence"
        );
    }

    #[test]
    fn control_denial_is_read_from_the_tool_error() {
        let output = r#"{"error":{"code":"capability_denied","message":"Computer control is off for this turn; no input was sent."}}"#;
        assert!(is_control_denied(true, Some(output)));
        assert!(!is_control_denied(false, Some(output)));
        assert!(!is_control_denied(true, Some("approval_denied")));
        assert!(!is_control_denied(true, None));
    }
}
