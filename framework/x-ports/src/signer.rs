//! The signer port (decision X-12): the keys a host holds, and approvals from a closed list.
//!
//! [`SignerRead`] lists keys and finds one by its label; queries get it. [`Signer`] extends it
//! with [`Signer::approve`], which only a command gets. The port approves only a thing of the
//! closed type [`Approval`]: it never signs bare bytes or a digest given from outside and never
//! gives out a private key. A signature is secp256k1 over the SHA-256 of the `SignDoc` bytes,
//! deterministic (RFC 6979), 64 bytes `r || s` with a low `s`.
//!
//! The port finds a key by its public key; a label only lets a person point at it. A signer may
//! hold two labels, but never two keys with one public key. The port's failures are in
//! [`failures`]; [`NoSigner`] is the signer of a host that holds no key.

pub mod failures;
mod no_signer;

pub use no_signer::NoSigner;

use std::fmt;

use async_trait::async_trait;
use aura_chain_sdk::cosmos::tx::v1beta1::SignDoc;
use prost::Message as _;
use x_core::{Failure, KeyLabel, PublicKey};

/// A key the signer holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub label: KeyLabel,
    pub public_key: PublicKey,
}

/// What a signer may approve: the closed list. New approvals join by decision.
#[derive(Debug, Clone, PartialEq)]
pub enum Approval {
    /// A transaction for the chain `chain_id`, signed by the key `public_key`, in
    /// `SIGN_MODE_DIRECT`.
    Transaction {
        public_key: PublicKey,
        chain_id: String,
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

    /// The bytes the signature covers (through their SHA-256): the `SignDoc`'s protobuf.
    pub fn signed_bytes(&self) -> Vec<u8> {
        match self {
            Self::Transaction { sign_doc, .. } => sign_doc.encode_to_vec(),
        }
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
    /// Approves `approval` with the key of its public key; `key_not_found` when the signer holds
    /// no such key.
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure>;
}
