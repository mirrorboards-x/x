//! A signer with fixed test keys. A test key's private key is the SHA-256 of
//! `x substitute key <label>`, so every test and every run has the same keys and signatures. A
//! key signs for every chain unless the test binds it ([`SubstituteSigner::signing_for`]); its
//! approval refuses a chain its binding excludes with `key_for_another_chain`, as every signer
//! does. A key is delegated when the test gives it a scope ([`SubstituteSigner::delegating`]).
//! An approval of several keys signs with all of them or with none.

use std::collections::BTreeMap;

use async_trait::async_trait;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use sha2::{Digest, Sha256};
use x_core::{Delegation, Failure, KeyLabel, Network, NetworkKind, PublicKey};
use x_ports::signer::failures::{KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
use x_ports::signer::{
    Approval, Approved, KeyInfo, Signature, Signed, Signer, SignerRead, SignsFor,
};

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

/// A test key: its private key, where it signs and, for a delegated key, its scope.
struct TestKey {
    signing: SigningKey,
    signs_for: SignsFor,
    delegation: Option<Delegation>,
}

/// A signer that holds the test keys it was given, each with where it signs.
#[derive(Default)]
pub struct SubstituteSigner {
    keys: BTreeMap<KeyLabel, TestKey>,
}

impl SubstituteSigner {
    /// A signer with the test keys of `labels`, which sign for every chain.
    pub fn with_keys(labels: &[&str]) -> Self {
        let keys = labels
            .iter()
            .map(|label| {
                let label = KeyLabel::parse(label).expect("a test key has a valid label");
                let key = TestKey {
                    signing: signing_key_of(label.as_str()),
                    signs_for: SignsFor::EveryChain,
                    delegation: None,
                };

                (label, key)
            })
            .collect();

        Self { keys }
    }

    /// The same signer with the test key `label`, added when it has none, signing for
    /// `signs_for` only.
    pub fn signing_for(mut self, label: &str, signs_for: SignsFor) -> Self {
        self.key_mut(label).signs_for = signs_for;

        self
    }

    /// The same signer with the test key `label`, added when it has none, as a delegated key of
    /// the scope `delegation` (decision X-29).
    pub fn delegating(mut self, label: &str, delegation: Delegation) -> Self {
        self.key_mut(label).delegation = Some(delegation);

        self
    }

    /// The test key `label`, added, signing for every chain, when the signer has none.
    fn key_mut(&mut self, label: &str) -> &mut TestKey {
        let label = KeyLabel::parse(label).expect("a test key has a valid label");
        let signing = signing_key_of(label.as_str());

        self.keys.entry(label).or_insert(TestKey {
            signing,
            signs_for: SignsFor::EveryChain,
            delegation: None,
        })
    }

    fn info(label: &KeyLabel, key: &TestKey) -> KeyInfo {
        KeyInfo {
            label: label.clone(),
            public_key: public_key_of(&key.signing),
            signs_for: key.signs_for.clone(),
            delegation: key.delegation.clone(),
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
        let mut checked = Vec::new();
        for to_sign in approval.bytes_to_sign()? {
            let public_key = to_sign.public_key;
            let key = self
                .keys
                .values()
                .find(|key| public_key_of(&key.signing) == public_key)
                .ok_or_else(|| {
                    KEY_NOT_FOUND.failure(format!("the signer holds no key {public_key}"))
                })?;
            if !signs_for_chain(&key.signs_for, &to_sign.chain_id) {
                return Err(KEY_FOR_ANOTHER_CHAIN.failure(format!(
                    "the key {public_key} signs for {}, and the SignDoc names {}",
                    key.signs_for.describe(),
                    to_sign.chain_id
                )));
            }
            checked.push((key, to_sign));
        }

        let signatures = checked
            .into_iter()
            .map(|(key, to_sign)| {
                let signature: EcdsaSignature = key.signing.sign(&to_sign.bytes);

                Signed {
                    public_key: to_sign.public_key,
                    signature: Signature(signature.normalize_s().to_bytes().into()),
                }
            })
            .collect();

        Ok(Approved { signatures })
    }
}
