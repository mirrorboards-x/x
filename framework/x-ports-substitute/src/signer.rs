//! A signer with fixed test keys. A test key's private key is the SHA-256 of
//! `x substitute key <label>`, so every test and every run has the same keys and signatures. A
//! key signs for every chain unless the test binds it ([`SubstituteSigner::signing_for`]); its
//! approval refuses a chain its binding excludes with `key_for_another_chain`, as every signer
//! does. A key is delegated when the test gives it a scope ([`SubstituteSigner::delegating`]).
//! An approval of several keys signs with all of them or with none.
//!
//! The opening of an owner bucket's epoch keys is scripted ([`SubstituteSigner::opening`]): the
//! test says which keys the signer answers for a bucket, and from which chain, and x checks the
//! answer as it checks every signer's ([`x_ports::signer::open_bucket_keys`]). [`StubKeyCheck`]
//! stands in for the format of XS3 (`xs3-format`, which only the s3 router may depend on, X-5): it
//! computes `key_check` as FORMAT.md §5 says (xs3-spec XS-54).

use std::collections::BTreeMap;

use async_trait::async_trait;
use hkdf::Hkdf;
use k256::ecdsa::signature::Signer as _;
use k256::ecdsa::{Signature as EcdsaSignature, SigningKey};
use sha2::{Digest, Sha256};
use x_core::{Delegation, Failure, KeyLabel, Network, NetworkKind, PublicKey};
use x_ports::data_keys::{BucketId, DataKey, DataKeyId, Epoch};
use x_ports::signer::bucket_keys::AnsweredKey;
use x_ports::signer::failures::{APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyCheck, KeyInfo, OpenedAnswer, Signature, Signed, Signer,
    SignerRead, SignsFor,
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

/// What the substitute answers to an opening of one bucket: the chain of the key that opens, and
/// the key of each epoch, from the current down. The test scripts it as it likes, a wrong key
/// or a wrong chain included, to see that x refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptedOpening {
    pub chain_id: String,
    pub keys: Vec<(u64, [u8; 32])>,
}

/// A signer that holds the test keys it was given, each with where it signs, and the openings it
/// was scripted.
#[derive(Default)]
pub struct SubstituteSigner {
    keys: BTreeMap<KeyLabel, TestKey>,
    openings: BTreeMap<BucketId, ScriptedOpening>,
}

/// The key check of the substitute, as the format of XS3 computes it (FORMAT.md §3, §5):
/// `HKDF-SHA256(K_e, "xs3/key-check/v1" ‖ D)` with an empty salt and 32 bytes out, where the
/// domain `D` is `len(chain_id) ‖ chain_id ‖ u64(bucket_id) ‖ u64(epoch)`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StubKeyCheck;

/// The label of a key check (FORMAT.md §2).
const KEY_CHECK_LABEL: &[u8] = b"xs3/key-check/v1";

impl StubKeyCheck {
    /// The `key_check` of `key` at `id` on the chain `chain_id`; `None` for a chain id that
    /// FORMAT.md §3 forbids: 1 to 50 bytes, each from 0x21 to 0x7E.
    pub fn of(chain_id: &str, id: DataKeyId, key: &[u8; 32]) -> Option<[u8; 32]> {
        let bytes = chain_id.as_bytes();
        if !(1..=50).contains(&bytes.len())
            || !bytes.iter().all(|byte| (0x21..=0x7E).contains(byte))
        {
            return None;
        }
        let mut info = KEY_CHECK_LABEL.to_vec();
        // A chain id is at most 50 bytes, so its length is one byte.
        info.push(u8::try_from(bytes.len()).ok()?);
        info.extend_from_slice(bytes);
        info.extend_from_slice(&id.bucket.get().to_be_bytes());
        info.extend_from_slice(&id.epoch.get().to_be_bytes());
        let mut check = [0; 32];
        Hkdf::<Sha256>::new(None, key)
            .expand(&info, &mut check)
            .ok()?;

        Some(check)
    }
}

impl KeyCheck for StubKeyCheck {
    fn confirms(&self, chain_id: &str, id: DataKeyId, key: &DataKey, key_check: &[u8; 32]) -> bool {
        Self::of(chain_id, id, key.as_bytes()) == Some(*key_check)
    }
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

        Self {
            keys,
            openings: BTreeMap::new(),
        }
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

    /// The same signer, answering openings of `bucket` with `script`; a bucket it was given
    /// no script for has no key that opens (`key_not_found`).
    pub fn opening(mut self, bucket: BucketId, script: ScriptedOpening) -> Self {
        self.openings.insert(bucket, script);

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

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        let script = self.openings.get(&opening.bucket).ok_or_else(|| {
            KEY_NOT_FOUND.failure(format!(
                "the signer has no key that opens the bucket {}",
                opening.bucket
            ))
        })?;
        // As the vault does, before it answers: the key of the current epoch must be the one its
        // record's key check confirms.
        let current = opening
            .records
            .iter()
            .max_by_key(|record| record.epoch)
            .and_then(|record| {
                let (_, key) = script
                    .keys
                    .iter()
                    .find(|(epoch, _)| *epoch == record.epoch)?;
                let id = DataKeyId::new(opening.bucket, Epoch::new(record.epoch).ok()?);

                Some((record, id, key))
            });
        if let Some((record, id, key)) = current {
            // The chain of the key that opens, as the vault takes it (XV-54).
            let chain_id = &script.chain_id;
            if StubKeyCheck::of(chain_id, id, key) != Some(record.key_check) {
                return Err(APPROVAL_INVALID.failure(format!(
                    "the key of epoch {} of the bucket {} is not the one its key check confirms",
                    id.epoch, opening.bucket
                )));
            }
        }

        Ok(OpenedAnswer {
            chain_id: script.chain_id.clone(),
            bucket: opening.bucket,
            keys: script
                .keys
                .iter()
                .map(|(epoch, key)| AnsweredKey {
                    epoch: *epoch,
                    key: DataKey::copy_of(key),
                })
                .collect(),
        })
    }
}
