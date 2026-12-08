//! The acting key of a call (decision X-11): the key pointed at explicitly, by its label, in
//! every call that signs. There is no default key, profile or current context.

use crate::key::{Address, KeyLabel, PublicKey};

/// The key a call acts with: its label for people and its public key, which identifies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub label: KeyLabel,
    pub public_key: PublicKey,
}

impl Actor {
    /// The account address of the acting key.
    pub fn address(&self) -> Address {
        self.public_key.address()
    }
}
