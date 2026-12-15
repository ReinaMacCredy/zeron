use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{HarnessId, ReasoningLevel};

pub mod methods {
    pub const START_COMPARE: &str = "StartCompare";
    pub const KEEP_COMPARE: &str = "KeepCompare";
    pub const UNDO_KEEP: &str = "UndoKeep";
    pub const RETRY_COMPARE: &str = "RetryCompare";
}

/// A Compare child's place in its compare, on the child's [`crate::Delegation`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareRef {
    pub id: String,
    pub order: u32,
    /// The source checkout's HEAD when the compare started; none without git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<CompareKept>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareKept {
    pub at: DateTime<Utc>,
    /// The source agent was told on a turn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge: Option<CompareMerge>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareMerge {
    pub pre_head: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareAgent {
    pub harness: HarnessId,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning: Option<ReasoningLevel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartCompareParams {
    pub owner_chat_id: String,
    pub text: String,
    pub agents: Vec<CompareAgent>,
    #[serde(default)]
    pub client_request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepCompareParams {
    pub chat_id: String,
    #[serde(default)]
    pub without_merge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompareChildParams {
    pub chat_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum KeepOutcome {
    Kept {
        merged: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        merge: Option<CompareMerge>,
    },
    Dirty,
    Conflict {
        files: Vec<String>,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoKeepOutcome {
    pub reset: bool,
    pub merge_stays: bool,
}

/// The source chat's entry holding the person's Compare message.
pub fn prompt_entry_id(compare_id: &str) -> String {
    format!("compare-{compare_id}")
}

pub fn compare_of_entry(entry_id: &str) -> Option<&str> {
    entry_id.strip_prefix("compare-")
}
