//! The pages of an open chat: the newest start to load with it, before their rows are on screen, and one published
//! meanwhile as soon as it is.

use std::collections::HashSet;
use std::sync::Arc;

use futures::StreamExt;
use futures::stream::FuturesUnordered;
use tokio_util::sync::CancellationToken;
use zeron_doc::MessagePart;

use super::downloads::read_ahead;
use super::{Place, Remote};
use crate::client::{Client, ClientInner};
use crate::session::{SessionCore, SessionSnapshot};

const NEWEST: usize = 2;

/// Until the chat is left and the token cancelled.
pub(crate) fn follow_pages(
    client: &Arc<ClientInner>,
    core: &Arc<SessionCore>,
) -> Option<CancellationToken> {
    // The demo's first page fails on purpose, to be tried again by hand.
    if client.demo().is_some() {
        return None;
    }
    let left = client.cancel.child_token();
    let mut snapshots = core.subscribe();
    let (client, core) = (Arc::downgrade(client), Arc::downgrade(core));
    let follow = async move {
        let mut last = Arc::new(SessionSnapshot::default());
        let mut asked = HashSet::new();
        let mut loading = FuturesUnordered::new();
        loop {
            {
                let (Some(core), Some(inner)) = (core.upgrade(), client.upgrade()) else {
                    return;
                };
                let now = snapshots.borrow_and_update().clone();
                // A chat that is still arriving may hold only its oldest pages.
                let pages = now.hydrated.then(|| new_pages(&last, &now));
                for (device, path) in pages.into_iter().flatten() {
                    let mut device = Some(device.to_owned()).filter(|device| !device.is_empty());
                    if device.is_none() {
                        let chats = inner.workspace.snapshot();
                        device = chats
                            .session(&core.chat_id)
                            .map(|row| row.device_id.clone());
                    }
                    let Some(device) = device.filter(|_| asked.insert(path.to_owned())) else {
                        continue;
                    };
                    let place = Place::Whole(path.to_owned());
                    let file = Remote {
                        device,
                        place,
                        fit: None,
                    };
                    let client = Client {
                        inner: inner.clone(),
                    };
                    loading.push(async move { read_ahead(&client, &file).await });
                }
                if now.hydrated {
                    last = now;
                }
            }
            tokio::select! {
                changed = snapshots.changed() => if changed.is_err() { return },
                Some(()) = loading.next() => {}
            }
        }
    };
    crate::runtime::shared().spawn(left.clone().run_until_cancelled_owned(follow));
    Some(left)
}

/// The newest pages of the entries that are not as they were, each with the device it is on.
fn new_pages<'a>(
    before: &SessionSnapshot,
    now: &'a SessionSnapshot,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    let same = move |at: usize| {
        let before = before.entries.get(at);
        before.is_some_and(|before| Arc::ptr_eq(before, &now.entries[at]))
    };
    let new = (0..now.entries.len()).rev().filter(move |at| !same(*at));
    let pages = new.flat_map(move |at| {
        let entry = &now.entries[at];
        entry.parts().iter().rev().filter_map(move |part| match part {
            MessagePart::Tool {
                call,
                html_render: Some(page),
                ..
            } if call.is_html_render() && page.url.is_none() => {
                Some((entry.message.device_id.as_str(), page.path.as_str()))
            }
            _ => None,
        })
    });
    pages.take(NEWEST)
}
