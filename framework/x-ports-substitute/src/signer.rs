//! A signer with fixed test keys. A test key's private key is the SHA-256 of
//! `x substitute key <label>`, so every test and every run has the same keys and signatures. A
//! key signs for every chain unless the test binds it ([`SubstituteSigner::signing_for`]); its
//! approval refuses a chain its binding excludes with `key_for_another_chain`, as every signer
//! does.

use std::collections::BTreeMap;

use async_trait::async_trait;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use sha2::{Digest, Sha256};
use x_core::{Failure, KeyLabel, Network, NetworkKind, PublicKey};
use x_ports::signer::failures::{KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
use x_ports::signer::{Approval, Approved, KeyInfo, Signature, Signer, SignerRead, SignsFor};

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

/// A signer that holds the test keys it was given, each with where it signs.
#[derive(Default)]
pub struct SubstituteSigner {
    keys: BTreeMap<KeyLabel, (SigningKey, SignsFor)>,
}

impl SubstituteSigner {
    /// A signer with the test keys of `labels`, which sign for every chain.
    pub fn with_keys(labels: &[&str]) -> Self {
        let keys = labels
            .iter()
            .map(|label| {
                let label = KeyLabel::parse(label).expect("a test key has a valid label");
                let key = signing_key_of(label.as_str());

                (label, (key, SignsFor::EveryChain))
            })
            .collect();

        Self { keys }
    }

    /// The same signer with the test key `label`, added when it has none, signing for
    /// `signs_for` only.
    pub fn signing_for(mut self, label: &str, signs_for: SignsFor) -> Self {
        let label = KeyLabel::parse(label).expect("a test key has a valid label");
        let key = signing_key_of(label.as_str());
        self.keys.insert(label, (key, signs_for));

        self
    }

    fn info(label: &KeyLabel, key: &SigningKey, signs_for: &SignsFor) -> KeyInfo {
        KeyInfo {
            label: label.clone(),
            public_key: public_key_of(key),
            signs_for: signs_for.clone(),
        }
    }
}

/// Whether a key bound to `signs_for` signs for the chain `chain_id`; the local networks are
/// the built-in ones of the kind `local`.
fn signs_for_chain(signs_for: &SignsFor, chain_id: &str) -> bool {
    match signs_for {
        SignsFor::EveryChain => true,
        SignsFor::LocalNetworks => Network::built_in_networks()
            .iter()
            .any(|network| network.kind == NetworkKind::Local && network.chain_id == chain_id),
        SignsFor::Chain(bound) => bound == chain_id,
    }
}

#[async_trait(?Send)]
impl SignerRead for SubstituteSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(self
            .keys
            .iter()
            .map(|(label, (key, signs_for))| Self::info(label, key, signs_for))
            .collect())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let (key, signs_for) = self
            .keys
            .get(label)
            .ok_or_else(|| KEY_NOT_FOUND.failure(format!("the signer holds no key `{label}`")))?;

        Ok(Self::info(label, key, signs_for))
    }
}

#[async_trait(?Send)]
impl Signer for SubstituteSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let bytes = approval.bytes_to_sign()?;
        let public_key = *approval.public_key();
        let (key, signs_for) = self
            .keys
            .values()
            .find(|(key, _)| public_key_of(key) == public_key)
            .ok_or_else(|| {
                KEY_NOT_FOUND.failure(format!("the signer holds no key {public_key}"))
            })?;
        let chain_id = approval.chain_id();
        if !signs_for_chain(signs_for, chain_id) {
            return Err(KEY_FOR_ANOTHER_CHAIN.failure(format!(
                "the key {public_key} signs for {}, and the SignDoc names {chain_id}",
                signs_for.describe()
            )));
        }

        let signature: EcdsaSignature = key.sign(&bytes);
        let signature = signature.normalize_s();

        Ok(Approved {
            signature: Signature(signature.to_bytes().into()),
            public_key,
        })
    }
}
