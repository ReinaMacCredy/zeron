use serde::{Deserialize, Serialize};

use crate::{Chat, ChatIndicator, Device, Space};

pub const HAND_OFF_THREAD: &str = "Hand off thread";
pub const CONTINUE_IN_THIS_THREAD: &str = "Continue in this thread";
pub const CONTINUE_IN_A_NEW_THREAD: &str = "Continue in a new thread";
pub const HAND_OFF_TO_PROJECT: &str = "Hand off to project";
pub const CONTINUE_ON_ANOTHER_DEVICE: &str = "Continue on another device";
pub const MOVE_QUESTION: &str = "Continue this chat on another device? Its conversation, branch and uncommitted changes go along once this turn ends.";
pub const MOVE_STAY: &str = "Stay on this device";
pub const MOVE_OFFLINE: &str = "Offline";
pub const MOVE_CHILD: &str = "A chat that another chat opened stays with that chat.";
pub const MOVE_STOPPED: &str = "Not continued on another device: the turn was stopped.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveTarget {
    pub device_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn move_targets(chat: &Chat, spaces: &[Space], devices: &[Device]) -> Vec<MoveTarget> {
    let repository = chat
        .space_id
        .as_deref()
        .and_then(|id| spaces.iter().find(|space| space.id == id))
        .and_then(|space| space.repository_id.as_deref())
        .filter(|id| !id.starts_with("local:"));
    let child = chat.opened_from().is_some() || chat.delegated_by().is_some();
    devices
        .iter()
        .filter(|device| {
            device.id != chat.device_id && device.supports(crate::capabilities::CHAT_MOVE_V1)
        })
        .map(|device| {
            let space = repository.and_then(|repository| {
                spaces.iter().find(|space| {
                    space.device_id == device.id
                        && space.repository_id.as_deref() == Some(repository)
                })
            });
            let space = space.filter(|_| !child);
            let reason = match (repository, space) {
                _ if child => Some(MOVE_CHILD.to_string()),
                (_, Some(_)) => None,
                (None, _) => Some(
                    "Only a chat in a git project that other devices also have can move with its code."
                        .to_string(),
                ),
                (Some(_), None) => Some(format!(
                    "Add this repository as a project on {} first.",
                    device.name
                )),
            };
            MoveTarget {
                device_id: device.id.clone(),
                name: device.name.clone(),
                space_id: space.map(|space| space.id.clone()),
                reason,
            }
        })
        .collect()
}

pub fn move_failed_message(device: &str, err: &str) -> String {
    format!("Couldn't continue on {device}: {err}")
}

/// A handoff carries the finished conversation, so a live turn or a chat
/// with nothing finished yet has nothing to hand over.
pub fn handoff_blocked(indicator: ChatIndicator, has_finished_turn: bool) -> bool {
    matches!(
        indicator,
        ChatIndicator::Working | ChatIndicator::AwaitingInput
    ) || !has_finished_turn
}

pub fn handoff_failed_message(err: &str) -> String {
    format!("Couldn't continue in a new thread: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_idle_chat_with_a_finished_turn_hands_off() {
        assert!(!handoff_blocked(ChatIndicator::Idle, true));
        assert!(handoff_blocked(ChatIndicator::Idle, false));
        assert!(handoff_blocked(ChatIndicator::Working, true));
        assert!(handoff_blocked(ChatIndicator::AwaitingInput, true));
    }
}
