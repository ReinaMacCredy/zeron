//! A device's own ed25519 key: it signs the device's plugins and proves the
//! device on a device-room dial. The engine keeps it in its data folder, a
//! phone in its platform's keychain.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use ring::signature::{Ed25519KeyPair, KeyPair};

use crate::{CallerProof, caller_proof_message};

/// What the edge checks a key's registration proof against (edge/src/plugin-keys.ts).
pub const KEY_PROOF_PREFIX: &str = "zeron-plugin-key:v1:";

pub struct DeviceKey {
    pair: Ed25519KeyPair,
}

impl DeviceKey {
    pub fn from_pkcs8(der: &[u8]) -> Option<Self> {
        Ed25519KeyPair::from_pkcs8(der)
            .ok()
            .map(|pair| Self { pair })
    }

    pub fn generate() -> Result<(Self, Vec<u8>), String> {
        let rng = ring::rand::SystemRandom::new();
        let der = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|_| "Couldn't make a signing key".to_string())?;
        let key = Self::from_pkcs8(der.as_ref()).ok_or("Couldn't make a signing key")?;
        Ok((key, der.as_ref().to_vec()))
    }

    pub fn public(&self) -> String {
        B64URL.encode(self.pair.public_key().as_ref())
    }

    pub fn sign(&self, message: &[u8]) -> String {
        B64URL.encode(self.pair.sign(message).as_ref())
    }

    /// What registering the key with the edge sends to show this device holds it.
    pub fn proof(&self) -> String {
        self.sign(format!("{KEY_PROOF_PREFIX}{}", self.public()).as_bytes())
    }

    pub fn link_proof(&self, device: &str, target: &str, conn_id: &str, ts: i64) -> CallerProof {
        CallerProof {
            device: device.to_owned(),
            key: self.public(),
            signature: self.sign(caller_proof_message(target, conn_id, ts).as_bytes()),
        }
    }
}
