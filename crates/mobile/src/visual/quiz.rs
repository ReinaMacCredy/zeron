//! `ui.quiz`, graded on the phone with no turn of the agent's, as the desktop's (apps/zgx/ui/ds/quiz.luau).

use std::collections::BTreeSet;

use zeron_visual::{Align, Quiz, QuizKind, QuizQuestion, TextSize, Weight};

use super::glyph::Glyph;
use super::held::{QuizState, Sent, Step};
use super::layout::metrics::*;
use super::layout::{Action, Field, Layouter};
use super::{ControlKind, Rgba};

const TOUCH: f32 = 44.0;
/// An option's wash hangs past its words, into the frame's room.
const HANG: f32 = 8.0;

fn right(question: &QuizQuestion, picks: &BTreeSet<usize>) -> bool {
    question
        .options
        .iter()
        .enumerate()
        .all(|(ix, o)| picks.contains(&ix) == o.correct)
}

enum Inside {
    Nothing,
    Letter(usize, Rgba),
    Glyph(Glyph, Rgba),
}

struct Look {
    fill: Option<Rgba>,
    ring: Option<Rgba>,
    inside: Inside,
}

struct FootButton<'a> {
    key: String,
    label: &'a str,
    enabled: bool,
    action: Action,
}

impl Layouter<'_, '_> {
    pub(super) fn quiz(&mut self, quiz: &Quiz, key: &str, x: f32, y: f32, width: f32) -> f32 {
        let state = self.held.quizzes.entry(key.to_owned()).or_default().clone();
        let grades: Vec<Option<bool>> = quiz
            .questions
            .iter()
            .enumerate()
            .map(|(ix, q)| {
                let none = BTreeSet::new();
                state
                    .checked
                    .contains(&ix)
                    .then(|| right(q, state.chosen.get(&ix).unwrap_or(&none)))
            })
            .collect();
        if state.summary {
            self.quiz_summary(quiz, key, &state, &grades, x, y, width)
        } else {
            let at = state.at.min(grades.len().saturating_sub(1));
            self.quiz_question(&quiz.questions[at], at, key, &state, &grades, x, y, width)
        }
    }

    /// Where the quiz stands: its words, then a bar for each question. Beside them if `room` allows, else under.
    #[allow(clippy::too_many_arguments)]
    fn quiz_head(
        &mut self,
        words: &str,
        at: Option<usize>,
        grades: &[Option<bool>],
        x: f32,
        y: f32,
        room: f32,
        width: f32,
    ) -> f32 {
        let para = self.plain(words, TextSize::Sm, Weight::Regular, self.palette.muted);
        let top = y + (QUIET_H - para.lh) / 2.0;
        self.out
            .paint
            .para(self.ctx, &para, x, top, room, Align::Start, true);
        let n = grades.len() as f32;
        let beside = room - para.natural() - 10.0;
        let (mut left, bar_y, span, h) = if beside / n >= 11.0 {
            (
                x + para.natural() + 10.0,
                y + QUIET_H / 2.0 - 2.0,
                beside,
                QUIET_H,
            )
        } else {
            (x, y + QUIET_H, width, QUIET_H + 4.0)
        };
        let bar = (span / n - 3.0).clamp(1.0, 18.0);
        for (ix, grade) in grades.iter().enumerate() {
            let color = match grade {
                Some(true) => self.palette.success,
                Some(false) => self.palette.danger,
                None if at == Some(ix) => self.palette.text,
                None => self.palette.border_strong,
            };
            self.out.paint.rect(left, bar_y, bar, 4.0, 2.0, color);
            left += bar + 3.0;
        }
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn quiz_question(
        &mut self,
        q: &QuizQuestion,
        at: usize,
        key: &str,
        state: &QuizState,
        grades: &[Option<bool>],
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let count = grades.len();
        let grade = grades[at];
        let hint = q.hint.as_deref().filter(|h| !h.is_empty());
        let step = |step| Action::Quiz(key.to_owned(), step);
        // Each button's room is its touch: side by side they don't share any.
        let hint_w = hint.map_or(0.0, |_| self.quiet_width("Hint", true));
        let edge = x + width + QUIET_PAD;
        let mut left = edge - hint_w - TOUCH * 2.0;
        let head_room = left - x;
        let words = format!("Question {}/{count}", at + 1);
        let mut top = y + self.quiz_head(&words, Some(at), grades, x, y, head_room, width) + 8.0;
        let ends = [
            (
                Glyph::Left,
                "Previous question",
                at > 0,
                at.saturating_sub(1),
            ),
            (Glyph::Right, "Next question", at + 1 < count, at + 1),
        ];
        for (glyph, label, enabled, to) in ends {
            let rect = [left, y, TOUCH, QUIET_H];
            self.icon_button(
                &format!("{key}#{label}"),
                label,
                glyph,
                rect,
                enabled,
                step(Step::Go(to)),
            );
            left += TOUCH;
        }
        if hint.is_some() {
            if state.hint.contains(&at) {
                let wash = self.palette.wash;
                self.out
                    .paint
                    .rect(left, y + 2.0, hint_w, QUIET_H - 4.0, 7.0, wash);
            }
            let at_hint = [left, y];
            self.quiet(
                &format!("{key}#hint"),
                "Hint",
                Some(Glyph::Bulb),
                at_hint,
                QUIET_H,
                true,
                step(Step::Hint(at)),
            );
        }
        let ink = self.palette.text;
        let asked = self.plain(&q.question, TextSize::Body, Weight::Semibold, ink);
        top += self
            .out
            .paint
            .para(self.ctx, &asked, x, top, width, Align::Start, false);
        if let Some(hint) = hint.filter(|_| state.hint.contains(&at)) {
            top += 2.0;
            top += self.caption(hint, x, top, width) + 4.0;
        }
        top += 4.0;
        let none = BTreeSet::new();
        let picks = state.chosen.get(&at).unwrap_or(&none);
        for (ix, option) in q.options.iter().enumerate() {
            let chosen = picks.contains(&ix);
            let pick = step(Step::Pick {
                question: at,
                option: ix,
                multi: q.kind == QuizKind::Multi,
            });
            top += 2.0
                + self.quiz_option(
                    q.kind,
                    option,
                    ix,
                    chosen,
                    grade.is_some(),
                    &format!("{key}#{at}.{ix}"),
                    pick,
                    x,
                    top,
                    width,
                );
        }
        top += 8.0;

        let multi = q.kind == QuizKind::Multi;
        let (said, color) = match grade {
            None if multi => ("Choose every correct answer.", self.palette.muted),
            None => ("Choose one answer.", self.palette.muted),
            Some(true) => ("Correct", self.palette.success),
            Some(false) if multi => ("Not all of them: see the marks above", self.palette.danger),
            Some(false) => ("Not quite", self.palette.danger),
        };
        let open = grades.iter().position(Option::is_none);
        let button = if grade.is_none() {
            FootButton {
                key: format!("{key}#check"),
                label: "Check",
                enabled: !picks.is_empty(),
                action: step(Step::Check(at)),
            }
        } else {
            let (label, to) = match open {
                _ if state.done => ("Back to results", Step::Summary),
                None => ("See results", Step::Summary),
                Some(open) if at + 1 >= count => ("To the unanswered question", Step::Go(open)),
                Some(_) => ("Next", Step::Go(at + 1)),
            };
            FootButton {
                key: format!("{key}#go"),
                label,
                enabled: true,
                action: step(to),
            }
        };
        top += self.quiz_foot(said, color, button, x, top, width);
        top - y
    }

    /// The grade's words beside its button, or over it when both don't fit a line.
    fn quiz_foot(
        &mut self,
        words: &str,
        color: Rgba,
        button: FootButton,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let para = self.plain(words, TextSize::Sm, Weight::Regular, color);
        let button_w = self.button_width(button.label).min(width);
        let at = x + width - button_w;
        if para.natural() + 12.0 + button_w <= width {
            let h = self.button_height();
            let top = y + (h - para.lh) / 2.0;
            self.out
                .paint
                .para(self.ctx, &para, x, top, width, Align::Start, false);
            self.button(
                &button.key,
                button.label,
                true,
                button.enabled,
                button.action,
                [at, y, button_w],
            );
            return h;
        }
        let text_h = self
            .out
            .paint
            .para(self.ctx, &para, x, y, width, Align::Start, false)
            + 8.0;
        text_h
            + self.button(
                &button.key,
                button.label,
                true,
                button.enabled,
                button.action,
                [at, y + text_h, button_w],
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn quiz_option(
        &mut self,
        kind: QuizKind,
        option: &zeron_visual::QuizOption,
        ix: usize,
        chosen: bool,
        checked: bool,
        key: &str,
        pick: Action,
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let p = *self.palette;
        let mark = self.ctx.typo.px(20.0).max(20.0);
        let text_x = x + mark + 10.0;
        let room = (width - mark - 10.0).max(1.0);
        let shown = if checked && !chosen && !option.correct {
            0.5
        } else {
            1.0
        };
        let words = self.plain(
            &option.text,
            TextSize::Body,
            Weight::Regular,
            p.text.alpha(shown),
        );
        let pad = ((TOUCH - words.lh) / 2.0).max(8.0);
        if chosen && !checked {
            let lines = words.p.lines(room).len().max(1) as f32;
            let h = (lines * words.lh + pad * 2.0).max(TOUCH);
            self.out
                .paint
                .rect(x - HANG, y, width + HANG * 2.0, h, 10.0, p.wash);
        }
        let mut text_h =
            self.out
                .paint
                .para(self.ctx, &words, text_x, y + pad, room, Align::Start, false);
        let why = option
            .why
            .as_deref()
            .filter(|w| !w.is_empty() && checked && (chosen || option.correct));
        if let Some(why) = why {
            text_h += 2.0;
            text_h += self.caption(why, text_x, y + pad + text_h, room);
        }
        let h = (text_h + pad * 2.0).max(TOUCH);
        let faint = p.border_strong.alpha(shown);
        let letter = |ink: Rgba| {
            if kind == QuizKind::Single {
                Inside::Letter(ix, ink)
            } else {
                Inside::Nothing
            }
        };
        let on_grade = if p.dark {
            super::palette::hex(0x17171A)
        } else {
            p.on_accent
        };
        let multi = kind == QuizKind::Multi;
        let look = if !checked && chosen {
            Look {
                fill: Some(p.accent),
                ring: None,
                inside: if multi {
                    Inside::Glyph(Glyph::Check, p.on_accent)
                } else {
                    letter(p.on_accent)
                },
            }
        } else if checked && option.correct && (chosen || !multi) {
            Look {
                fill: Some(p.success),
                ring: None,
                inside: Inside::Glyph(Glyph::Check, on_grade),
            }
        } else if checked && option.correct {
            Look {
                fill: None,
                ring: Some(p.success),
                inside: Inside::Glyph(Glyph::Check, p.success),
            }
        } else if checked && chosen {
            Look {
                fill: Some(p.danger),
                ring: None,
                inside: Inside::Glyph(Glyph::Cross, on_grade),
            }
        } else {
            Look {
                fill: None,
                ring: Some(faint),
                inside: letter(p.muted.alpha(shown)),
            }
        };
        self.quiz_mark(&look, multi, x, y + pad + (words.lh - mark) / 2.0, mark);
        let said = match (checked, option.correct, chosen) {
            (true, true, _) => format!("{}, correct", option.text),
            (true, false, true) => format!("{}, wrong", option.text),
            _ => option.text.clone(),
        };
        let said = why.map_or(said.clone(), |why| format!("{said}. {why}"));
        let rect = [x - HANG, y, width + HANG * 2.0, h];
        self.control_when(
            !checked,
            key,
            ControlKind::Choice { chosen },
            &said,
            rect,
            pick,
        );
        h
    }

    fn quiz_mark(&mut self, look: &Look, square: bool, x: f32, y: f32, side: f32) {
        let radius = if square { 6.0 } else { side / 2.0 };
        if let Some(fill) = look.fill {
            self.out.paint.rect(x, y, side, side, radius, fill);
        }
        if let Some(ring) = look.ring {
            self.out.paint.outline(
                [x + 0.5, y + 0.5, side - 1.0, side - 1.0],
                radius - 0.5,
                1.0,
                ring,
            );
        }
        let center = [x + side / 2.0, y + side / 2.0];
        match look.inside {
            Inside::Nothing => {}
            Inside::Glyph(glyph, ink) => self.out.paint.glyph(glyph, center, side * 0.62, ink),
            Inside::Letter(ix, ink) => {
                let letter = char::from(b'A' + ix as u8).to_string();
                let para = self.plain(&letter, TextSize::Xs, Weight::Semibold, ink);
                self.out.paint.para(
                    self.ctx,
                    &para,
                    x,
                    center[1] - para.lh / 2.0,
                    side,
                    Align::Center,
                    false,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn quiz_summary(
        &mut self,
        quiz: &Quiz,
        key: &str,
        state: &QuizState,
        grades: &[Option<bool>],
        x: f32,
        y: f32,
        width: f32,
    ) -> f32 {
        let p = *self.palette;
        let count = grades.len();
        let mut top = y + self.quiz_head("Results", None, grades, x, y, width, width) + 8.0;
        let score = grades.iter().filter(|g| **g == Some(true)).count();
        let percent = (score as f32 / count.max(1) as f32 * 100.0).round();
        let col = ((width - 36.0) / 2.0).min(110.0);
        let left = self.stat(
            &format!("{score}/{count}"),
            "correct",
            None,
            None,
            x,
            top,
            col,
        );
        let right_x = x + col + 36.0;
        let right = self.stat(
            &format!("{percent}%"),
            "score",
            None,
            None,
            right_x,
            top,
            col,
        );
        top += left.max(right) + 8.0;

        let mark = self.ctx.typo.px(20.0).max(20.0);
        let (text_x, room) = (x + mark + 10.0, (width - mark - 10.0).max(1.0));
        let on_grade = if p.dark {
            super::palette::hex(0x17171A)
        } else {
            p.on_accent
        };
        for (ix, q) in quiz.questions.iter().enumerate() {
            let ok = grades[ix] == Some(true);
            let title = format!("{}. {}", ix + 1, q.question);
            let words = self.plain(&title, TextSize::Body, Weight::Regular, p.text);
            let mut h = 6.0
                + self.out.paint.para(
                    self.ctx,
                    &words,
                    text_x,
                    top + 6.0,
                    room,
                    Align::Start,
                    false,
                );
            let picks: Vec<&str> = state
                .chosen
                .get(&ix)
                .into_iter()
                .flatten()
                .filter_map(|o| q.options.get(*o))
                .map(|o| o.text.as_str())
                .collect();
            let chose = format!("You chose: {}", picks.join(", "));
            h += self.caption(&chose, text_x, top + h, room) + 6.0;
            let look = Look {
                fill: Some(if ok { p.success } else { p.danger }),
                ring: None,
                inside: Inside::Glyph(if ok { Glyph::Check } else { Glyph::Cross }, on_grade),
            };
            self.quiz_mark(&look, false, x, top + 6.0 + (words.lh - mark) / 2.0, mark);
            let h = h.max(TOUCH);
            let grade = if ok { "correct" } else { "wrong" };
            let said = format!("{title}, {grade}. {chose}");
            let open = Action::Quiz(key.to_owned(), Step::Go(ix));
            self.control(
                &format!("{key}#review{ix}"),
                ControlKind::Tap,
                &said,
                [x - HANG, top, width + HANG * 2.0, h],
                open,
            );
            top += h + 2.0;
        }
        top += 8.0;

        let missed: Vec<String> = (0..count)
            .filter(|ix| grades[*ix] != Some(true))
            .map(|ix| (ix + 1).to_string())
            .collect();
        let missed = missed.join(", ");
        let (label, text) = if state.asked {
            ("Sent to the agent".to_owned(), String::new())
        } else if missed.is_empty() {
            (
                "5 harder questions".to_owned(),
                "Give me 5 harder questions on this.".to_owned(),
            )
        } else {
            (
                format!("Explain questions {missed}"),
                format!("Explain the quiz questions I got wrong: {missed}."),
            )
        };
        let ask = Action::Send {
            text,
            on_click: None,
            sent: Sent::QuizAsked(key.to_owned()),
        };
        let can_ask = !state.asked && self.held.can_send;
        let (again_w, ask_w) = (
            self.button_width("Try again"),
            self.button_width(&label).min(width),
        );
        let again = Action::Quiz(key.to_owned(), Step::Retry);
        let again_h = self.button(
            &format!("{key}#retry"),
            "Try again",
            false,
            true,
            again,
            [x, top, again_w],
        );
        if again_w + 8.0 + ask_w > width {
            top += again_h + 12.0;
        }
        top += self.button(
            &format!("{key}#ask"),
            &label,
            true,
            can_ask,
            ask,
            [x + width - ask_w, top, ask_w],
        );

        if let Some(open) = &quiz.open {
            top += 14.0;
            self.out.paint.rect(x, top, width, 1.0, 0.0, p.border);
            top += 13.0;
            let question = self.plain(&open.question, TextSize::Sm, Weight::Regular, p.text);
            top += self
                .out
                .paint
                .para(self.ctx, &question, x, top, width, Align::Start, false)
                + 6.0;
            let field = Field {
                key: format!("{key}:essay"),
                on_change: None,
                on_submit: None,
                send: Some((
                    format!("{}\n\n", open.question),
                    Sent::QuizEssay(key.to_owned()),
                )),
            };
            let placeholder = open.placeholder.as_deref().unwrap_or_default();
            let button = if state.sent {
                "Sent"
            } else {
                "Send to the agent"
            };
            let named = ("", placeholder, "Your answer");
            top += self.field(
                &format!("{key}#essay"),
                field,
                named,
                Some(button),
                !state.sent,
                x,
                top,
                width,
            );
        }
        top - y
    }
}
