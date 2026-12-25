use async_trait::async_trait;
use zeron_proto::computer::{ComputerHostCall, CuaReply};

/// The desktop host that owns `cua-driver`: the UI implements it, and the
/// engine's Computer backend calls through it.
#[async_trait]
pub trait ComputerHost: Send + Sync + 'static {
    async fn request(&self, call: ComputerHostCall) -> CuaReply;
    fn cancel(&self, correlation_id: &str);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use zeron_proto::computer::ComputerHostMethod;

    #[derive(Default)]
    struct Recorder {
        cancelled: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl ComputerHost for Recorder {
        async fn request(&self, call: ComputerHostCall) -> CuaReply {
            CuaReply {
                ok: call.method == ComputerHostMethod::Probe,
                ..CuaReply::default()
            }
        }

        fn cancel(&self, correlation_id: &str) {
            self.cancelled.lock().unwrap().push(correlation_id.into());
        }
    }
}
