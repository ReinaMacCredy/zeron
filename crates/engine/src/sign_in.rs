//! Signing in to a site in the browser tab. The person types on a card in the desktop app and the app fills the
//! page. What they typed never reaches the engine: it raises the card from what the page itself offers, orders the
//! fill and learns only how it went.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use zeron_proto::computer::{ZeronBrowserGrant, loopback_origin, web_origin};
use zeron_proto::view::{SecretStatus, secret_status};
use zeron_proto::{SignIn, SignInField, UserInputKind, UserInputQuestion};

use crate::computer::approval_gate::COMPUTER_APPROVAL_TIMEOUT;
use crate::computer::tools::ToolArgs;
use crate::computer::tools::native_browser::{PaneReply, PaneTransport, SignInCards};
use crate::control::ControlSessions;
use crate::sessions::{SECRET_QUESTION_ID, SessionsEngine};

/// The sign-in a page offers. Its id lives in that one document, so the page answers to it only while it is the
/// same page with the same fields.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Offer {
    pub id: String,
    #[serde(flatten)]
    pub sign_in: SignIn,
}

/// How the app's fill went. `Unknown`: the app never said, so it may have happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filled {
    Filled,
    Moved,
    Gone,
    Scripted,
    Rejected,
    Elsewhere,
    #[serde(other)]
    Unknown,
}

impl Filled {
    pub fn word(self) -> &'static str {
        match self {
            Self::Filled => "filled",
            Self::Moved => "moved",
            Self::Gone => "gone",
            Self::Scripted => "scripted",
            Self::Rejected => "rejected",
            Self::Elsewhere => "elsewhere",
            Self::Unknown => "unknown",
        }
    }
}

/// The field the agent pointed at, reached through the desktop app.
#[async_trait]
pub trait SignInPage: Send + Sync {
    /// The page's own answer: `{"offer": …}` or `{"refused": word}`.
    async fn offer(&self) -> Result<Value, String>;
    /// The app writes what the person typed on the card `request_id`.
    async fn fill(&self, request_id: &str, offer: &Offer) -> Filled;
}

pub struct Asker<'a> {
    pub sessions: &'a SessionsEngine,
    pub control: &'a ControlSessions,
    pub chat: &'a str,
    pub turn: &'a str,
    pub run_secret: &'a str,
    pub signal: &'a CancellationToken,
    pub wait: Duration,
}

impl Asker<'_> {
    fn turn_live(&self) -> bool {
        self.sessions
            .computer_run(self.chat, self.run_secret)
            .is_some_and(|run| run.turn_id.as_deref() == Some(self.turn))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerSignInParams {
    pub chat_id: String,
    pub request_id: String,
    /// The person signs in on the page itself. Absent: they typed on the card and the app holds it.
    #[serde(default)]
    pub on_page: bool,
}

struct Answer {
    on_page: bool,
    told: oneshot::Sender<&'static str>,
}

struct Open {
    chat: String,
    answers: mpsc::UnboundedSender<Answer>,
}

#[derive(Default)]
pub struct SignIns {
    open: Mutex<HashMap<String, Open>>,
    /// The sites a chat's person declined, for that turn alone.
    declined: Mutex<HashMap<String, (String, BTreeSet<String>)>>,
}

/// A card on screen. However the call ends, it closes with it.
struct Card<'a> {
    cards: &'a SignIns,
    asker: &'a Asker<'a>,
    request_id: String,
}

impl Drop for Card<'_> {
    fn drop(&mut self) {
        let Asker {
            sessions,
            control,
            chat,
            ..
        } = self.asker;
        self.cards.open().remove(&self.request_id);
        sessions.settle_input(chat, &self.request_id);
        control.answered(chat, &self.request_id);
    }
}

impl SignIns {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn was_declined(&self, asker: &Asker<'_>, origin: &str) -> bool {
        self.declined
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(asker.chat)
            .is_some_and(|(turn, origins)| turn == asker.turn && origins.contains(origin))
    }

    fn decline(&self, asker: &Asker<'_>, origin: &str) {
        let mut declined = self.declined.lock().unwrap_or_else(PoisonError::into_inner);
        let (turn, origins) = declined.entry(asker.chat.to_owned()).or_default();
        if turn.as_str() != asker.turn {
            *turn = asker.turn.to_owned();
            origins.clear();
        }
        origins.insert(origin.to_owned());
    }

    /// Raises the card for the page's sign-in and answers the agent once it settles, always in fixed words.
    pub async fn ask(&self, asker: &Asker<'_>, page: &dyn SignInPage) -> Result<Value, String> {
        let offer = offered(page.offer().await?)?;
        let origin = offer.sign_in.origin.as_str();
        let declined = || {
            format!(
                "The person did not sign in on {origin}; nothing was filled in. Do not ask again in this turn: go on without it, or ask them in the chat."
            )
        };
        if self.was_declined(asker, origin) {
            return Err(declined());
        }
        if !asker.turn_live() {
            return Err("The turn that asked has already ended.".into());
        }
        let (tx, mut answers) = mpsc::unbounded_channel();
        let card = Card {
            cards: self,
            asker,
            request_id: crate::new_id(),
        };
        self.open().insert(
            card.request_id.clone(),
            Open {
                chat: asker.chat.to_owned(),
                answers: tx,
            },
        );
        let mut settled = asker.sessions.raise_input(
            asker.chat,
            &card.request_id,
            vec![question(&offer.sign_in)],
        )?;
        asker
            .control
            .set_asking(asker.chat, asker.turn, Some(&card.request_id));
        let take = || {
            asker
                .sessions
                .take_secret_input(asker.chat, &card.request_id)
        };
        let deadline = tokio::time::sleep(asker.wait);
        tokio::pin!(deadline);
        loop {
            let answer = tokio::select! {
                answers = &mut settled => {
                    if secret_status(true, answers.ok().as_deref()) == SecretStatus::Declined {
                        self.decline(asker, origin);
                        return Err(declined());
                    }
                    return Err(CANCELLED.into());
                }
                () = asker.signal.cancelled() => return Err(CANCELLED.into()),
                () = &mut deadline => {
                    take()?.finish(SecretStatus::TIMED_OUT);
                    return Err(format!(
                        "Nobody answered the sign-in card for {origin}; nothing was filled in. This is not a refusal: ask the person in the chat before trying again."
                    ));
                }
                Some(answer) = answers.recv() => answer,
            };
            let held = take()?;
            if answer.on_page {
                held.finish(SecretStatus::DECLINED);
                let _ = answer.told.send("on_page");
                return Ok(json!({
                    "status": "on_page",
                    "origin": origin,
                    "note": "The person signs in on the page themselves. Your next step waits until they give the tab back.",
                }));
            }
            let filled = tokio::select! {
                filled = page.fill(&card.request_id, &offer) => filled,
                () = asker.signal.cancelled() => Filled::Unknown,
            };
            if matches!(filled, Filled::Rejected | Filled::Elsewhere) && asker.turn_live() {
                drop(held);
                let _ = answer.told.send(filled.word());
                continue;
            }
            held.finish(if filled == Filled::Filled {
                SecretStatus::SAVED
            } else {
                SecretStatus::CANCELLED
            });
            let _ = answer.told.send(filled.word());
            return match filled {
                Filled::Filled => Ok(json!({
                    "status": filled.word(),
                    "origin": origin,
                    "fields": offer.sign_in.fields,
                    "note": "What the person typed stays hidden from you. Press the form's own button to go on.",
                })),
                Filled::Scripted => Err(SCRIPTED.into()),
                Filled::Moved | Filled::Gone => Err(
                    "The page changed while the card was open, so the sign-in was not filled in. Read state before asking again.".into(),
                ),
                Filled::Rejected | Filled::Elsewhere => Err(CANCELLED.into()),
                Filled::Unknown => Err(
                    "The browser did not say whether the sign-in was filled in. Read state before going on.".into(),
                ),
            };
        }
    }

    /// The person's answer from the card, as the word for how it went.
    pub async fn answer(&self, p: AnswerSignInParams) -> Result<&'static str, String> {
        const OVER: &str = "This sign-in is no longer waiting.";
        let answers = self
            .open()
            .get(&p.request_id)
            .filter(|open| open.chat == p.chat_id)
            .map(|open| open.answers.clone())
            .ok_or(OVER)?;
        let (told, outcome) = oneshot::channel();
        answers
            .send(Answer {
                on_page: p.on_page,
                told,
            })
            .map_err(|_| OVER)?;
        outcome.await.map_err(|_| OVER.to_owned())
    }
}

/// The browser tool's way to the card, for the call of one live turn.
pub struct PaneCards<'a> {
    pub cards: &'a SignIns,
    pub sessions: &'a SessionsEngine,
    pub control: &'a ControlSessions,
    pub chat: &'a str,
    pub turn: &'a str,
    pub run_secret: &'a str,
}

struct PanePage<'a> {
    pane: &'a dyn PaneTransport,
    chat: &'a str,
    turn: &'a str,
    args: ToolArgs,
    grant: ZeronBrowserGrant,
    signal: &'a CancellationToken,
}

#[async_trait]
impl SignInPage for PanePage<'_> {
    async fn offer(&self) -> Result<Value, String> {
        let mut args = self.args.clone();
        args.insert("action".into(), json!("sign_in_offer"));
        let (grant, signal) = (self.grant.clone(), self.signal.clone());
        let PaneReply { result, .. } = self
            .pane
            .call(self.chat, Some(self.turn), args, grant, signal)
            .await
            .map_err(|error| error.to_string())?;
        let said = result.structured_content.unwrap_or_default();
        if let Some(error) = said.get("error").and_then(Value::as_str) {
            return Err(error.to_owned());
        }
        // The app refuses in plain words, with no page in them, what it never sent to the page.
        if result.is_error == Some(true) {
            let words = result
                .content
                .into_iter()
                .flatten()
                .find_map(|part| part.text);
            return Err(words.unwrap_or_else(|| "The browser gave no readable result.".into()));
        }
        Ok(Value::Object(said))
    }

    async fn fill(&self, request_id: &str, offer: &Offer) -> Filled {
        let mut args = self.args.clone();
        args.insert("request".into(), json!(request_id));
        args.insert("offer".into(), json!(offer.id));
        args.insert("origin".into(), json!(offer.sign_in.origin));
        let (grant, signal) = (self.grant.clone(), self.signal.clone());
        let Ok(result) = self.pane.fill(self.chat, args, grant, signal).await else {
            return Filled::Unknown;
        };
        result
            .structured_content
            .and_then(|said| serde_json::from_value(said.get("outcome")?.clone()).ok())
            .unwrap_or(Filled::Unknown)
    }
}

#[async_trait]
impl SignInCards for PaneCards<'_> {
    async fn ask(
        &self,
        pane: &dyn PaneTransport,
        args: ToolArgs,
        grant: ZeronBrowserGrant,
        signal: &CancellationToken,
    ) -> Result<Value, String> {
        let asker = Asker {
            sessions: self.sessions,
            control: self.control,
            chat: self.chat,
            turn: self.turn,
            run_secret: self.run_secret,
            signal,
            wait: COMPUTER_APPROVAL_TIMEOUT,
        };
        let page = PanePage {
            pane,
            chat: self.chat,
            turn: self.turn,
            args,
            grant,
            signal,
        };
        self.cards.ask(&asker, &page).await
    }
}

const CANCELLED: &str = "The sign-in was cancelled; nothing was filled in.";
const SCRIPTED: &str = "evaluate ran on this page, so nothing is filled in on it. Use action reload, read state, then ask again.";

fn offered(reply: Value) -> Result<Offer, String> {
    if let Some(why) = reply["refused"].as_str() {
        return Err(match why {
            "scripted" => SCRIPTED,
            "insecure" => "This page is not https, so nothing is filled in on it. Ask the person to sign in on the page themselves.",
            "new_password" => "This form sets a new password. Ask the person to fill it in on the page themselves.",
            _ => "This ref is not an account, password or code field the person can see on a sign-in form. Read state again, or ask the person to sign in on the page themselves.",
        }
        .into());
    }
    serde_json::from_value::<Offer>(reply["offer"].clone())
        .ok()
        .filter(|offer| {
            let SignIn {
                origin,
                fields,
                posts_to,
                ..
            } = &offer.sign_in;
            let site = |origin: &str| web_origin(origin).as_deref() == Some(origin);
            site(origin)
                && (origin.starts_with("https://") || loopback_origin(origin))
                && !fields.is_empty()
                && posts_to.as_deref().is_none_or(site)
        })
        .ok_or_else(|| "The page gave no sign-in Zeron can use; nothing was filled in.".into())
}

fn question(sign_in: &SignIn) -> UserInputQuestion {
    let host = sign_in
        .origin
        .split_once("://")
        .map_or(sign_in.origin.as_str(), |(_, host)| host);
    let code = sign_in.fields.contains(&SignInField::Code);
    UserInputQuestion {
        note: None,
        id: SECRET_QUESTION_ID.into(),
        header: if code {
            format!("Code for {host}")
        } else {
            format!("Sign in to {host}")
        },
        question: "Zeron fills in that page itself. The agent never sees what you type.".into(),
        options: Vec::new(),
        multi_select: false,
        kind: Some(UserInputKind::Secret {
            placeholder: None,
            sign_in: Some(sign_in.clone()),
        }),
        prefill: None,
        multiline: false,
        approval: false,
        action: None,
        details: Vec::new(),
        allow_note: false,
        quick: false,
    }
}
