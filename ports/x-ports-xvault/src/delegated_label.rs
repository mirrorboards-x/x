//! The signer of one delegated key of the vault by its label (decision X-41): the terminal's
//! signer when the environment gives `X_DELEGATED_KEY_LABEL`, which only the host reads
//! (decision X-8).
//!
//! - The list of keys is the vault's delegated key of that label, with its chain and its scope
//!   (decision X-29), and no other key of the vault: no active key, no control key, no other
//!   delegated key.
//! - A label that is no delegated key of the vault ends every call of the port with
//!   `key_not_found`: a label no key has, the label of a key that is no delegated key, a label of
//!   the wrong shape and the empty label, which is a mistake and never a silent fall back to the
//!   whole vault.
//! - An approval that names another key than that one is `key_not_found`, before the vault is
//!   asked. The approval of the key itself goes to the vault whole, as the vault's signer sends it
//!   (decision X-26), and the vault signs without a window only a transaction of the shape of
//!   XV-61, and refuses any other with its own code.
//! - The key opens no key of a bucket: that opening is the vault's through its own keys, and this
//!   signer refuses it with `key_not_found`.
//!
//! Both variables set, the file's (decision X-32) and the label's, is no business of a signer:
//! the host refuses every call with `delegated_key_source_ambiguous` before the flow runs.

use async_trait::async_trait;
use x_core::{Failure, KeyLabel};
use x_ports::signer::failures::KEY_NOT_FOUND;
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead,
};

use crate::XvaultSigner;

/// The vault's delegated key of one label, as the terminal's only key.
pub struct DelegatedLabelSigner {
    vault: XvaultSigner,
    label: String,
}

impl DelegatedLabelSigner {
    /// The signer of the delegated key `label` of the vault `vault` holds. The label is the
    /// variable's text, whatever it is: a text that is no delegated key's label makes every call
    /// `key_not_found`.
    pub fn new(vault: XvaultSigner, label: String) -> Self {
        Self { vault, label }
    }

    /// The vault's delegated key of the label, as the vault lists it.
    async fn own_key(&self) -> Result<KeyInfo, Failure> {
        self.vault
            .keys()
            .await?
            .into_iter()
            .find(|key| key.label.as_str() == self.label && key.delegation.is_some())
            .ok_or_else(|| {
                KEY_NOT_FOUND.failure(format!(
                    "the vault holds no delegated key labelled `{}`, which X_DELEGATED_KEY_LABEL \
                     names; `xvault key list` lists its keys",
                    self.label
                ))
            })
    }
}

#[async_trait(?Send)]
impl SignerRead for DelegatedLabelSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        Ok(vec![self.own_key().await?])
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let own = self.own_key().await?;
        if &own.label != label {
            return Err(KEY_NOT_FOUND.failure(format!(
                "this x signs with the vault's delegated key `{}` of X_DELEGATED_KEY_LABEL alone, \
                 and no key is `{label}`",
                own.label
            )));
        }

        Ok(own)
    }
}

#[async_trait(?Send)]
impl Signer for DelegatedLabelSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let own = self.own_key().await?;
        let to_sign = approval.bytes_to_sign()?;
        if let Some(other) = to_sign
            .iter()
            .find(|to_sign| to_sign.public_key != own.public_key)
        {
            return Err(KEY_NOT_FOUND.failure(format!(
                "this x signs with the vault's delegated key `{}` alone, and the approval names \
                 the key {}",
                own.label, other.public_key
            )));
        }

        self.vault.approve(approval).await
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        let own = self.own_key().await?;

        Err(KEY_NOT_FOUND.failure(format!(
            "this x signs with the vault's delegated key `{}` alone, and that key opens no key of \
             the bucket {}",
            own.label, opening.bucket
        )))
    }
}
