use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::FutureExt;
use serde_json::{Value, json};
use zeron_proto::AccessMode;
use zeron_proto::computer::{
    ComputerApp, ComputerAvailability, ComputerCapabilities, ComputerEvent, ComputerHealth,
    ComputerInputModifier, ComputerLaunchAppResult, ComputerPoint, ComputerRect,
    ComputerScreenSize, ComputerSpaceInventory, ComputerTarget, ComputerWindow, CuaComputerTask,
    ThreadComputerState,
};

use super::{
    ComputerConsentCard, ComputerLeaseRecord, ComputerManager, ComputerManagerEnv,
    ComputerManagerEvent, ComputerManagerOptions,
};
use crate::approval_gate::ApprovalDecision;
use crate::backend::{
    ComputerAgentDialect, ComputerBackend, ComputerBackendActionResult, ComputerBackendMethod,
    ComputerCaptureRequest, ComputerError, ComputerLaunchOptions, ComputerStateOptions,
    ComputerTextRange,
};
use crate::fake_backend::{FakeComputerBackend, FakeComputerBackendOptions};

pub(crate) use crate::scripted_backend::*;

mod approval_lease;
mod authority;
mod background;
mod consent;
mod control_invariants;
mod denylist_audit;
mod detached;
mod emergency_stop;
mod foreground;
mod gateway;
mod lease;
mod left_open;
mod observe;
mod provision;
mod publish;
mod revoke;
mod scroll;
mod spaces;
mod targeting;
