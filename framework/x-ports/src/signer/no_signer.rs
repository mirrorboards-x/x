//! The signer of a host that holds no key: the browser and Flutter until the vault reaches
//! them, and the terminal's command line, built before any key is asked for. It lists no key and
//! refuses every label and approval with `key_not_found`, so a query runs and a command that
//! acts with a key ends before anything is signed.

use async_trait::async_trait;
use x_core::{Failure, KeyLabel};

use crate::signer::failures::KEY_NOT_FOUND;
use crate::signer::{Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead};

/// A signer that holds no key.
pub struct NoSigner;

#[async_trait(?Send)]
impl SignerRead for NoSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(Vec::new())
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "this x holds no key, so it has no `{label}`; only the terminal signs yet, with the \
             vault xvault"
        )))
    }
}

#[async_trait(?Send)]
impl Signer for NoSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        approval.bytes_to_sign()?;
        let keys: Vec<String> = approval
            .public_keys()
            .iter()
            .map(ToString::to_string)
            .collect();

        Err(KEY_NOT_FOUND.failure(format!(
            "this x holds no key, so it has none of {}",
            keys.join(", ")
        )))
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        Err(KEY_NOT_FOUND.failure(format!(
            "this x holds no key, so it opens no key of the bucket {}",
            opening.bucket
        )))
    }
}
