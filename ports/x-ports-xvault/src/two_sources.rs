//! The terminal's two sources of keys (decision X-27): the vault and one other signer, the
//! localnet keys, as one signer.
//!
//! - The keys are the union of both sources.
//! - A label both hold is `key_label_ambiguous`, which names both sources; so is a public key
//!   both hold. x picks neither.
//! - A vault that is `vault_absent` or `daemon_not_running` gives no keys, so the localnet keys
//!   work without a daemon; then a label or public key neither holds is `key_not_found`, whose
//!   message says the vault was not asked and why.
//! - Every other refusal of the vault ends the call: `vault_locked` with a message that says to
//!   run `xvault unlock`.
//! - An approval goes to the source that holds the keys of its signers; a list with keys of both
//!   sources is two approvals of the one transaction, the vault's first, then the other
//!   source's, each with that source's keys in the list's order, and the signatures come back in
//!   the list's order. The vault shows the other source's keys as the transaction's other
//!   signers (XV-63). Every key is found in its source before either is asked, and a refusal of
//!   either ends the approval without a signature.
//!
//! - An opening of a bucket's keys goes to the vault: the localnet keys open none, so the vault's
//!   refusals, `vault_absent` and `daemon_not_running` too, are the answer.
//!
//! The two sources do not look at networks: the call flow refuses a key whose listing does not
//! sign for the call's chain (`signs_for`), and each source refuses its own.

use std::rc::Rc;

use async_trait::async_trait;
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{
    DAEMON_NOT_RUNNING, KEY_LABEL_AMBIGUOUS, KEY_NOT_FOUND, VAULT_ABSENT, VAULT_LOCKED,
};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead,
};

use crate::XvaultSigner;

/// The vault and another signer, as one.
pub struct TwoSources {
    vault: XvaultSigner,
    other: Rc<dyn Signer>,
    other_name: &'static str,
}

/// What the vault gives the union.
enum VaultKeys {
    /// Its keys.
    Listed(Vec<KeyInfo>),
    /// No keys, because no vault or no daemon answers: the vault's refusal.
    Unasked(Failure),
}

impl VaultKeys {
    fn holding(&self, wanted: impl Fn(&KeyInfo) -> bool) -> Option<KeyInfo> {
        match self {
            Self::Listed(keys) => keys.iter().find(|key| wanted(key)).cloned(),
            Self::Unasked(_) => None,
        }
    }
}

impl TwoSources {
    /// The vault `vault` beside the signer `other`, which messages call `other_name`, e.g.
    /// `the localnet keys`.
    pub fn new(vault: XvaultSigner, other: Rc<dyn Signer>, other_name: &'static str) -> Self {
        Self {
            vault,
            other,
            other_name,
        }
    }

    /// The vault's keys under the rules of the two sources.
    async fn vault_keys(&self) -> Result<VaultKeys, Failure> {
        match self.vault.keys().await {
            Ok(keys) => Ok(VaultKeys::Listed(keys)),
            Err(failure)
                if failure.code == VAULT_ABSENT.code || failure.code == DAEMON_NOT_RUNNING.code =>
            {
                Ok(VaultKeys::Unasked(failure))
            }
            Err(failure) if failure.code == VAULT_LOCKED.code => {
                Err(VAULT_LOCKED.failure(format!(
                    "the vault is locked, so x cannot tell which keys it holds: run `xvault \
                     unlock`, then run the command again ({})",
                    failure.message
                )))
            }
            Err(failure) => Err(failure),
        }
    }

    /// `key_not_found` for `what`, which neither source holds.
    fn not_found(&self, what: &str, vault: &VaultKeys) -> Failure {
        let other = self.other_name;
        let message = match vault {
            VaultKeys::Listed(_) => {
                format!("no key is {what}: neither {other} nor the vault holds one")
            }
            VaultKeys::Unasked(failure) if failure.code == DAEMON_NOT_RUNNING.code => format!(
                "no key is {what}: {other} hold none, and x did not ask the vault because no \
                 vault daemon answers ({})",
                failure.message
            ),
            VaultKeys::Unasked(failure) => format!(
                "no key is {what}: {other} hold none, and x did not ask the vault because this \
                 device keeps none ({})",
                failure.message
            ),
        };

        KEY_NOT_FOUND.failure(message)
    }

    /// `key_label_ambiguous` for `what`, which both sources hold.
    fn ambiguous(&self, what: &str, in_vault: &KeyInfo, in_other: &KeyInfo) -> Failure {
        KEY_LABEL_AMBIGUOUS.failure(format!(
            "both the vault and {} hold a key {what}: the vault's `{}` ({}) and {}'s `{}` ({}); \
             x picks neither, so remove or rename one of them",
            self.other_name,
            in_vault.label,
            in_vault.public_key,
            self.other_name,
            in_other.label,
            in_other.public_key
        ))
    }
}

/// The key of `public_key` among `keys`.
fn holding_public_key(keys: &[KeyInfo], public_key: &PublicKey) -> Option<KeyInfo> {
    keys.iter()
        .find(|key| &key.public_key == public_key)
        .cloned()
}

#[async_trait(?Send)]
impl SignerRead for TwoSources {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        let vault = self.vault_keys().await?;
        let mut keys = self.other.keys().await?;
        if let VaultKeys::Listed(listed) = vault {
            keys.extend(listed);
        }
        keys.sort_by(|left, right| left.label.cmp(&right.label));

        Ok(keys)
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        let vault = self.vault_keys().await?;
        let in_vault = vault.holding(|key| &key.label == label);
        let in_other = match self.other.key(label).await {
            Ok(key) => Some(key),
            Err(failure) if failure.code == KEY_NOT_FOUND.code => None,
            Err(failure) => return Err(failure),
        };

        let what = format!("labelled `{label}`");
        match (in_vault, in_other) {
            (Some(in_vault), Some(in_other)) => Err(self.ambiguous(&what, &in_vault, &in_other)),
            (Some(key), None) | (None, Some(key)) => Ok(key),
            (None, None) => Err(self.not_found(&what, &vault)),
        }
    }
}

#[async_trait(?Send)]
impl Signer for TwoSources {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        approval.bytes_to_sign()?;
        let Approval::Transaction { signers } = approval;
        let order: Vec<PublicKey> = signers.iter().map(|signer| signer.public_key).collect();

        let vault = self.vault_keys().await?;
        let other_keys = self.other.keys().await?;
        let mut of_the_vault = Vec::new();
        let mut of_the_other = Vec::new();
        for signer in signers {
            let public_key = signer.public_key;
            let in_vault = vault.holding(|key| key.public_key == public_key);
            let in_other = holding_public_key(&other_keys, &public_key);

            let what = format!("of the public key {public_key}");
            match (in_vault, in_other) {
                (Some(in_vault), Some(in_other)) => {
                    return Err(self.ambiguous(&what, &in_vault, &in_other));
                }
                (Some(_), None) => of_the_vault.push(signer),
                (None, Some(_)) => of_the_other.push(signer),
                (None, None) => return Err(self.not_found(&what, &vault)),
            }
        }

        let mut signatures = Vec::new();
        if !of_the_vault.is_empty() {
            let approval = Approval::Transaction {
                signers: of_the_vault,
            };
            signatures.extend(self.vault.approve(approval).await?.signatures);
        }
        if !of_the_other.is_empty() {
            let approval = Approval::Transaction {
                signers: of_the_other,
            };
            signatures.extend(self.other.approve(approval).await?.signatures);
        }
        signatures.sort_by_key(|signed| {
            order
                .iter()
                .position(|public_key| *public_key == signed.public_key)
        });

        Ok(Approved { signatures })
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        self.vault.open_bucket_keys(opening).await
    }
}
