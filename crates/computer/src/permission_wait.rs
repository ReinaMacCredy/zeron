//! The macOS permissions, asked for before a call reaches the Mac: the call waits for them.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use zeron_proto::computer::{
    ComputerPermission, McpToolResult, computer_grants_block_control, list_computer_permissions,
};

use super::approval_gate::{ApprovalDecision, PermissionAsk};
use super::manager::ComputerCaller;
use super::service::ComputerService;
use super::tools::results::mcp_json_error;

pub const COMPUTER_PERMISSION_MISSING_CODE: &str = "permission_missing";
const POLL: Duration = Duration::from_secs(1);
/// How long System Settings has the person before the card comes back.
const CARD_RETURNS_AFTER: Duration = Duration::from_secs(30);

/// The service to run the call on once macOS lets Zeron in, or what to tell the agent instead.
/// macOS may quit and reopen the app to apply a permission, so the service can be a newer one.
pub async fn permitted_service(
    service: Arc<ComputerService>,
    services: &watch::Receiver<Option<Arc<ComputerService>>>,
    caller: &ComputerCaller,
    signal: &CancellationToken,
) -> Result<Arc<ComputerService>, McpToolResult> {
    if service.permitted().await {
        return Ok(service);
    }
    let ask = service
        .manager
        .approval_gate()
        .permission_ask(&caller.chat_id, caller.turn_id.as_deref());
    tokio::select! {
        biased;
        () = signal.cancelled() => Err(stopped()),
        () = ask.stopped.cancelled() => Err(stopped()),
        outcome = ask_and_wait(service, services, &ask, caller, signal) => outcome,
    }
}

async fn ask_and_wait(
    mut service: Arc<ComputerService>,
    services: &watch::Receiver<Option<Arc<ComputerService>>>,
    ask: &PermissionAsk,
    caller: &ComputerCaller,
    signal: &CancellationToken,
) -> Result<Arc<ComputerService>, McpToolResult> {
    let mut refused = ask.refused.lock().await;
    service = newest(services).unwrap_or(service);
    let mut missing = match service.manager.permissions_missing(false).await {
        Some(missing) if !missing.is_empty() => missing,
        _ => return Ok(service),
    };
    let gate = service.manager.approval_gate().clone();
    if !computer_grants_block_control(&missing) && gate.goes_without_pictures(&caller.chat_id) {
        return Ok(service);
    }
    let mut opened = false;
    let mut problem = None;
    while refused.is_none() {
        service = newest(services).unwrap_or(service);
        if opened {
            problem = service
                .manager
                .provision()
                .await
                .err()
                .map(|error| error.to_string());
            opened = problem.is_none();
        }
        tokio::select! {
            (now, left) = fewer_missing(services, missing.len()) => {
                if left.is_empty() {
                    return Ok(now);
                }
                missing = left;
            }
            () = tokio::time::sleep(CARD_RETURNS_AFTER), if opened => opened = false,
            decision = service.manager.authorize_permissions(
                caller,
                signal.clone(),
                &missing,
                problem.as_deref(),
            ), if !opened => match decision {
                Ok(ApprovalDecision::Accept) => opened = true,
                Ok(decision) => *refused = Some(decision),
                Err(error) => return Err(McpToolResult::error(error.to_string())),
            },
        }
    }
    if computer_grants_block_control(&missing) {
        Err(refusal(
            &missing,
            *refused == Some(ApprovalDecision::Decline),
        ))
    } else {
        gate.go_without_pictures(&caller.chat_id);
        Ok(service)
    }
}

fn newest(
    services: &watch::Receiver<Option<Arc<ComputerService>>>,
) -> Option<Arc<ComputerService>> {
    services
        .borrow()
        .clone()
        .filter(|service| service.supported)
}

async fn fewer_missing(
    services: &watch::Receiver<Option<Arc<ComputerService>>>,
    before: usize,
) -> (Arc<ComputerService>, Vec<ComputerPermission>) {
    loop {
        tokio::time::sleep(POLL).await;
        if let Some(service) = newest(services)
            && let Some(left) = service.manager.permissions_missing(true).await
            && left.len() < before
        {
            return (service, left);
        }
    }
}

fn stopped() -> McpToolResult {
    McpToolResult::error(
        "The computer call was stopped while it waited for a macOS permission; nothing was sent.",
    )
}

fn refusal(missing: &[ComputerPermission], declined: bool) -> McpToolResult {
    let labels = list_computer_permissions(missing);
    let why = if declined {
        format!("The person chose not to turn on {labels} now")
    } else {
        format!("Nobody answered the card that asks for {labels}; this is not a refusal")
    };
    mcp_json_error(&json!({
        "error": {
            "code": COMPUTER_PERMISSION_MISSING_CODE,
            "message": format!("{why}. Nothing was sent to the Mac. Do not call the computer tool again in this turn: finish what you can without it, then say in one sentence that computer use needs {labels}."),
            "effect": "not-dispatched",
            "retryAllowed": false,
        },
    }))
}

#[cfg(test)]
mod tests {
    use futures::FutureExt;
    use tokio::task::JoinHandle;
    use zeron_proto::AccessMode;
    use zeron_proto::computer::ComputerPermission::{InputMonitoring, ScreenRecording};
    use zeron_proto::computer::{ComputerAvailability, ComputerBuildSignature};

    use super::*;
    use crate::approval_gate::ComputerApprovalGate;
    use crate::manager::{ComputerConsentCard, ComputerManagerEnv};
    use crate::scripted_backend::{Scripted, Seams};
    use crate::service::ComputerServiceOptions;

    struct Rig {
        gate: ComputerApprovalGate,
        seams: Arc<Seams>,
        services: watch::Sender<Option<Arc<ComputerService>>>,
    }

    impl Rig {
        fn new() -> Self {
            let seams = Arc::new(Seams::default());
            *seams.mode.lock().unwrap() = Some(AccessMode::FullAccess);
            Self {
                gate: ComputerApprovalGate::default(),
                seams,
                services: watch::channel(None).0,
            }
        }

        async fn app(&self, backend: Option<Arc<Scripted>>) -> Arc<ComputerService> {
            let service = Arc::new(
                ComputerService::boot(ComputerServiceOptions {
                    backend: backend.map(|backend| backend as _),
                    platform: Some("macos".into()),
                    approval_gate: self.gate.clone(),
                    seams: self.seams.clone(),
                    env: ComputerManagerEnv::default(),
                    ..ComputerServiceOptions::default()
                })
                .await,
            );
            self.services.send_replace(Some(service.clone()));
            service
        }

        fn call(&self) -> JoinHandle<Result<Arc<ComputerService>, McpToolResult>> {
            self.call_in("turn")
        }

        fn call_in(
            &self,
            turn: &'static str,
        ) -> JoinHandle<Result<Arc<ComputerService>, McpToolResult>> {
            let service = self.services.borrow().clone().expect("a service");
            let services = self.services.subscribe();
            tokio::spawn(async move {
                let caller = ComputerCaller {
                    chat_id: "chat".into(),
                    turn_id: Some(turn.into()),
                };
                permitted_service(service, &services, &caller, &CancellationToken::new()).await
            })
        }

        fn cards(&self) -> Vec<ComputerConsentCard> {
            let log = self.seams.consent.lock().unwrap();
            log.iter()
                .filter(|(_, decision)| decision.is_none())
                .map(|(card, _)| card.clone())
                .collect()
        }

        fn answer(&self, decision: ApprovalDecision) {
            let card = self.cards().pop().expect("a card");
            assert!(self.gate.respond("chat", &card.request_id, decision));
        }
    }

    fn without(missing: &[ComputerPermission]) -> Arc<Scripted> {
        let backend = Scripted::default_fake();
        backend
            .fake
            .set_availability(ComputerAvailability::PermissionRequired {
                missing: missing.to_vec(),
                message: "off".into(),
                build_signature: ComputerBuildSignature::Unknown,
                bundle_id: None,
            });
        backend.hooks().provision =
            Some(Arc::new(|_, ()| async { Ok("opened".to_owned()) }.boxed()));
        backend
    }

    async fn seconds(n: u64) {
        tokio::time::sleep(Duration::from_secs(n)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_waits_through_the_relaunch_that_applies_the_permission() {
        let rig = Rig::new();
        let backend = without(&[InputMonitoring]);
        rig.app(Some(backend.clone())).await;
        let call = rig.call();
        seconds(3).await;
        let cards = rig.cards();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].app.as_ref().unwrap().name, "Input Monitoring");
        rig.answer(ApprovalDecision::Accept);
        seconds(5).await;
        assert_eq!(rig.cards().len(), 1, "System Settings has the person");
        seconds(30).await;
        assert_eq!(rig.cards().len(), 2, "nothing changed: the card is back");
        rig.answer(ApprovalDecision::Accept);
        rig.app(None).await;
        seconds(5).await;
        assert!(!call.is_finished(), "the app is quitting to reopen");
        let reopened = rig.app(Some(Scripted::default_fake())).await;
        let service = call.await.unwrap().expect("the call goes on by itself");
        assert!(Arc::ptr_eq(&service, &reopened));
        assert_eq!(rig.cards().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn not_now_is_asked_once_a_turn_and_stops_only_what_needs_it() {
        for (missing, goes_on) in [(InputMonitoring, false), (ScreenRecording, true)] {
            let rig = Rig::new();
            rig.app(Some(without(&[missing]))).await;
            let first = rig.call();
            let beside = rig.call();
            seconds(3).await;
            rig.answer(ApprovalDecision::Decline);
            for call in [first, beside, rig.call()] {
                assert_eq!(call.await.unwrap().is_ok(), goes_on, "{missing:?}");
            }
            assert_eq!(rig.cards().len(), 1, "{missing:?}");
            let next = rig.call_in("turn-2");
            seconds(3).await;
            let asked = if goes_on { 1 } else { 2 };
            assert_eq!(rig.cards().len(), asked, "next turn, {missing:?}");
            assert_eq!(next.is_finished(), goes_on, "{missing:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stop_ends_the_wait_with_its_card() {
        let rig = Rig::new();
        rig.app(Some(without(&[InputMonitoring]))).await;
        let call = rig.call();
        seconds(3).await;
        rig.answer(ApprovalDecision::Accept);
        seconds(3).await;
        rig.gate.cancel_thread("chat", None);
        assert!(call.await.unwrap().is_err());
        seconds(60).await;
        assert_eq!(rig.cards().len(), 1, "no card comes back after Stop");
    }
}
