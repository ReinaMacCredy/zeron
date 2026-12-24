//! The pages of an open chat: the newest start to load with it, before their rows are on screen, and one published
//! meanwhile as soon as it is.

use std::collections::HashSet;
use std::sync::Arc;

use zeron_doc::MessagePart;

use super::downloads::read_ahead;
use super::{Place, Remote};
use crate::client::{Client, ClientInner};
use crate::session::{SessionCore, SessionSnapshot};

const NEWEST: usize = 2;

pub(crate) fn follow_pages(client: &Arc<ClientInner>, core: &Arc<SessionCore>) {
    // The demo's first page fails on purpose, to be tried again by hand.
    if client.demo().is_some() {
        return;
    }
    let stop = client.cancel.child_token();
    let cache = &client.attachment_cache;
    if let Some(before) = cache.opened(&core.chat_id, stop.clone()) {
        before.cancel();
    }
    let (client, core) = (Arc::downgrade(client), Arc::downgrade(core));
    crate::runtime::shared().spawn(async move {
        let Some(mut snapshots) = core.upgrade().map(|core| core.subscribe()) else {
            return;
        };
        let mut last = Arc::new(SessionSnapshot::default());
        let mut asked = HashSet::new();
        loop {
            {
                let on_screen = core.upgrade().filter(|core| core.view_attached());
                let (Some(core), Some(inner)) = (on_screen, client.upgrade()) else {
                    return;
                };
                let now = snapshots.borrow_and_update().clone();
                for (device, path) in new_pages(&last, &now) {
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
                    crate::runtime::shared().spawn(async move { read_ahead(&client, &file).await });
                }
                last = now;
            }
            tokio::select! {
                _ = stop.cancelled() => return,
                changed = snapshots.changed() => if changed.is_err() { return },
            }
        }
    });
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
