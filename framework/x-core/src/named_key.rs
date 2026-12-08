//! The keys a call names (decision X-11): the acting key, pointed at explicitly by its label in
//! every call that signs, and every other key a field of the request of the type
//! [`KeyLabel`](crate::KeyLabel) points at. There is no default key, profile or current context.

use crate::key::{Address, KeyLabel, PublicKey};

/// A key the call names: its label for people and its public key, which identifies it. The call
/// flow resolves it through the signer port; an operation finds it in its context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedKey {
    pub label: KeyLabel,
    pub public_key: PublicKey,
}

impl NamedKey {
    /// The account address of the key.
    pub fn address(&self) -> Address {
        self.public_key.address()
    }
}
