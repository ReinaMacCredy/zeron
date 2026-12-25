//! This phone's own key. It proves the phone on its dials to the person's computers, which then
//! let it change what their own window can: MCP servers, skills, allowing a plugin. One key per
//! install and account; its private half stays where the platform keeps secrets
//! ([`DeviceKeyStore`]: on iOS the Keychain, this device only, never in a backup).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zeron_rpc::{CallerProof, DeviceKey};

use crate::Client;
use crate::config::Credentials;
use crate::error::{ClientError, Result};
use crate::lock;

/// The platform's keeping of this phone's private key, by account.
pub trait DeviceKeyStore: Send + Sync {
    fn load(&self, account: &str) -> Option<Vec<u8>>;
    fn save(&self, account: &str, pkcs8: &[u8]) -> bool;
    fn clear(&self, account: &str);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKeyState {
    Confirmed,
    /// Its key isn't registered: a fresh sign-in confirms it.
    NeedsSignIn,
}

const RECORD_FILE: &str = "device-key.json";
const TICKET_TTL: Duration = Duration::from_secs(10 * 60);
const REVOKE_WAIT: Duration = Duration::from_secs(5);
const ROTATIONS: usize = 4;

/// What this install registered. The keychain outlives the app, and the edge checks the device id a
/// key was registered with on every dial, so a stored key counts only with its own record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    account: String,
    device_id: String,
    key: String,
}

fn read_record(data_dir: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(data_dir.join(RECORD_FILE)).ok()?).ok()
}

/// A fresh sign-in's step-up ticket, kept for its account until the client registers with it.
static TICKETS: LazyLock<Mutex<HashMap<String, (String, Instant)>>> =
    LazyLock::new(Default::default);

pub(crate) fn keep_ticket(account: &str, ticket: String) {
    lock(&TICKETS).insert(account.to_owned(), (ticket, Instant::now()));
}

fn take_ticket(account: &str) -> Option<String> {
    lock(&TICKETS)
        .remove(account)
        .filter(|(_, at)| at.elapsed() < TICKET_TTL)
        .map(|(ticket, _)| ticket)
}

#[derive(Default)]
pub(crate) struct DeviceKeys {
    store: Mutex<Option<Arc<dyn DeviceKeyStore>>>,
    confirmed: Mutex<Option<Arc<DeviceKey>>>,
}

impl DeviceKeys {
    pub(crate) fn proof(
        &self,
        device: &str,
        target: &str,
        conn_id: &str,
        ts: i64,
    ) -> Option<CallerProof> {
        let key = lock(&self.confirmed).clone()?;
        Some(key.link_proof(device, target, conn_id, ts))
    }
}

enum Registered {
    Yes,
    Rotate,
    StepUp,
}

impl Client {
    /// Where this phone keeps its key. A sign-in just made registers one at once.
    pub async fn set_device_key_store(
        &self,
        store: Arc<dyn DeviceKeyStore>,
    ) -> Result<DeviceKeyState> {
        *lock(&self.inner.device_keys.store) = Some(store.clone());
        if !matches!(self.inner.credentials, Credentials::WorkOs { .. }) {
            return Ok(self.device_key_state());
        }
        let account = self.user_id().to_owned();
        if let Some(key) = store
            .load(&account)
            .and_then(|der| DeviceKey::from_pkcs8(&der))
            && read_record(&self.inner.config.data_dir).as_ref() == Some(&self.record(&key))
        {
            *lock(&self.inner.device_keys.confirmed) = Some(Arc::new(key));
            self.redial_links();
        }
        match take_ticket(&account) {
            Some(ticket) if self.device_key_state() == DeviceKeyState::NeedsSignIn => {
                self.register_device_key(&ticket).await
            }
            _ => Ok(self.device_key_state()),
        }
    }

    pub fn device_key_state(&self) -> DeviceKeyState {
        if self.inner.is_demo() || lock(&self.inner.device_keys.confirmed).is_some() {
            DeviceKeyState::Confirmed
        } else {
            DeviceKeyState::NeedsSignIn
        }
    }

    /// Asks the edge whether this phone's key still stands: one revoked from another device needs
    /// this phone confirmed again.
    pub async fn refresh_device_key(&self) -> Result<DeviceKeyState> {
        let Some(key) = lock(&self.inner.device_keys.confirmed).clone() else {
            return Ok(self.device_key_state());
        };
        let bearer = self.inner.tokens.bearer().await?;
        let response = crate::auth::http()
            .get(format!(
                "{}/plugin-keys/{}",
                self.inner.config.edge_base(),
                key.public()
            ))
            .bearer_auth(bearer)
            .send()
            .await
            .map_err(|e| ClientError::Network(e.to_string()))?;
        let stands = match response.status().as_u16() {
            200 => {
                let found: serde_json::Value = response.json().await.unwrap_or_default();
                found["mine"] == true && found["revoked"] != true
            }
            404 => false,
            status => {
                return Err(ClientError::Network(format!(
                    "plugin-keys lookup: HTTP {status}"
                )));
            }
        };
        if !stands {
            *lock(&self.inner.device_keys.confirmed) = None;
            let _ = std::fs::remove_file(self.inner.config.data_dir.join(RECORD_FILE));
        }
        Ok(self.device_key_state())
    }

    /// Finishes confirming this phone with the code of a fresh sign-in
    /// ([`crate::auth::device_confirm_url`]): its ticket registers the key.
    pub async fn confirm_device(&self, code: &str) -> Result<DeviceKeyState> {
        let exchange = crate::auth::exchange_code(self.inner.config.edge_base(), code).await?;
        if exchange.user.id != self.user_id() {
            return Err(ClientError::Auth(
                "That was another account. Sign in as the one using Zeron on this phone.".into(),
            ));
        }
        let ticket = take_ticket(&exchange.user.id).ok_or_else(|| {
            ClientError::Auth("That sign-in can't confirm this phone. Try again.".into())
        })?;
        self.register_device_key(&ticket).await
    }

    /// Signing out: the key is forgotten here, then revoked where the edge can be reached in time. In that order,
    /// since the app doesn't wait for the edge, and the next sign-in may have kept a new key by the time it answers.
    pub async fn retire_device_key(&self) {
        let Some(store) = lock(&self.inner.device_keys.store).clone() else {
            return;
        };
        let account = self.user_id().to_owned();
        let key = lock(&self.inner.device_keys.confirmed).take().or_else(|| {
            store
                .load(&account)
                .and_then(|der| DeviceKey::from_pkcs8(&der))
                .map(Arc::new)
        });
        store.clear(&account);
        let _ = std::fs::remove_file(self.inner.config.data_dir.join(RECORD_FILE));
        self.redial_links();
        if let Some(key) = key
            && let Ok(bearer) = self.inner.tokens.bearer().await
        {
            let revoke = crate::auth::http()
                .delete(format!(
                    "{}/plugin-keys/{}",
                    self.inner.config.edge_base(),
                    key.public()
                ))
                .bearer_auth(bearer)
                .send();
            if !matches!(tokio::time::timeout(REVOKE_WAIT, revoke).await, Ok(Ok(r)) if r.status().is_success() || r.status() == 404)
            {
                tracing::warn!("device key: not revoked; it goes with this sign-out anyway");
            }
        }
    }

    async fn register_device_key(&self, ticket: &str) -> Result<DeviceKeyState> {
        let store = lock(&self.inner.device_keys.store).clone().ok_or_else(|| {
            ClientError::InvalidArgument("set this phone's key store first".into())
        })?;
        let account = self.user_id().to_owned();
        let data_dir = self.inner.config.data_dir.clone();
        let mut kept = store
            .load(&account)
            .and_then(|der| DeviceKey::from_pkcs8(&der))
            .filter(|key| {
                read_record(&data_dir).is_some_and(|r| {
                    r.account == account && r.device_id == self.device_id() && r.key == key.public()
                })
            });
        for _ in 0..ROTATIONS {
            let key = match kept.take() {
                Some(key) => key,
                None => {
                    let (key, der) = DeviceKey::generate().map_err(ClientError::Internal)?;
                    if !store.save(&account, &der) {
                        return Err(ClientError::Storage(
                            "Couldn't keep this phone's key".into(),
                        ));
                    }
                    let _ = std::fs::remove_file(data_dir.join(RECORD_FILE));
                    key
                }
            };
            match self.register(&key, ticket).await? {
                Registered::Yes => {
                    let record = serde_json::to_vec_pretty(&self.record(&key)).unwrap_or_default();
                    std::fs::write(data_dir.join(RECORD_FILE), record)
                        .map_err(|e| ClientError::Storage(e.to_string()))?;
                    *lock(&self.inner.device_keys.confirmed) = Some(Arc::new(key));
                    self.redial_links();
                    return Ok(DeviceKeyState::Confirmed);
                }
                Registered::Rotate => {
                    tracing::info!("device key: taken or revoked; making a new one");
                    store.clear(&account);
                }
                Registered::StepUp => return Ok(DeviceKeyState::NeedsSignIn),
            }
        }
        Err(ClientError::Internal(
            "A new key for this phone couldn't be registered either".into(),
        ))
    }

    async fn register(&self, key: &DeviceKey, ticket: &str) -> Result<Registered> {
        let bearer = self.inner.tokens.bearer().await?;
        let response = crate::auth::http()
            .post(format!("{}/plugin-keys", self.inner.config.edge_base()))
            .bearer_auth(bearer)
            .json(&serde_json::json!({
                "key": key.public(),
                "deviceId": self.device_id(),
                "proof": key.proof(),
                "stepUp": ticket,
            }))
            .send()
            .await
            .map_err(|e| ClientError::Network(e.to_string()))?;
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(Registered::Yes);
        }
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        match (status, body["error"].as_str().unwrap_or_default()) {
            (409, _) => Ok(Registered::Rotate),
            (403, "step_up_required") => Ok(Registered::StepUp),
            (status, code) => Err(ClientError::Network(format!(
                "plugin-keys register: HTTP {status} {code}"
            ))),
        }
    }

    fn record(&self, key: &DeviceKey) -> Record {
        Record {
            account: self.user_id().to_owned(),
            device_id: self.device_id().to_owned(),
            key: key.public(),
        }
    }

    /// Links dialed before go, so the next dial carries this proof or none.
    fn redial_links(&self) {
        if let Some(live) = self.inner.live() {
            live.relay.redial();
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::{Notify, mpsc};

    use super::*;
    use crate::config::{AuthTokens, ClientConfig};

    #[derive(Default)]
    struct Kept(Mutex<Option<Vec<u8>>>);

    impl DeviceKeyStore for Kept {
        fn load(&self, _: &str) -> Option<Vec<u8>> {
            lock(&self.0).clone()
        }
        fn save(&self, _: &str, pkcs8: &[u8]) -> bool {
            *lock(&self.0) = Some(pkcs8.to_vec());
            true
        }
        fn clear(&self, _: &str) {
            *lock(&self.0) = None;
        }
    }

    /// An edge slow to take a key back: it says when it was asked, and answers when told to.
    async fn slow_edge() -> (String, mpsc::UnboundedReceiver<()>, Arc<Notify>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (asked, was_asked) = mpsc::unbounded_channel();
        let answer = Arc::new(Notify::new());
        let answers = answer.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (asked, answers) = (asked.clone(), answers.clone());
                tokio::spawn(async move {
                    let mut head = [0; 4096];
                    let read = socket.read(&mut head).await.unwrap_or(0);
                    if head[..read].starts_with(b"DELETE /plugin-keys/") {
                        let _ = asked.send(());
                        answers.notified().await;
                        let _ = socket
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                            .await;
                    }
                });
            }
        });
        (url, was_asked, answer)
    }

    #[test]
    fn a_key_made_while_the_last_one_is_still_being_revoked_stays() {
        crate::runtime::shared().block_on(async {
            let (edge, mut was_asked, answer) = slow_edge().await;
            let dir = tempfile::tempdir().unwrap();
            let client = Client::new(
                ClientConfig::new(edge, dir.path()),
                Credentials::WorkOs {
                    user_id: "ada".into(),
                    org_id: "org".into(),
                    tokens: AuthTokens {
                        access_token: "without-an-expiry".into(),
                        refresh_token: "r".into(),
                    },
                },
                Arc::new(crate::events::NullListener),
            )
            .unwrap();
            let store = Arc::new(Kept::default());
            let keep = |key: &DeviceKey, der: &[u8]| {
                store.save("ada", der);
                let record = serde_json::to_vec(&client.record(key)).unwrap();
                std::fs::write(dir.path().join(RECORD_FILE), record).unwrap();
            };
            let (last, der) = DeviceKey::generate().unwrap();
            keep(&last, &der);
            let state = client.set_device_key_store(store.clone()).await.unwrap();
            assert_eq!(state, DeviceKeyState::Confirmed);

            let leaving = client.clone();
            let leaving = tokio::spawn(async move { leaving.retire_device_key().await });
            was_asked
                .recv()
                .await
                .expect("the edge is asked to revoke it");
            // The app left without waiting, and the person signed in again.
            let (next, der) = DeviceKey::generate().unwrap();
            keep(&next, &der);
            answer.notify_one();
            leaving.await.unwrap();

            assert_eq!(store.load("ada"), Some(der), "its private half");
            assert_eq!(read_record(dir.path()), Some(client.record(&next)));
        });
    }
}
