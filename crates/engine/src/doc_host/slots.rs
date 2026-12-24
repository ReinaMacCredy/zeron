//! Which chats hold a socket when more of them want one than there are slots.
use std::cmp::Reverse;
use std::collections::HashMap;

use super::{SYNC_CATCH_UP_QUANTUM_MS, SYNC_QUANTUM_MS};

/// Slots the chats with one short thing to do may take from running ones, and
/// chats followed elsewhere leave to both.
const SHARED: usize = 4;
/// How long two chats that share a slot take turns on it: going faster costs a
/// reconnect each time and leaves them without a socket for just as long.
const SPELL_MS: i64 = 5_000;
/// What a new turn gives a short errand to finish before it takes a slot.
const NEARLY_DONE_MS: i64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// On the screen of another device, since when.
    Followed(i64),
    /// Its turn runs, or another device hosts it and it is open here.
    Live,
    /// Has something to send or to fetch, and is done once that is over.
    Errand,
    /// Nothing known to send or to fetch: has a slot only while nobody else wants it.
    Spare,
}

impl Claim {
    pub(super) fn keeps(self) -> bool {
        matches!(self, Claim::Followed(_) | Claim::Live)
    }
}

#[derive(Clone, Debug)]
pub(super) struct Holder {
    pub id: String,
    pub claim: Claim,
    pub caught_up: bool,
    /// What it took the slot for is over.
    pub settled: bool,
    pub writer: bool,
    pub focus: u64,
    pub started: i64,
    pub service_until: i64,
}

#[derive(Clone, Debug)]
pub(super) struct Waiter {
    pub id: String,
    pub claim: Claim,
    /// Of a visit this chat has had no socket for yet, else 0.
    pub focus: u64,
    /// Had a slot this turn and lost it.
    pub displaced: bool,
    pub started: i64,
    pub since: i64,
}

#[derive(Debug, Default)]
pub(super) struct Plan {
    /// Everyone who may have a slot now, in order, and whether it then keeps
    /// the slot for a whole turn.
    pub line: Vec<(String, bool)>,
    /// How many of them there is room for.
    pub admit: usize,
    pub stop: Vec<Holder>,
    /// Those the slots now closing are for.
    pub next: Vec<String>,
}

#[derive(Default)]
pub(super) struct Rotation {
    swapped_at: Option<i64>,
    /// Since when each short thing now being done runs: a chat may have held its
    /// slot for hours before the text it sends now.
    errands: HashMap<String, i64>,
}

fn rank(w: &Waiter) -> u8 {
    match w.claim {
        Claim::Followed(_) => 0,
        Claim::Spare => 5,
        _ if w.focus > 0 => 1,
        Claim::Live if !w.displaced => 2,
        Claim::Errand => 3,
        Claim::Live => 4,
    }
}

fn pick<K: Ord>(
    holders: &[Holder],
    may: impl Fn(&Holder) -> bool,
    key: impl Fn(&Holder) -> K,
) -> Option<usize> {
    (0..holders.len())
        .filter(|&ix| may(&holders[ix]))
        .min_by(|&a, &b| {
            (key(&holders[a]), &holders[a].id).cmp(&(key(&holders[b]), &holders[b].id))
        })
}

impl Rotation {
    pub(super) fn plan(
        &mut self,
        now: i64,
        cap: usize,
        closing: usize,
        batch: usize,
        mut holders: Vec<Holder>,
        mut waiters: Vec<Waiter>,
    ) -> Plan {
        let mut followed: Vec<_> = holders
            .iter_mut()
            .map(|h| &mut h.claim)
            .chain(waiters.iter_mut().map(|w| &mut w.claim))
            .filter(|claim| matches!(claim, Claim::Followed(_)))
            .collect();
        followed.sort_by_key(|claim| match claim {
            Claim::Followed(since) => Reverse(*since),
            _ => Reverse(0),
        });
        // Past this many, the ones opened longest ago only count as running.
        for claim in followed.into_iter().skip(cap.saturating_sub(SHARED)) {
            *claim = Claim::Live;
        }

        let errand = |h: &Holder| !h.claim.keeps() && !h.settled;
        self.errands = holders
            .iter()
            .filter(|h| errand(h))
            .map(|h| {
                (
                    h.id.clone(),
                    self.errands.get(&h.id).copied().unwrap_or(now),
                )
            })
            .collect();
        let errands = &self.errands;
        let runs_for = |h: &Holder| now - errands.get(&h.id).copied().unwrap_or(h.started);
        let had_turn = |h: &Holder| runs_for(h) >= SYNC_QUANTUM_MS;
        // One that runs long counts like a chat that keeps its slot, so the short ones go on.
        let long = holders.iter().filter(|h| errand(h) && had_turn(h)).count();
        let short = holders.iter().filter(|h| errand(h) && !had_turn(h)).count();
        let waiting = waiters.iter().filter(|w| w.claim.keeps()).count();
        let demand = long + waiting + holders.iter().filter(|h| h.claim.keeps()).count();
        let lanes = if demand >= cap { SHARED } else { cap - demand };
        let mut lanes = lanes.saturating_sub(short);

        waiters.sort_by(|a, b| {
            let key = |w: &Waiter| {
                let opened = match w.claim {
                    Claim::Followed(since) => since,
                    _ => 0,
                };
                (rank(w), Reverse(opened), Reverse(w.focus), w.started)
            };
            (key(a), &a.id).cmp(&(key(b), &b.id))
        });
        waiters.retain(|w| {
            if rank(w) != 3 {
                return true;
            }
            let room = lanes > 0;
            lanes = lanes.saturating_sub(1);
            room
        });

        let free = cap.saturating_sub(holders.len() + closing);
        let admit = free.min(batch).min(waiters.len());
        let coming = free - admit + closing;
        let mut plan = Plan {
            admit,
            line: waiters
                .iter()
                .map(|w| {
                    let turn = w.claim == Claim::Live && w.focus == 0 && demand > cap;
                    (w.id.clone(), turn)
                })
                .collect(),
            ..Plan::default()
        };

        let latest_focus = holders
            .iter()
            .map(|h| h.focus)
            .chain(waiters.iter().map(|w| w.focus))
            .max()
            .unwrap_or(0);
        // The one that has had its slot longest, if that is at least `turn`.
        let served = |holders: &[Holder], turn: i64| {
            pick(
                holders,
                |h| {
                    let turn = if h.caught_up {
                        turn
                    } else {
                        SYNC_CATCH_UP_QUANTUM_MS
                    };
                    h.claim == Claim::Live
                        && (h.focus == 0 || h.focus != latest_focus)
                        && now - h.started >= turn
                },
                |h| h.started,
            )
        };
        let running = holders.iter().filter(|h| h.claim == Claim::Live).count();
        let pace = (SYNC_QUANTUM_MS / running.max(1) as i64).max(SPELL_MS / waiting.max(1) as i64);
        let mut swapped_at = self.swapped_at.filter(|_| waiting > 0).unwrap_or(now);
        let mut rotate = |holders: &[Holder]| {
            let victim = (now - swapped_at >= pace)
                .then(|| served(holders, 0))
                .flatten()?;
            // What a pass came late by counts for the next swap.
            swapped_at = (swapped_at + pace).max(now - pace);
            Some(victim)
        };

        for (ix, w) in waiters.into_iter().skip(admit).enumerate() {
            if w.claim == Claim::Spare || plan.stop.len() >= batch {
                break;
            }
            if ix < coming {
                plan.next.push(w.id);
                continue;
            }
            let done = pick(
                &holders,
                |h| {
                    !h.claim.keeps()
                        && (h.settled
                            || h.claim == Claim::Spare
                            || runs_for(h) >= SYNC_CATCH_UP_QUANTUM_MS)
                },
                |h| (!h.settled, h.writer, h.focus, h.started),
            );
            let gives_way = |holders: &[Holder]| {
                (demand <= cap)
                    .then(|| pick(holders, |h| !h.claim.keeps(), |h| Reverse(h.started)))
                    .flatten()
            };
            let waited = now - w.since;
            let victim = done.or_else(|| match rank(&w) {
                0 => gives_way(&holders)
                    .or_else(|| pick(&holders, |h| h.claim == Claim::Live, |h| h.started)),
                1 => gives_way(&holders).or_else(|| {
                    pick(
                        &holders,
                        |h| h.claim == Claim::Live && h.service_until <= now && h.focus < w.focus,
                        |h| (h.writer, h.focus, h.started),
                    )
                }),
                2 if demand > cap => served(&holders, SPELL_MS),
                2 if waited < NEARLY_DONE_MS => None,
                2 => served(&holders, SYNC_QUANTUM_MS).or_else(|| gives_way(&holders)),
                3 if demand < cap => None,
                3 => served(&holders, SYNC_QUANTUM_MS)
                    .or_else(|| (demand > cap).then(|| rotate(&holders)).flatten())
                    .or_else(|| {
                        (long > SHARED)
                            .then(|| {
                                pick(
                                    &holders,
                                    |h| errand(h) && had_turn(h),
                                    |h| Reverse(runs_for(h)),
                                )
                            })
                            .flatten()
                    }),
                _ if demand <= cap && waited < SPELL_MS => None,
                _ => (waited >= SYNC_QUANTUM_MS)
                    .then(|| served(&holders, SYNC_QUANTUM_MS))
                    .flatten()
                    .or_else(|| rotate(&holders)),
            });
            if let Some(victim) = victim {
                plan.stop.push(holders.swap_remove(victim));
                plan.next.push(w.id);
            }
        }
        self.swapped_at = Some(swapped_at);
        plan
    }
}

/// Another profile of this process waits at the shared socket limit: who gives way.
pub(super) fn yields(now: i64, holders: &mut Vec<Holder>) -> Option<Holder> {
    let latest_focus = holders.iter().map(|h| h.focus).max().unwrap_or(0);
    let alone = holders.len() == 1;
    let victim = pick(
        holders,
        |h| {
            h.settled
                || (!matches!(h.claim, Claim::Followed(_))
                    && h.caught_up
                    && now - h.started >= SYNC_QUANTUM_MS
                    && h.service_until <= now
                    && (h.focus == 0 || h.focus != latest_focus || alone))
        },
        |h| (h.claim.keeps(), !h.settled, h.writer, h.focus, h.started),
    )?;
    Some(holders.swap_remove(victim))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: i64 = 100;
    const DIAL: i64 = 500;
    const CLOSE: i64 = 100;
    const WARM_UP: i64 = 60_000;

    #[derive(Clone)]
    struct Chat {
        id: String,
        /// What it asks for while it has no text to send.
        rests: Claim,
        text_since: Option<i64>,
        text_takes: i64,
        delivered: Vec<i64>,
        slot: bool,
        asks: bool,
        started: i64,
        since: i64,
        displaced: bool,
        service_until: i64,
        dials: usize,
        spell: i64,
        dark: i64,
        longest: i64,
    }

    impl Chat {
        fn up(&self, now: i64) -> bool {
            self.slot && now - self.started >= DIAL
        }

        fn claim(&self) -> Claim {
            match self.text_since {
                Some(_) if !self.rests.keeps() => Claim::Errand,
                _ => self.rests,
            }
        }
    }

    fn chats(prefix: &str, count: usize, rests: Claim) -> Vec<Chat> {
        (0..count)
            .map(|n| Chat {
                id: format!("{prefix}-{n:03}"),
                rests,
                text_since: None,
                text_takes: 1_500,
                delivered: Vec::new(),
                slot: false,
                asks: true,
                started: 0,
                since: 0,
                displaced: false,
                service_until: 0,
                dials: 0,
                spell: 0,
                dark: 0,
                longest: 0,
            })
            .collect()
    }

    fn chat<'a>(chats: &'a mut [Chat], id: &str) -> &'a mut Chat {
        chats.iter_mut().find(|chat| chat.id == id).unwrap()
    }

    fn worst_text(chats: &[Chat]) -> i64 {
        assert!(
            chats.iter().all(|c| c.text_since.is_none()),
            "text never sent"
        );
        chats
            .iter()
            .flat_map(|c| c.delivered.clone())
            .max()
            .unwrap()
    }

    /// Runs the rules on these chats for `until` ms; `event` changes them on the way.
    fn run(
        cap: usize,
        until: i64,
        mut chats: Vec<Chat>,
        mut event: impl FnMut(i64, &mut Vec<Chat>),
    ) -> Vec<Chat> {
        let mut rotation = Rotation::default();
        let mut closing: Vec<i64> = Vec::new();
        for now in (STEP..=until).step_by(STEP as usize) {
            event(now, &mut chats);
            closing.retain(|end| *end > now);
            let (mut holders, mut waiters) = (Vec::new(), Vec::new());
            for chat in &mut chats {
                let up = chat.up(now);
                if up
                    && let Some(since) = chat.text_since
                    && now - since.max(chat.started + DIAL) >= chat.text_takes
                {
                    chat.delivered.push(now - since);
                    chat.text_since = None;
                }
                chat.spell = if up { 0 } else { chat.spell + STEP };
                if now > WARM_UP {
                    chat.dark += if up { 0 } else { STEP };
                    chat.longest = chat.longest.max(chat.spell);
                }
                let claim = chat.claim();
                if chat.slot {
                    holders.push(Holder {
                        id: chat.id.clone(),
                        claim,
                        caught_up: up,
                        settled: up && claim == Claim::Spare,
                        writer: true,
                        focus: 0,
                        started: chat.started,
                        service_until: chat.service_until,
                    });
                } else if chat.asks || claim != Claim::Spare {
                    if chat.since == 0 {
                        chat.since = now;
                    }
                    waiters.push(Waiter {
                        id: chat.id.clone(),
                        claim,
                        focus: 0,
                        displaced: chat.displaced,
                        started: chat.started,
                        since: chat.since,
                    });
                }
            }
            assert!(holders.len() + closing.len() <= cap);
            let plan = rotation.plan(now, cap, closing.len(), 4, holders, waiters);
            for victim in plan.stop {
                let chat = chat(&mut chats, &victim.id);
                chat.slot = false;
                chat.asks = !victim.settled;
                chat.since = now;
                chat.displaced = victim.claim.keeps();
                closing.push(now + CLOSE);
            }
            for (id, whole_turn) in plan.line.into_iter().take(plan.admit) {
                let chat = chat(&mut chats, &id);
                chat.slot = true;
                chat.since = 0;
                chat.displaced = false;
                chat.started = now;
                chat.service_until = if whole_turn { now + SYNC_QUANTUM_MS } else { 0 };
                chat.dials += 1;
            }
        }
        chats
    }

    #[test]
    fn running_chats_share_the_slots_evenly_at_every_count() {
        for cap in [28, 96] {
            for running in [1, cap - 1, cap, cap + 1, cap + 2, cap + 9, cap * 3 / 2] {
                let after = run(cap, 180_000, chats("run", running, Claim::Live), |_, _| {});
                let over = running.saturating_sub(cap);
                let floor = 100.0 * over as f64 / running as f64;
                let dark: i64 = after.iter().map(|c| c.dark).sum();
                let share = 100.0 * dark as f64 / (running as i64 * (180_000 - WARM_UP)) as f64;
                let longest = after.iter().map(|c| c.longest).max().unwrap();
                eprintln!(
                    "{running} running in {cap}: without a slot {share:.1} % of the time (at best {floor:.1} %), at most {longest} ms at a stretch"
                );
                assert!(share <= floor + 3.0);
                let turn = SYNC_QUANTUM_MS * over as i64 / cap as i64;
                assert!(
                    longest
                        <= if over == 0 {
                            0
                        } else {
                            turn.max(SPELL_MS) + 3_000
                        }
                );
            }
        }
    }

    #[test]
    fn a_followed_chat_keeps_its_slot_and_idle_chats_still_send() {
        let mut all = chats("run", 34, Claim::Live);
        all.extend(chats("followed", 3, Claim::Followed(1)));
        all.extend(chats("idle", 10, Claim::Spare));
        let after = run(28, 300_000, all, |now, chats| {
            for (n, idle) in chats[37..].iter_mut().enumerate() {
                if now % 40_000 == 4_000 * n as i64 && now < 280_000 {
                    idle.text_since.get_or_insert(now);
                }
            }
        });
        assert!(after[34..37].iter().all(|c| c.dark == 0 && c.dials == 1));
        let dark: i64 = after[..34].iter().map(|c| c.dark).sum();
        let share = 100 * dark / (34 * (300_000 - WARM_UP));
        let longest = after[..34].iter().map(|c| c.longest).max().unwrap();
        let text = worst_text(&after[37..]);
        eprintln!(
            "3 followed, 34 running, 10 idle with a text every 40 s: the running ones without a slot {share} %, at most {longest} ms; a text waits at most {text} ms"
        );
        assert!(share <= 32 && longest <= 15_000 && text <= 10_000);

        // Chats another device shows never fill the last slots.
        let mut all = chats("run", 6, Claim::Live);
        for n in 0..30 {
            all.extend(chats(
                &format!("followed-{n:02}"),
                1,
                Claim::Followed(1 + n),
            ));
        }
        let after = run(28, 180_000, all, |_, _| {});
        assert!(after[12..].iter().all(|c| c.dark == 0));
        assert!(after[..12].iter().all(|c| c.dials > 1));
    }

    #[test]
    fn a_burst_of_texts_costs_running_chats_little_at_every_count() {
        for (running, wait) in [
            (20, 8_000),
            (27, 25_000),
            (28, 8_000),
            (29, 8_000),
            (37, 9_000),
        ] {
            let mut all = chats("run", running, Claim::Live);
            all.extend(chats("idle", 10, Claim::Spare));
            let after = run(28, 150_000, all, |now, chats| {
                if now == 100_000 {
                    chats[running..]
                        .iter_mut()
                        .for_each(|c| c.text_since = Some(now));
                }
            });
            let text = worst_text(&after[running..]);
            let longest = after[..running].iter().map(|c| c.longest).max().unwrap();
            eprintln!(
                "{running} running, 10 idle chats write at once: the last text waits {text} ms, a running chat at most {longest} ms"
            );
            assert!(text <= wait);
            assert!(longest <= if running < 28 { 0 } else { 16_000 });
        }
    }

    #[test]
    fn a_new_turn_waits_for_nobody_and_a_long_catch_up_is_not_cut() {
        for running in [27, 28, 37] {
            let mut all = chats("run", running, Claim::Live);
            all.extend(chats("away", 1, Claim::Spare));
            all.extend(chats("late", 1, Claim::Spare));
            let mut seen = None;
            let after = run(28, 200_000, all, |now, chats| {
                if now == 100_000 {
                    let away = chat(chats, "away-000");
                    away.text_since = Some(now);
                    away.text_takes = 40_000;
                }
                if now == 110_000 {
                    chat(chats, "late-000").rests = Claim::Live;
                }
                if now > 110_000 && seen.is_none() && chat(chats, "late-000").up(now) {
                    seen = Some(now - 110_000);
                }
            });
            eprintln!(
                "{running} running: a new turn has its socket after {seen:?} ms, a 40 s catch-up took {:?} ms and {} dials",
                after[running].delivered, after[running].dials
            );
            assert!(seen.unwrap() <= 2_000);
            assert!(after[running].dials <= 1 && after[running].delivered[0] <= 50_000);
        }
    }
}
