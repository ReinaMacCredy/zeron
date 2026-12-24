//! Whether the text on screen is all the chat's host has said so far.

use std::sync::Arc;
use std::time::Duration;

use super::SessionCore;
use crate::live::room::Room;
use crate::{lock, now_ms};

/// An answer this quick never shows that it was waited for.
const OPENING_PATIENCE_MS: i64 = 300;
/// A re-ask on screen follows text that was current, and a socket is replaced within this.
const LOOKING_PATIENCE_MS: i64 = 3_000;
/// The relay never tells a viewer that the host has left, so a running turn silent this long is asked about.
const QUIET_MS: i64 = 10_000;

pub(super) struct Doubt {
    since_ms: i64,
    asked_ms: i64,
    patience_ms: i64,
    ticket: Option<u64>,
    took_ms: Option<i64>,
}

impl Doubt {
    fn new(now: i64, patience_ms: i64) -> Self {
        Self {
            since_ms: now,
            asked_ms: now,
            patience_ms,
            ticket: None,
            took_ms: None,
        }
    }

    fn open(&self, room: &Room) -> bool {
        self.ticket
            .is_some_and(|ticket| !room.host_answered(ticket))
    }

    pub(super) fn shows(&self, room: Option<&Room>, now: i64) -> bool {
        now - self.since_ms >= self.patience_ms && room.is_some_and(|room| self.open(room))
    }

    /// What arrives now was said before this look at the chat.
    pub(super) fn catches_up(&self, room: Option<&Room>, now: i64) -> bool {
        let opening = self.patience_ms == OPENING_PATIENCE_MS
            && room.is_some_and(|room| match self.ticket {
                Some(_) => self.open(room),
                None => !room.answered(),
            });
        opening || self.shows(room, now)
    }
}

impl SessionCore {
    /// Asks the host as if the chat had just been opened.
    pub(crate) fn doubt_the_text(self: &Arc<Self>) {
        let stop = self.tasks.child_token();
        if let Some(earlier) = lock(&self.freshness_watch).replace(stop.clone()) {
            earlier.cancel();
        }
        lock(&self.state).doubt = Some(Doubt::new(now_ms(), OPENING_PATIENCE_MS));
        if self.snapshot().behind {
            self.refresh();
        }
        let weak = Arc::downgrade(self);
        crate::runtime::shared().spawn(async move {
            loop {
                let wait = {
                    let Some(core) = weak.upgrade() else { return };
                    core.ask_when_in_doubt()
                };
                tokio::select! {
                    _ = stop.cancelled() => return,
                    _ = tokio::time::sleep(wait) => {}
                }
            }
        });
    }

    /// The question may have been given up while the host was away, and until it is answered the
    /// reply to a message sent now reads as old text.
    pub(super) fn ask_again(&self) {
        let ticket = lock(&self.state)
            .doubt
            .as_ref()
            .and_then(|doubt| doubt.ticket);
        if let (Some(ticket), Some(room)) = (ticket, self.room()) {
            room.ask_host_again(ticket);
        }
    }

    fn ask_when_in_doubt(&self) -> Duration {
        let room = self.room();
        let shown = self.snapshot();
        let now = now_ms();
        let (open, shows, catches_up) = {
            let mut st = lock(&self.state);
            let quiet_since = st.heard_ms;
            let (Some(doubt), Some(room)) = (&mut st.doubt, &room) else {
                return Duration::from_secs(1);
            };
            if let Some(ticket) = doubt.ticket.filter(|_| doubt.open(room)) {
                if shown.working && now - doubt.asked_ms >= QUIET_MS {
                    room.ask_host_again(ticket);
                    doubt.asked_ms = now;
                }
            } else {
                if doubt.ticket.is_some() {
                    doubt.took_ms.get_or_insert(now - doubt.since_ms);
                }
                if shown.working && now - quiet_since.max(doubt.asked_ms) >= QUIET_MS {
                    // A host that is slow each time must not make the notice come and go.
                    let slow = doubt.took_ms.unwrap_or(0).min(QUIET_MS);
                    *doubt = Doubt::new(now, LOOKING_PATIENCE_MS + slow);
                }
                if doubt.ticket.is_none() {
                    doubt.ticket = room.ask_host();
                    doubt.asked_ms = now;
                }
            }
            (
                doubt.open(room),
                doubt.shows(Some(room), now),
                doubt.catches_up(Some(room), now),
            )
        };
        if shown.behind != (shown.working && shows) || shown.catching_up != catches_up {
            self.refresh();
        }
        Duration::from_millis(if open { 100 } else { 1_000 })
    }
}
