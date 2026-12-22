//! What the app holds for a visual beside its script: what was typed, opened, answered and sent.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Map, Value, json};

/// What a message from a visual settles once the app has taken it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sent {
    Key(String),
    QuizAsked(String),
    QuizEssay(String),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Typed {
    pub text: String,
    /// The script's last value: only its own change comes in over what is typed.
    seen: String,
    /// Another for each text that isn't the person's typing, never one used before.
    pub revision: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct QuizState {
    pub at: usize,
    pub summary: bool,
    pub done: bool,
    pub asked: bool,
    pub sent: bool,
    pub chosen: BTreeMap<usize, BTreeSet<usize>>,
    pub checked: BTreeSet<usize>,
    pub hint: BTreeSet<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    Pick {
        question: usize,
        option: usize,
        multi: bool,
    },
    Check(usize),
    Hint(usize),
    Go(usize),
    Summary,
    Retry,
}

impl QuizState {
    pub fn step(&mut self, step: &Step) -> bool {
        match *step {
            Step::Pick {
                question,
                option,
                multi,
            } => {
                let picks = self.chosen.entry(question).or_default();
                if !multi {
                    picks.clear();
                }
                if !picks.remove(&option) {
                    picks.insert(option);
                }
                return false;
            }
            Step::Hint(question) => {
                if !self.hint.remove(&question) {
                    self.hint.insert(question);
                }
                return false;
            }
            Step::Check(question) => {
                self.checked.insert(question);
            }
            Step::Go(question) => (self.at, self.summary) = (question, false),
            Step::Summary => (self.summary, self.done) = (true, true),
            Step::Retry => *self = Self::default(),
        }
        true
    }

    /// As the desktop writes it: questions and options count from 1, checked answers only.
    fn json(&self) -> Value {
        let answers: Map<String, Value> = self
            .checked
            .iter()
            .map(|q| {
                let picks: Vec<usize> = self
                    .chosen
                    .get(q)
                    .into_iter()
                    .flatten()
                    .map(|o| o + 1)
                    .collect();
                ((q + 1).to_string(), json!(picks))
            })
            .collect();
        json!({
            "i": self.at + 1,
            "view": if self.summary { "sum" } else { "q" },
            "done": self.done,
            "asked": self.asked,
            "sent": self.sent,
            "answers": answers,
        })
    }

    fn from_json(value: &Value) -> Self {
        let index = |v: &Value| (v.as_f64()? as usize).checked_sub(1);
        let mut out = Self {
            at: index(&value["i"]).unwrap_or(0),
            summary: value["view"] == "sum",
            done: value["done"] == true,
            asked: value["asked"] == true,
            sent: value["sent"] == true,
            ..Self::default()
        };
        for (question, picks) in value["answers"].as_object().into_iter().flatten() {
            let Some(question) = question
                .parse::<usize>()
                .ok()
                .and_then(|q| q.checked_sub(1))
            else {
                continue;
            };
            let picks = picks
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(index)
                .collect();
            out.chosen.insert(question, picks);
            out.checked.insert(question);
        }
        out
    }
}

#[derive(Default)]
pub(crate) struct Held {
    pub can_send: bool,
    /// Whether the app opens a native menu over a select.
    pub menus: bool,
    folds: HashMap<String, (bool, bool)>,
    pub data: HashSet<String>,
    pub quizzes: HashMap<String, QuizState>,
    typed: HashMap<String, Typed>,
    revisions: u32,
    pub sent: BTreeSet<String>,
}

impl Held {
    /// All of it gone, as the script starts over.
    pub fn reset(&mut self) {
        *self = Self {
            can_send: self.can_send,
            menus: self.menus,
            revisions: self.revisions + 1,
            ..Self::default()
        };
    }

    pub fn restore(&mut self, app: &Map<String, Value>) {
        for (key, value) in app {
            if key == "sent" {
                self.sent = value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, sent)| **sent == true)
                    .map(|(key, _)| key.clone())
                    .collect();
            } else if key.starts_with("quiz:") {
                self.quizzes
                    .insert(key.clone(), QuizState::from_json(value));
            }
        }
    }

    pub fn app(&self) -> Map<String, Value> {
        let mut out: Map<String, Value> = self
            .quizzes
            .iter()
            .filter(|(_, quiz)| quiz.at > 0 || quiz.summary || !quiz.checked.is_empty())
            .map(|(key, quiz)| (key.clone(), quiz.json()))
            .collect();
        if !self.sent.is_empty() {
            out.insert(
                "sent".into(),
                self.sent
                    .iter()
                    .map(|key| (key.clone(), Value::Bool(true)))
                    .collect(),
            );
        }
        out
    }

    /// Whether a disclosure is open: the person's own choice until its script says another.
    pub fn open(&mut self, key: &str, says: bool) -> bool {
        let fold = self.folds.entry(key.to_owned()).or_insert((says, says));
        if fold.1 != says {
            *fold = (says, says);
        }
        fold.0
    }

    pub fn fold(&mut self, key: &str, open: bool) {
        if let Some(fold) = self.folds.get_mut(key) {
            fold.0 = open;
        }
    }

    pub fn typed(&mut self, key: &str, says: &str) -> &Typed {
        let revisions = &mut self.revisions;
        let typed = self.typed.entry(key.to_owned()).or_insert_with(|| Typed {
            text: says.to_owned(),
            seen: says.to_owned(),
            revision: *revisions,
        });
        if typed.seen != says {
            typed.seen = says.to_owned();
            if typed.text != says {
                typed.text = says.to_owned();
                *revisions += 1;
                typed.revision = *revisions;
            }
        }
        typed
    }

    pub fn type_in(&mut self, key: &str, text: String) {
        self.typed.entry(key.to_owned()).or_default().text = text;
    }

    pub fn text(&self, key: &str) -> &str {
        self.typed.get(key).map_or("", |typed| &typed.text)
    }

    pub fn settle(&mut self, sent: Sent) {
        match sent {
            Sent::Key(key) => {
                self.sent.insert(key);
            }
            Sent::QuizAsked(key) => self.quizzes.entry(key).or_default().asked = true,
            Sent::QuizEssay(key) => self.quizzes.entry(key).or_default().sent = true,
        }
    }
}
