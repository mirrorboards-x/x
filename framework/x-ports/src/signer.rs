//! The signer port (decision X-12): the keys a host holds, and approvals from a closed list.
//!
//! [`SignerRead`] lists keys and finds one by its label; queries get it. [`Signer`] extends it
//! with [`Signer::approve`], which only a command gets. The port approves only a thing of the
//! closed type [`Approval`]: it never signs bare bytes or a digest given from outside and never
//! gives out a private key. A signature is secp256k1 over the SHA-256 of the `SignDoc` bytes,
//! deterministic (RFC 6979), 64 bytes `r || s` with a low `s`.
//!
//! A transaction has one signer or several (decision X-28), each over its own `SignDoc`: the
//! same body, auth info and chain, its own account number. A signer signs only what it checked:
//! [`Approval::bytes_to_sign`] gives the bytes of each key only after it checked the whole list:
//! not empty, no key twice, one body, auth info and chain, and every key one of the auth info's
//! signers in `SIGN_MODE_DIRECT`. The chain a signer may refuse is each `SignDoc`'s own
//! `chain_id`, so nothing outside the signed bytes decides what is signed. A signer approves the
//! whole list or nothing: when it lacks one key, or one key refuses, no signature comes back.
//!
//! The port finds a key by its public key; a label only lets a person point at it. A signer may
//! hold two labels, but never two keys with one public key. A key's listing says where it signs
//! ([`SignsFor`]), and its approval refuses every other chain with `key_for_another_chain`, so
//! the call flow refuses a key for another chain before anything is sent. A delegated key's
//! listing carries its scope ([`KeyInfo::delegation`], decision X-29). The port's failures are
//! in [`failures`]; [`NoSigner`] is the signer of a host that holds no key.
//!
//! Beside approvals the port has one more call, [`Signer::open_bucket_keys`], which opens the
//! epoch keys of an owner bucket and gives data keys, not a signature, so it is no approval and
//! has its own closed list of codes ([`failures::OPEN_BUCKET_KEYS`], module [`bucket_keys`]).

pub mod bucket_keys;
pub mod failures;
mod no_signer;

pub use bucket_keys::{BucketOpening, KeyCheck, OpenedAnswer, OpenedKeys, open_bucket_keys};
pub use no_signer::NoSigner;

use std::collections::BTreeSet;
use std::fmt;

use async_trait::async_trait;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, SignDoc};
use prost::{Message as _, Name as _};
use x_core::{Delegation, Failure, KeyLabel, Network, NetworkKind, PublicKey};

use self::failures::APPROVAL_INVALID;

/// A key the signer holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub label: KeyLabel,
    pub public_key: PublicKey,
    /// Where the key signs; its approval for any other chain is `key_for_another_chain`.
    pub signs_for: SignsFor,
    /// The scope of a delegated key (decision X-29); `None` for any other key.
    pub delegation: Option<Delegation>,
}

/// Where a key signs, as the signer knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignsFor {
    /// Every chain.
    EveryChain,
    /// Only the chains of networks of the kind `local`: the localnet keys (decision X-13).
    LocalNetworks,
    /// Only the chain of this id: a vault's key, bound to the chain it was made for (XV-20).
    Chain(String),
}

impl SignsFor {
    /// Whether the key signs for the chain of `network`.
    pub fn admits(&self, network: &Network) -> bool {
        self.admits_chain(&network.chain_id, network.kind == NetworkKind::Local)
    }

    /// Whether the key signs for the chain `chain_id`, the chain of a network of the kind
    /// `local` when `is_local`.
    pub fn admits_chain(&self, chain_id: &str, is_local: bool) -> bool {
        match self {
            Self::EveryChain => true,
            Self::LocalNetworks => is_local,
            Self::Chain(bound) => bound == chain_id,
        }
    }

    /// The chains, as a refusal names them.
    pub fn describe(&self) -> String {
        match self {
            Self::EveryChain => "every chain".to_owned(),
            Self::LocalNetworks => "the chains of local networks only".to_owned(),
            Self::Chain(chain_id) => format!("the chain {chain_id} only"),
        }
    }
}

/// What a signer may approve: the closed list. New approvals join by decision.
#[derive(Debug, Clone, PartialEq)]
pub enum Approval {
    /// One transaction, signed by each key of `signers` over its own `SignDoc` in
    /// `SIGN_MODE_DIRECT`: the same body, auth info and chain, the account number of that key.
    /// The chain is their `chain_id`.
    Transaction { signers: Vec<TransactionSigner> },
}

/// One key of a transaction and the `SignDoc` it signs.
#[derive(Debug, Clone, PartialEq)]
pub struct TransactionSigner {
    pub public_key: PublicKey,
    pub sign_doc: SignDoc,
}

/// What one key of an approval signs, once the approval checked: the chain its `SignDoc` names,
/// which the key may refuse, and the `SignDoc`'s protobuf, whose SHA-256 the signature covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytesToSign {
    pub public_key: PublicKey,
    pub chain_id: String,
    pub bytes: Vec<u8>,
}

impl Approval {
    /// The keys the approval asks for, in its order.
    pub fn public_keys(&self) -> Vec<PublicKey> {
        match self {
            Self::Transaction { signers } => {
                signers.iter().map(|signer| signer.public_key).collect()
            }
        }
    }

    /// What each key signs, in the approval's order, once the approval is checked:
    /// `approval_invalid` when the list of signers is empty or names one key twice, when their
    /// `SignDoc`s differ in `body_bytes`, `auth_info_bytes` or `chain_id`, when the auth info
    /// does not decode, and when a key is not one of the auth info's signers: a secp256k1 key in
    /// `SIGN_MODE_DIRECT`. Every signer takes the bytes from here, and nowhere else.
    pub fn bytes_to_sign(&self) -> Result<Vec<BytesToSign>, Failure> {
        let Self::Transaction { signers } = self;
        let invalid = |problem: String| {
            APPROVAL_INVALID.failure(format!("the transaction is not one to approve: {problem}"))
        };

        let [first, others @ ..] = signers.as_slice() else {
            return Err(invalid("it names no signer".to_owned()));
        };
        let mut seen = BTreeSet::new();
        for signer in signers {
            if !seen.insert(signer.public_key) {
                return Err(invalid(format!(
                    "it names the key {} twice",
                    signer.public_key
                )));
            }
        }
        for signer in others {
            let differs = [
                (
                    "body",
                    signer.sign_doc.body_bytes != first.sign_doc.body_bytes,
                ),
                (
                    "auth info",
                    signer.sign_doc.auth_info_bytes != first.sign_doc.auth_info_bytes,
                ),
                ("chain", signer.sign_doc.chain_id != first.sign_doc.chain_id),
            ];
            if let Some((part, _)) = differs.iter().find(|(_, differs)| *differs) {
                return Err(invalid(format!(
                    "the SignDoc of {} has another {part} than the SignDoc of {}",
                    signer.public_key, first.public_key
                )));
            }
        }

        let auth_info = AuthInfo::decode(first.sign_doc.auth_info_bytes.as_ref())
            .map_err(|error| invalid(format!("its auth info is no AuthInfo: {error}")))?;
        let direct = Some(Sum::Single(Single {
            mode: SignMode::Direct as i32,
        }));
        let direct_signers: Vec<PublicKey> = auth_info
            .signer_infos
            .iter()
            .filter(|signer_info| {
                signer_info
                    .mode_info
                    .as_ref()
                    .and_then(|mode_info| mode_info.sum.clone())
                    == direct
            })
            .filter_map(|signer_info| {
                signer_info
                    .public_key
                    .as_ref()
                    .filter(|key| key.type_url == PubKey::type_url())
                    .and_then(|key| PubKey::decode(key.value.as_ref()).ok())
                    .and_then(|key| PublicKey::from_bytes(&key.key).ok())
            })
            .collect();
        if let Some(signer) = signers
            .iter()
            .find(|signer| !direct_signers.contains(&signer.public_key))
        {
            return Err(invalid(format!(
                "the key {} is not one of its auth info's signers, a secp256k1 key in \
                 SIGN_MODE_DIRECT",
                signer.public_key
            )));
        }

        Ok(signers
            .iter()
            .map(|signer| BytesToSign {
                public_key: signer.public_key,
                chain_id: signer.sign_doc.chain_id.clone(),
                bytes: signer.sign_doc.encode_to_vec(),
            })
            .collect())
    }
}

/// A secp256k1 signature: 64 bytes, `r || s`, with a low `s`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature(pub [u8; 64]);

impl fmt::Debug for Signature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Signature({})", hex::encode(self.0))
    }
}

/// An approval given: the signatures, one for each key of the approval, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    pub signatures: Vec<Signed>,
}

/// The signature of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signed {
    pub public_key: PublicKey,
    pub signature: Signature,
}

#[async_trait(?Send)]
pub trait SignerRead {
    /// Every key, in the order of their labels.
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure>;

    /// The key labelled `label`; `key_not_found` when there is none.
    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure>;
}

#[async_trait(?Send)]
pub trait Signer: SignerRead {
    /// Approves `approval` with the key of each of its public keys, all of them or none:
    /// `approval_invalid` for an approval that does not check ([`Approval::bytes_to_sign`]),
    /// `key_not_found` when the signer does not hold one of the keys, `key_for_another_chain` when
    /// one key signs for another chain; then no signature comes back. The signatures come back in
    /// the approval's order.
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure>;

    /// Opens the epoch keys of the owner bucket of `opening`, with a key of the signer's own, and
    /// answers, raw, with the chain of the key that opened and the key of every epoch the links
    /// of `previous` reach, from the current epoch down. The opening arrives checked
    /// ([`BucketOpening::check`]) and the answer leaves checked: callers use the function
    /// [`open_bucket_keys`], which checks both and takes the caller's [`KeyCheck`], and a signer
    /// neither checks the opening again nor sees the check. A signer that has no key that opens,
    /// or no keys of buckets, refuses with `key_not_found`; one that finds the key of the current
    /// epoch not the one its record confirms, `approval_invalid`, as the vault does. The codes
    /// are those of [`failures::OPEN_BUCKET_KEYS`] and no others.
    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure>;
}
