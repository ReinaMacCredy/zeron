//! What a chat's agent is doing in the browser or in the Mac's apps: one record for every place that
//! shows it (the card in the chat, the right panel, the phones).
//!
//! The engine writes it; the desktop app adds what only it can see ([`ControlReport`]). It never holds
//! typed text, a script, a window title, words from a page, or more of an address than its origin.

use serde::{Deserialize, Serialize};

/// Steps a session keeps; older ones leave the front of the list, their pictures with them.
pub const CONTROL_MAX_STEPS: usize = 100;
pub const CONTROL_LABEL_MAX: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ControlPlace {
    Browser {
        /// The agent's id for the tab.
        tab: String,
        /// None until a page has loaded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<String>,
    },
    App {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bundle_id: Option<String>,
    },
}

impl ControlPlace {
    /// What a row calls it: "shop.example", "Calculator".
    pub fn name(&self) -> &str {
        match self {
            Self::Browser { origin, .. } => origin.as_deref().map_or("Browser", |origin| {
                origin.split_once("://").map_or(origin, |(_, host)| host)
            }),
            Self::App { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ControlState {
    /// A question waits on the person: [`ControlSession::asks`].
    Asking,
    Running,
    /// The person has the tab or the app. The agent's next step waits until they hand it back.
    Held,
    /// The person ended it for this turn. The agent may still answer.
    Stopped,
    Done,
}

impl ControlState {
    pub fn over(self) -> bool {
        matches!(self, Self::Stopped | Self::Done)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepOutcome {
    Running,
    Ok,
    /// The person or a rule of Zeron's said no; nothing was done.
    Refused,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlStep {
    /// Grows by one per step of the turn, and names its picture.
    pub seq: u32,
    /// "Clicking “Add to cart”", then "Clicked “Add to cart”".
    pub label: String,
    /// [`ControlPlace::name`] when it ran.
    pub at: String,
    pub outcome: StepOutcome,
    pub started_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<i64>,
    /// Whether `GetControlPicture` has one of it.
    #[serde(default)]
    pub picture: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlSession {
    pub chat_id: String,
    /// The message whose turn it is. A turn has one session, whatever tabs and apps it uses.
    pub turn: String,
    /// Grows with every change.
    pub version: u64,
    pub state: ControlState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<ControlPlace>,
    /// The open question's request id, while `state` is asking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<String>,
    pub steps: Vec<ControlStep>,
    /// Steps that left the front of `steps`.
    #[serde(default)]
    pub dropped: u32,
}

impl ControlSession {
    pub fn step_count(&self) -> usize {
        self.dropped as usize + self.steps.len()
    }
}

/// A step's picture, masked as the agent's own screenshots are. `data` is base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlPicture {
    pub mime: String,
    pub data: String,
}

/// What the desktop app tells the engine about a chat's session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ControlReport {
    /// The person used a tab of the agent's, and it is theirs until they hand it back.
    Took,
    GaveBack,
    /// The person used an app of the agent's. The computer host keeps the agent out of it until their
    /// input goes quiet, and then says `LeftApp`.
    TouchedApp,
    LeftApp,
    /// The tab shows another site now.
    Moved {
        tab: String,
        origin: Option<String>,
    },
    /// It says nothing about who has the others: `GaveBack` does, once none of the person's is left.
    Closed {
        tab: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportControlParams {
    pub chat_id: String,
    #[serde(flatten)]
    pub report: ControlReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldControlParams {
    pub chat_id: String,
    pub held: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetControlSessionParams {
    pub chat_id: String,
    pub turn: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetControlPictureParams {
    pub chat_id: String,
    pub turn: String,
    pub seq: u32,
}
