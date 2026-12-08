//! A signer with fixed test keys. A test key's private key is the SHA-256 of
//! `x substitute key <label>`, so every test and every run has the same keys and signatures.

use std::collections::BTreeMap;

use async_trait::async_trait;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use sha2::{Digest, Sha256};
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::KEY_NOT_FOUND;
use x_ports::signer::{Approval, Approved, KeyInfo, Signature, Signer, SignerRead};

/// The private key of the test key `label`.
fn signing_key_of(label: &str) -> SigningKey {
    let secret = Sha256::digest(format!("x substitute key {label}"));

    SigningKey::from_slice(&secret).expect("a SHA-256 is a secp256k1 private key")
}

/// The public key of the test key `label`.
pub fn substitute_public_key(label: &str) -> PublicKey {
    public_key_of(&signing_key_of(label))
}

fn public_key_of(key: &SigningKey) -> PublicKey {
    let point = key.verifying_key().to_sec1_point(true);

    PublicKey::from_bytes(point.as_bytes()).expect("a compressed point is a public key")
}

/// A signer that holds the test keys it was given.
#[derive(Default)]
pub struct SubstituteSigner {
    keys: BTreeMap<KeyLabel, SigningKey>,
}

impl SubstituteSigner {
    /// A signer with the test keys of `labels`.
    pub fn with_keys(labels: &[&str]) -> Self {
        let keys = labels
            .iter()
            .map(|label| {
                let label = KeyLabel::parse(label).expect("a test key has a valid label");
                let key = signing_key_of(label.as_str());

                (label, key)
            })
            .collect();

        Self { keys }
    }

    fn info(label: &KeyLabel, key: &SigningKey) -> KeyInfo {
        KeyInfo {
            label: label.clone(),
            public_key: public_key_of(key),
        }
    }
}

#[async_trait(?Send)]
impl SignerRead for SubstituteSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(self
            .keys
            .iter()
            .map(|(label, key)| Self::info(label, key))
            .collect())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let key = self
            .keys
            .get(label)
            .ok_or_else(|| KEY_NOT_FOUND.failure(format!("the signer holds no key `{label}`")))?;

        Ok(Self::info(label, key))
    }
}

#[async_trait(?Send)]
impl Signer for SubstituteSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let bytes = approval.bytes_to_sign()?;
        let public_key = *approval.public_key();
        let key = self
            .keys
            .values()
            .find(|key| public_key_of(key) == public_key)
            .ok_or_else(|| {
                KEY_NOT_FOUND.failure(format!("the signer holds no key {public_key}"))
            })?;

        let signature: EcdsaSignature = key.sign(&bytes);
        let signature = signature.normalize_s();

        Ok(Approved {
            signature: Signature(signature.to_bytes().into()),
            public_key,
        })
    }
}
