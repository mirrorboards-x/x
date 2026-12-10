//! The signer port of the vault xvault (decision X-26, xvault-spec XV-26): [`XvaultSigner`]
//! lists the vault's keys and asks the vault to approve, through the daemon `xvault serve` and
//! its client [`xvault_client`], over a unix socket. The host gives the client: where the socket
//! is, the environment says, and only a host reads it (decision X-8).
//!
//! - A key's listing is its label, its public key and the one chain it signs for
//!   ([`SignsFor::Chain`], XV-20).
//! - An approval is checked here first, as every signer checks it
//!   ([`Approval::bytes_to_sign`]), then sent as the `SignDoc`'s protobuf bytes and the public
//!   key; the vault decodes, shows and signs exactly those bytes. Its answer is verified (module
//!   `answer`): x gives out no signature it did not verify. The vault's protocol approves one key
//!   per call, so an approval of several keys is `approval_invalid` before the vault is asked;
//!   no key of the vault is listed as delegated.
//! - Dropping the future of [`Signer::approve`] cancels the vault's call through the client,
//!   and the vault closes its window without a consent.
//! - A refusal of the vault keeps its code (module `codes`): the vault's own codes are those of
//!   [`x_ports::signer::failures::VAULT`], and any code outside the list is `answer_unreadable`.
//!
//! [`TwoSources`] is the terminal's signer: the vault and the localnet keys together (decision
//! X-27).

#![forbid(unsafe_code)]

mod answer;
mod codes;
mod two_sources;

pub use two_sources::TwoSources;

use async_trait::async_trait;
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{ANSWER_UNREADABLE, APPROVAL_INVALID, KEY_NOT_FOUND};
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead, SignsFor};
use xvault_client::Client;

use crate::answer::verified;
use crate::codes::failure_of;

/// The signer of the vault whose daemon answers the client's socket.
pub struct XvaultSigner {
    client: Client,
}

impl XvaultSigner {
    /// The signer of the daemon `client` reaches.
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

/// The key of the vault's listing `key`; `answer_unreadable` for a label or public key x does
/// not read.
fn key_info(key: xvault_client::Key) -> Result<KeyInfo, Failure> {
    let unreadable = |problem: String| {
        ANSWER_UNREADABLE.failure(format!("the vault's key `{}` {problem}", key.label))
    };
    let label = KeyLabel::parse(&key.label)
        .map_err(|error| unreadable(format!("has no label of x: {error}")))?;
    let public_key = PublicKey::parse_hex(&key.public_key)
        .map_err(|error| unreadable(format!("has no public key: {error}")))?;

    Ok(KeyInfo {
        label,
        public_key,
        signs_for: SignsFor::Chain(key.chain_id),
        delegation: None,
    })
}

#[async_trait(?Send)]
impl SignerRead for XvaultSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        let mut keys = self
            .client
            .keys()
            .await
            .map_err(failure_of)?
            .into_iter()
            .map(key_info)
            .collect::<Result<Vec<_>, _>>()?;
        keys.sort_by(|left, right| left.label.cmp(&right.label));

        Ok(keys)
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.keys()
            .await?
            .into_iter()
            .find(|key| &key.label == label)
            .ok_or_else(|| {
                KEY_NOT_FOUND.failure(format!(
                    "the vault holds no key labelled `{label}`; `xvault key list` lists its keys"
                ))
            })
    }
}

#[async_trait(?Send)]
impl Signer for XvaultSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let [to_sign] = approval
            .bytes_to_sign()?
            .try_into()
            .map_err(|keys: Vec<_>| {
                APPROVAL_INVALID.failure(format!(
                    "the vault approves one key per transaction, and the transaction names {} \
                     signers; nothing was signed",
                    keys.len()
                ))
            })?;

        let answer = self
            .client
            .approve(to_sign.public_key.as_bytes(), &to_sign.bytes)
            .await
            .map_err(failure_of)?;

        verified(&to_sign.public_key, &to_sign.bytes, &answer)
    }
}
