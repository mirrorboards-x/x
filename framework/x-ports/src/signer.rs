//! The signer port (decision X-12): the keys a host holds, and approvals from a closed list.
//!
//! [`SignerRead`] lists keys and finds one by its label; queries get it. [`Signer`] extends it
//! with [`Signer::approve`], which only a command gets. The port approves only a thing of the
//! closed type [`Approval`]: it never signs bare bytes or a digest given from outside and never
//! gives out a private key. A signature is secp256k1 over the SHA-256 of the `SignDoc` bytes,
//! deterministic (RFC 6979), 64 bytes `r || s` with a low `s`.
//!
//! A signer signs only what it checked: [`Approval::bytes_to_sign`] gives the bytes only after
//! it checked that the `SignDoc` names the approving key as its one signer in
//! `SIGN_MODE_DIRECT`, and the chain a signer may refuse is the `SignDoc`'s own `chain_id`
//! ([`Approval::chain_id`]), so nothing outside the signed bytes decides what is signed.
//!
//! The port finds a key by its public key; a label only lets a person point at it. A signer may
//! hold two labels, but never two keys with one public key. A key's listing says where it signs
//! ([`SignsFor`]), and its approval refuses every other chain with `key_for_another_chain`, so
//! the call flow refuses a key for another chain before anything is sent. The port's failures
//! are in [`failures`]; [`NoSigner`] is the signer of a host that holds no key.

pub mod failures;
mod no_signer;

pub use no_signer::NoSigner;

use std::fmt;

use async_trait::async_trait;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, SignDoc};
use prost::{Message as _, Name as _};
use x_core::{Failure, KeyLabel, Network, NetworkKind, PublicKey};

use self::failures::APPROVAL_INVALID;

/// A key the signer holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub label: KeyLabel,
    pub public_key: PublicKey,
    /// Where the key signs; its approval for any other chain is `key_for_another_chain`.
    pub signs_for: SignsFor,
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

    /// The binding's name, as `x key list` shows it: `every_chain`, `local_networks` or
    /// `chain`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::EveryChain => "every_chain",
            Self::LocalNetworks => "local_networks",
            Self::Chain(_) => "chain",
        }
    }

    /// The one chain a key bound to one chain signs for; `None` for the other bindings.
    pub fn chain_id(&self) -> Option<&str> {
        match self {
            Self::Chain(chain_id) => Some(chain_id),
            Self::EveryChain | Self::LocalNetworks => None,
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
    /// A transaction signed by the key `public_key` in `SIGN_MODE_DIRECT`: the `SignDoc` names
    /// the chain in its `chain_id` and the key, alone, in its auth info.
    Transaction {
        public_key: PublicKey,
        sign_doc: SignDoc,
    },
}

impl Approval {
    /// The key the approval asks for.
    pub fn public_key(&self) -> &PublicKey {
        match self {
            Self::Transaction { public_key, .. } => public_key,
        }
    }

    /// The chain the approval signs for: the `SignDoc`'s own `chain_id`.
    pub fn chain_id(&self) -> &str {
        match self {
            Self::Transaction { sign_doc, .. } => &sign_doc.chain_id,
        }
    }

    /// The bytes the signature covers (through their SHA-256), the `SignDoc`'s protobuf, once
    /// the approval is checked: `approval_invalid` unless the `SignDoc`'s auth info decodes and
    /// has exactly one signer info, whose public key is the secp256k1 key `public_key` and
    /// whose mode is `SIGN_MODE_DIRECT`. Every signer takes the bytes from here, and nowhere
    /// else.
    pub fn bytes_to_sign(&self) -> Result<Vec<u8>, Failure> {
        let Self::Transaction {
            public_key,
            sign_doc,
        } = self;
        let invalid = |problem: String| {
            APPROVAL_INVALID.failure(format!("the SignDoc is not one to approve: {problem}"))
        };

        let auth_info = AuthInfo::decode(sign_doc.auth_info_bytes.as_ref())
            .map_err(|error| invalid(format!("its auth info is no AuthInfo: {error}")))?;
        let [signer_info] = auth_info.signer_infos.as_slice() else {
            return Err(invalid(format!(
                "its auth info names {} signers, not one",
                auth_info.signer_infos.len()
            )));
        };

        let named_key = signer_info
            .public_key
            .as_ref()
            .filter(|key| key.type_url == PubKey::type_url())
            .and_then(|key| PubKey::decode(key.value.as_ref()).ok())
            .and_then(|key| PublicKey::from_bytes(&key.key).ok());
        if named_key.as_ref() != Some(public_key) {
            return Err(invalid(format!(
                "its signer is not the approving key {public_key}"
            )));
        }

        let direct = Some(Sum::Single(Single {
            mode: SignMode::Direct as i32,
        }));
        let mode = signer_info
            .mode_info
            .as_ref()
            .and_then(|mode_info| mode_info.sum.clone());
        if mode != direct {
            return Err(invalid(
                "its signer signs in another mode than SIGN_MODE_DIRECT".to_owned(),
            ));
        }

        Ok(sign_doc.encode_to_vec())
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

/// An approval given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    pub signature: Signature,
    pub public_key: PublicKey,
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
    /// Approves `approval` with the key of its public key: `approval_invalid` for an approval
    /// that does not check ([`Approval::bytes_to_sign`]), `key_not_found` when the signer holds
    /// no such key.
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure>;
}
