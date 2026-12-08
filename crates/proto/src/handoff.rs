use serde::{Deserialize, Serialize};

use crate::{Chat, ChatIndicator, ChatMove, ChatMoveState, Device, Space};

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
pub const MOVE_READ_ONLY: &str = "This copy is read-only.";
pub const MOVE_KEEP_HERE: &str = "Keep it here";
pub const MOVE_DISMISS: &str = "Dismiss";

impl ChatMove {
    pub fn closes(&self) -> bool {
        matches!(self.state, ChatMoveState::Moving | ChatMoveState::Moved)
    }

    pub fn continues_as(&self) -> Option<&str> {
        (self.state == ChatMoveState::Moved).then_some(self.chat_id.as_str())
    }
}

pub fn move_closes(chat: &Chat) -> Option<&ChatMove> {
    chat.moved.as_ref().filter(|moved| moved.closes())
}

pub fn move_refusal(moved: &ChatMove) -> String {
    match moved.state {
        ChatMoveState::Moved => {
            format!("This chat moved to {}. Continue it there.", moved.device)
        }
        _ => format!("This chat is moving to {}.", moved.device),
    }
}

pub fn move_composer_note(chat: &Chat) -> Option<String> {
    move_closes(chat).map(|moved| match moved.state {
        ChatMoveState::Moved => format!("Continues on {}", moved.device),
        _ => format!("Moving to {}", moved.device),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveBanner {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel: Option<String>,
    pub failed: bool,
}

pub fn move_banner(chat: &Chat) -> Option<MoveBanner> {
    let moved = chat.moved.as_ref()?;
    let device = &moved.device;
    Some(match moved.state {
        ChatMoveState::Pending => MoveBanner {
            title: format!("Moves to {device} when this turn ends"),
            detail: None,
            open: None,
            cancel: Some(MOVE_KEEP_HERE.to_string()),
            failed: false,
        },
        ChatMoveState::Moving => MoveBanner {
            title: format!("Moving to {device}…"),
            detail: None,
            open: None,
            cancel: None,
            failed: false,
        },
        ChatMoveState::Moved => MoveBanner {
            title: format!("This chat continues on {device}"),
            detail: Some(MOVE_READ_ONLY.to_string()),
            open: Some(format!("Open on {device}")),
            cancel: None,
            failed: false,
        },
        ChatMoveState::Failed => MoveBanner {
            title: format!("Could not move to {device}"),
            detail: moved.error.clone(),
            open: None,
            cancel: Some(MOVE_DISMISS.to_string()),
            failed: true,
        },
    })
}

pub fn moved_copies<'a>(
    rows: impl IntoIterator<Item = (&'a str, bool, Option<&'a str>)>,
) -> std::collections::HashSet<&'a str> {
    let rows: Vec<_> = rows.into_iter().collect();
    let listed: std::collections::HashSet<&str> = rows
        .iter()
        .filter(|(_, archived, _)| !archived)
        .map(|(id, ..)| *id)
        .collect();
    rows.iter()
        .filter(|(_, _, continuation)| continuation.is_some_and(|id| listed.contains(id)))
        .map(|(id, ..)| *id)
        .collect()
}

pub fn move_row(chat: &Chat) -> (&str, bool, Option<&str>) {
    (
        chat.id.as_str(),
        chat.archived,
        chat.moved.as_ref().and_then(ChatMove::continues_as),
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveTarget {
    pub device_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clones: bool,
}

impl MoveTarget {
    pub fn ready(&self) -> bool {
        self.space_id.is_some() || self.clones
    }
}

pub fn move_targets(chat: &Chat, spaces: &[Space], devices: &[Device]) -> Vec<MoveTarget> {
    let repository = chat
        .space_id
        .as_deref()
        .and_then(|id| spaces.iter().find(|space| space.id == id))
        .and_then(|space| space.repository_id.as_deref())
        .filter(|id| !id.starts_with("local:"));
    let child = chat.opened_from().is_some() || chat.delegated_by().is_some();
    if move_closes(chat).is_some() {
        return Vec::new();
    }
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
            let off = device.supports(crate::capabilities::DEVICE_WORK_OFF_V1);
            let space = space.filter(|_| !child && !off);
            let clones = !child
                && !off
                && space.is_none()
                && repository.is_some()
                && device.supports(crate::capabilities::DEVICE_WORK_V1);
            let reason = match (repository, space) {
                _ if child => Some(MOVE_CHILD.to_string()),
                _ if off => Some(format!(
                    "{} isn't accepting work from other devices.",
                    device.name
                )),
                (_, Some(_)) => None,
                (Some(_), None) if clones => None,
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
                clones,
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
