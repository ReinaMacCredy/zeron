use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use zeron_proto::AccessMode;
use zeron_proto::computer::ComputerPendingRequest;

use super::approval_gate::{ApprovalDecision, ComputerApprovalGate};
use super::backend::ComputerError;
use super::consent_cards::{consent_decision, consent_pending, consent_question};
use super::manager::{ComputerConsentCard, ComputerManagerSeams};
use crate::control::ControlSessions;
use crate::sessions::SessionsEngine;

pub type PendingSink =
    Arc<dyn Fn(&str, Option<&str>, &str, Option<ComputerPendingRequest>) + Send + Sync>;

pub struct EngineComputerSeams {
    sessions: Mutex<Option<SessionsEngine>>,
    gate: ComputerApprovalGate,
    control: Arc<ControlSessions>,
    cards: Mutex<HashMap<String, (String, String)>>,
    pending: Mutex<Option<PendingSink>>,
    approved: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EngineComputerSeams {
    pub fn new(gate: ComputerApprovalGate, control: Arc<ControlSessions>) -> Self {
        Self {
            sessions: Mutex::new(None),
            gate,
            control,
            cards: Mutex::default(),
            pending: Mutex::default(),
            approved: Mutex::default(),
        }
    }

    pub fn on_approved(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.approved) = Some(hook);
    }

    pub fn on_pending(&self, sink: PendingSink) {
        *lock(&self.pending) = Some(sink);
    }

    fn set_pending(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
        input_id: &str,
        request: Option<ComputerPendingRequest>,
    ) {
        match (&request, turn_id) {
            (Some(_), Some(turn_id)) => self.control.set_asking(chat_id, turn_id, Some(input_id)),
            (Some(_), None) => {}
            (None, _) => self.control.answered(chat_id, input_id),
        }
        let sink = lock(&self.pending).clone();
        if let Some(sink) = sink {
            sink(chat_id, turn_id, input_id, request);
        }
    }

    pub fn attach(&self, sessions: SessionsEngine) {
        *lock(&self.sessions) = Some(sessions);
    }

    pub fn detach(&self) {
        lock(&self.sessions).take();
    }

    pub(super) fn sessions(&self) -> Option<SessionsEngine> {
        lock(&self.sessions).clone()
    }
}

#[async_trait]
impl ComputerManagerSeams for EngineComputerSeams {
    async fn caller(
        &self,
        chat_id: &str,
        turn_id: Option<&str>,
    ) -> Result<Option<AccessMode>, ComputerError> {
        let Some(sessions) = self.sessions() else {
            return Ok(None);
        };
        sessions
            .computer_caller(chat_id, turn_id)
            .map_err(ComputerError::Other)
    }

    async fn publish_consent(
        &self,
        card: ComputerConsentCard,
        decision: Option<ApprovalDecision>,
    ) -> Result<(), String> {
        let sessions = self
            .sessions()
            .ok_or_else(|| "Computer consent needs a running engine.".to_owned())?;
        if decision.is_some() {
            if let Some((chat_id, input_id)) = lock(&self.cards).remove(&card.request_id) {
                sessions.settle_input(&chat_id, &input_id);
                self.set_pending(&chat_id, None, &input_id, None);
            }
            return Ok(());
        }
        let input_id = format!("computer-consent-{}", uuid::Uuid::new_v4());
        lock(&self.cards).insert(
            card.request_id.clone(),
            (card.chat_id.clone(), input_id.clone()),
        );
        let answers = sessions
            .raise_input(&card.chat_id, &input_id, vec![consent_question(&card)])
            .inspect_err(|_| {
                lock(&self.cards).remove(&card.request_id);
            })?;
        self.set_pending(
            &card.chat_id,
            card.turn_id.as_deref(),
            &input_id,
            Some(consent_pending(&card, &input_id)),
        );
        let gate = self.gate.clone();
        let control = self.control.clone();
        let pending = lock(&self.pending).clone();
        let approved = lock(&self.approved).clone();
        tokio::spawn(async move {
            let answers = answers.await;
            control.answered(&card.chat_id, &input_id);
            if let Some(pending) = pending {
                pending(&card.chat_id, None, &input_id, None);
            }
            if let Ok(answers) = answers {
                let decision = consent_decision(&answers);
                if matches!(
                    decision,
                    ApprovalDecision::Accept | ApprovalDecision::AcceptForSession
                ) && let Some(approved) = approved
                {
                    approved();
                }
                gate.respond(&card.chat_id, &card.request_id, decision);
            }
        });
        Ok(())
    }

    fn generation_bumped(&self, chat_id: &str, generation: u64) {
        if let Some(sessions) = self.sessions() {
            sessions.record_computer_generation(chat_id, generation);
        }
    }

    fn person_touched_app(&self, chat_id: &str, touched: bool) {
        self.control.touched(chat_id, touched);
    }

    fn note(&self, chat_id: &str, text: &str) {
        if let Some(sessions) = self.sessions() {
            sessions.write_system_note(chat_id, text, None);
        }
    }
}
