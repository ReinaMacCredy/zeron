//! What a message says about things outside it, read once for as long as the message stands.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use zeron_client::workspace::WorkspaceSnapshot;
use zeron_doc::parts::{MessagePart, SubagentStatus};
use zeron_doc::schema::{MessageRole, SessionMessageEntry};
use zeron_proto::ToolCall;
use zeron_proto::agent_messages::{AgentSender, agent_message_sender, outgoing_messages};
use zeron_proto::delegation::{
    ZeronCliCommand, ZeronCliInvocation, delegating, parse_zeron_cli_command,
};

use super::rows::{controls, delegated_state, quick_hash, recipient_chat, sender_chat};
use super::{mentions, seams, tools};

/// A subagent the message started.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Spawn {
    pub doc: String,
    pub title: String,
    pub model: Option<String>,
    pub kind: Option<String>,
    pub status: Option<SubagentStatus>,
}

#[derive(Default)]
pub(crate) struct Said {
    /// The chats its rows show from `Chats`.
    pub refs: Vec<String>,
    pub spawns: Vec<Spawn>,
    /// A call that ran as this chat's own subagent: its row names this chat's model.
    native: bool,
    sender: Option<AgentSender>,
    delegated: Vec<String>,
    messaged: Vec<String>,
    titled: Vec<String>,
    pub asks: Vec<String>,
    pub command_note: bool,
    /// It has calls that a run tells.
    pub controls: bool,
    pub shells: Arc<ZeronShells>,
}

/// The shell commands of a message that call one of Zeron's tools, by part.
#[derive(Default)]
pub(crate) struct ZeronShells(HashSet<String>);

impl ZeronShells {
    /// The message's commands, each read once: `before` is what the message was with what was read of it.
    fn of(entry: &SessionMessageEntry, before: Option<(&SessionMessageEntry, &Self)>) -> Self {
        let calls = entry.parts.iter().enumerate().filter(|(at, part)| {
            let MessagePart::Tool { id, call, .. } = part else {
                return false;
            };
            let ToolCall::Exec { command } = call else {
                return false;
            };
            match before.and_then(|(old, shells)| Some((old.parts.get(*at)?, shells))) {
                Some((
                    MessagePart::Tool {
                        id: was, call: old, ..
                    },
                    shells,
                )) if was == id && old == call => shells.0.contains(id),
                _ => matches!(
                    parse_zeron_cli_command(command),
                    Some(ZeronCliCommand::Direct(ZeronCliInvocation::ToolCall { .. }))
                ),
            }
        });
        Self(calls.map(|(_, part)| part.id().to_owned()).collect())
    }

    /// A command that calls none of them. Asked before whether a call hands work over or is the advisor's: that
    /// answer costs a parse of the whole command.
    pub fn plain(&self, part: &MessagePart) -> bool {
        matches!(part, MessagePart::Tool { id, call: ToolCall::Exec { .. }, .. } if !self.0.contains(id))
    }
}

impl Said {
    fn of(entry: &SessionMessageEntry, before: Option<(&SessionMessageEntry, &Said)>) -> Self {
        let mut said = Self {
            refs: seams::entry_refs(entry),
            shells: Arc::new(ZeronShells::of(
                entry,
                before.map(|(old, said)| (old, &*said.shells)),
            )),
            ..Default::default()
        };
        if entry.role == MessageRole::User {
            let text = entry.parts.iter().find_map(|p| match p {
                MessagePart::Text { text, .. } => Some(text),
                _ => None,
            });
            said.sender = text.and_then(|text| Some(agent_message_sender(text)?.0));
        }
        said.command_note = entry.role == MessageRole::System
            && seams::user_text(entry).starts_with(zeron_proto::claude_config::COMMAND_NOTE_PREFIX);
        for part in &entry.parts {
            match part {
                MessagePart::Input { request_id, .. } => said.asks.push(request_id.clone()),
                MessagePart::Tool {
                    call,
                    chats,
                    delegate_route,
                    subagent_ref,
                    subagent_status,
                    html_render,
                    ..
                } => {
                    said.native |= delegate_route.is_some();
                    said.controls |= controls(part);
                    said.titled
                        .extend(tools::named_chats(call).map(str::to_owned));
                    if let Some(doc) = subagent_ref
                        .as_ref()
                        .filter(|doc| !doc.is_empty() && call.is_subagent_spawn())
                    {
                        said.spawns.push(Spawn {
                            doc: doc.clone(),
                            title: call.subagent_title(),
                            model: call.subagent_model().map(str::to_owned),
                            kind: mentions::subagent_kind(call),
                            status: *subagent_status,
                        });
                    }
                    if entry.role == MessageRole::User {
                        continue;
                    }
                    if !said.shells.plain(part)
                        && let Some((_, started)) = delegating(call)
                    {
                        said.delegated.extend_from_slice(chats);
                        said.delegated
                            .extend(started.into_iter().filter_map(|one| one.chat));
                    }
                    said.messaged.extend(
                        outgoing_messages(call)
                            .into_iter()
                            .flatten()
                            .map(|message| message.chat),
                    );
                    said.messaged.extend(
                        html_render
                            .iter()
                            .filter_map(|page| Some(page.from.as_ref()?.chat.clone())),
                    );
                }
                MessagePart::Page { html_render, .. } => said
                    .messaged
                    .extend(html_render.from.iter().map(|from| from.chat.clone())),
                MessagePart::PageAnswer { page_from, .. } => {
                    said.messaged.push(page_from.chat.clone())
                }
                _ => {}
            }
        }
        said
    }

    /// The chats it names, as the workspace lists them: a rename, a provider, how a delegated one stands.
    pub fn chats_sig(
        &self,
        own: Option<&str>,
        chats: &seams::Chats,
        workspace: Option<&WorkspaceSnapshot>,
    ) -> u64 {
        let mut h = DefaultHasher::new();
        self.sender
            .as_ref()
            .map(|sender| sender_chat(sender, workspace))
            .hash(&mut h);
        for chat in &self.delegated {
            recipient_chat(chat, workspace).hash(&mut h);
            delegated_state(chat, workspace).hash(&mut h);
        }
        for chat in &self.messaged {
            recipient_chat(chat, workspace).hash(&mut h);
        }
        for chat in &self.titled {
            tools::chat_title(chat, workspace).hash(&mut h);
        }
        if !self.refs.is_empty() || self.native {
            let named: Vec<_> = self.refs.iter().map(|id| chats.get(id)).collect();
            let parent = own.and_then(|id| chats.get(id));
            quick_hash(&format!("{own:?}{named:?}{parent:?}")).hash(&mut h);
        }
        h.finish()
    }
}

/// A value read from something outside the message, until that moves on.
#[derive(Default)]
pub(crate) struct At<T>(Option<(u64, T)>);

impl<T: Copy> At<T> {
    pub fn get(&mut self, rev: u64, read: impl FnOnce() -> T) -> T {
        match self.0 {
            Some((at, value)) if at == rev => value,
            _ => self.0.insert((rev, read())).1,
        }
    }
}

pub(crate) struct Facts {
    pub said: Said,
    pub chats: At<u64>,
    pub blobs: At<u64>,
    pub named: At<bool>,
}

impl Facts {
    pub fn of(
        entry: &SessionMessageEntry,
        before: Option<&(Arc<SessionMessageEntry>, Facts)>,
    ) -> Self {
        Self {
            said: Said::of(entry, before.map(|(old, facts)| (&**old, &facts.said))),
            chats: At::default(),
            blobs: At::default(),
            named: At::default(),
        }
    }
}

pub(crate) type FactsMemo = zeron_client::session::Memo<SessionMessageEntry, Facts>;