//! The signer of an `x` built without a signer: it holds no key. The skeleton's only signer is
//! the localnet keys (cargo feature `localnet-keys`); the vault comes later as another signer.

use async_trait::async_trait;
use x_core::{Failure, KeyLabel};
use x_ports::signer::failures::KEY_NOT_FOUND;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};

/// A signer that holds no key.
pub struct NoSigner;

#[async_trait(?Send)]
impl SignerRead for NoSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(Vec::new())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "this x holds no key, so it has no `{label}`; the localnet keys come with the cargo \
             feature localnet-keys"
        )))
    }
}

#[async_trait(?Send)]
impl Signer for NoSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "this x holds no key, so it has no {}",
            approval.public_key()
        )))
    }
}
