//! The signer port of the vault xvault (decision X-26, xvault-spec XV-26): [`XvaultSigner`]
//! lists the vault's keys and asks the vault to approve, through its client [`xvault_client`],
//! over the link the host gives: the daemon `xvault serve` over a unix socket (the terminal; where
//! the socket is, the environment says, and only a host reads it, decision X-8), or the vault in
//! the app's process over the memory link (Flutter, decision X-63).
//!
//! - A key's listing is its label, its public key, the one chain it signs for
//!   ([`SignsFor::Chain`], XV-20) and, for a delegated key, its scope: its identity and the
//!   types of messages it may carry inside `MsgExec` and, with `MsgHostingExec` among them, the
//!   types its `MsgHostingExec` may execute ([`KeyInfo::delegation`], XV-58). A key
//!   whose role and scope disagree is `answer_unreadable`.
//! - An approval is checked here first, as every signer checks it
//!   ([`Approval::bytes_to_sign`]), then sent whole in one call: every key of the list with its
//!   `SignDoc`'s protobuf bytes, in the list's order (XV-63). The vault decodes, shows and signs
//!   exactly those bytes, once for the whole list. x shows no plan of the vault's approval, so it
//!   sends no plan digest. The client gives an answer only with a signature of each key, in the
//!   list's order (`answer_unreadable` otherwise), and x verifies each signature (module
//!   `answer`): x gives out no signature it did not verify.
//! - Dropping the future of [`Signer::approve`] cancels the vault's call through the client,
//!   and the vault closes its window without a consent.
//! - [`Signer::open_bucket_keys`] opens an owner bucket's wrapped keys through the client's
//!   `open_bucket_keys` (XV-54): the vault opens with a key it holds after the person consents in
//!   its window, and answers raw; x checks the opening before and the answer after, against the
//!   records' `key_check`, in [`x_ports::signer::open_bucket_keys`]. The vault's names for the
//!   records are in module `bucket_keys` only. The vault's refusals have their own list of codes
//!   ([`x_ports::signer::failures::OPEN_BUCKET_KEYS`]).
//! - A refusal of the vault keeps its code (module `codes`): the vault's own codes are those of
//!   [`x_ports::signer::failures::VAULT`], and any code outside the list is `answer_unreadable`.
//!
//! [`TwoSources`] is the terminal's signer: the vault and the localnet keys together (decision
//! X-27). [`DelegatedLabelSigner`] is the terminal's signer with `X_DELEGATED_KEY_LABEL`: the
//! vault's delegated key of that label alone (decision X-41),.

#![forbid(unsafe_code)]

mod answer;
mod bucket_keys;
mod codes;
mod delegated_label;
mod two_sources;

pub use delegated_label::DelegatedLabelSigner;
pub use two_sources::TwoSources;

use async_trait::async_trait;
use x_core::{Delegation, Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{ANSWER_UNREADABLE, KEY_NOT_FOUND};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead, SignsFor,
};
use xvault_client::{Client, Role};

use crate::answer::verified;
use crate::codes::{failure_of, open_failure_of};

/// The signer of the vault the client reaches: the daemon over its socket, or the vault of the
/// same process over the memory link.
pub struct XvaultSigner {
    client: Client,
}

impl XvaultSigner {
    /// The signer of the vault `client` reaches.
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

/// The key of the vault's listing `key`; `answer_unreadable` for a label or public key x does
/// not read, and for a delegated key without a scope or another key with one.
fn key_info(key: xvault_client::Key) -> Result<KeyInfo, Failure> {
    let unreadable = |problem: String| {
        ANSWER_UNREADABLE.failure(format!("the vault's key `{}` {problem}", key.label))
    };
    let label = KeyLabel::parse(&key.label)
        .map_err(|error| unreadable(format!("has no label of x: {error}")))?;
    let public_key = PublicKey::parse_hex(&key.public_key)
        .map_err(|error| unreadable(format!("has no public key: {error}")))?;
    let delegation = match (key.role, key.delegation) {
        (Role::Delegated, Some(delegation)) => Some(Delegation {
            identity: delegation.identity,
            messages: delegation.messages,
            hosting_exec_messages: delegation.hosting_exec_messages,
        }),
        (Role::Control | Role::Active, None) => None,
        (Role::Delegated, None) => {
            return Err(unreadable("is delegated without a scope".to_owned()));
        }
        (Role::Control | Role::Active, Some(_)) => {
            return Err(unreadable(format!(
                "has the scope of a delegated key, and its role is {:?}",
                key.role
            )));
        }
    };

    Ok(KeyInfo {
        label,
        public_key,
        signs_for: SignsFor::Chain(key.chain_id),
        delegation,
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
        let to_sign = approval.bytes_to_sign()?;
        let signers: Vec<xvault_client::Signer> = to_sign
            .iter()
            .map(|key| xvault_client::Signer {
                public_key: *key.public_key.as_bytes(),
                sign_doc: key.bytes.clone(),
            })
            .collect();

        // No plan digest: the digest the vault takes is of its own plan of the approval
        // (`vault.approvals.query.approve`), which x never shows; x's plans are x's. No job
        // cancels: x builds no `MsgRevokeDelegation` of kind JOB yet; `x jobs cancel` will pass
        // its run here (XV-68, XJ-43, xvault-spec XV-X-21).
        let answer = self
            .client
            .approve(&signers, &[], None)
            .await
            .map_err(failure_of)?;

        verified(&to_sign, &answer)
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        let records = bucket_keys::records_of(opening);
        let wrapped_keys = bucket_keys::wrapped_keys_of(opening);

        let keys = self
            .client
            .open_bucket_keys(opening.bucket.get(), &records, &wrapped_keys, None)
            .await
            .map_err(open_failure_of)?;

        Ok(bucket_keys::answer_of(keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(role: Role, delegation: Option<xvault_client::Delegation>) -> xvault_client::Key {
        xvault_client::Key {
            label: "ci-demo".to_owned(),
            public_key: "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798"
                .to_owned(),
            role,
            chain_id: "aura-local-1".to_owned(),
            delegation,
        }
    }

    fn scope() -> xvault_client::Delegation {
        xvault_client::Delegation {
            identity: "demo-7".to_owned(),
            messages: vec!["/aura.service.v1.MsgCreateService".to_owned()],
            hosting_exec_messages: Vec::new(),
            mesh: None,
        }
    }

    /// The types its `MsgHostingExec` may execute pass from the listing to the scope of x.
    #[test]
    fn a_key_s_inner_types_of_a_hosting_exec_are_its_scope() {
        let hosting = xvault_client::Delegation {
            messages: vec!["/aura.identity.v1.MsgHostingExec".to_owned()],
            hosting_exec_messages: vec!["/aura.deployment.v1beta4.MsgCreateDeployment".to_owned()],
            ..scope()
        };

        let delegated = key_info(listed(Role::Delegated, Some(hosting))).unwrap();

        assert_eq!(
            delegated.delegation.unwrap().hosting_exec_messages,
            ["/aura.deployment.v1beta4.MsgCreateDeployment"]
        );
    }

    /// A delegated key comes with its scope and every other key without one; a listing where
    /// the role and the scope disagree is `answer_unreadable`.
    #[test]
    fn a_key_s_role_and_scope_agree_or_the_answer_is_unreadable() {
        let delegated = key_info(listed(Role::Delegated, Some(scope()))).unwrap();
        assert_eq!(
            delegated.delegation,
            Some(Delegation {
                identity: "demo-7".to_owned(),
                messages: vec!["/aura.service.v1.MsgCreateService".to_owned()],
                hosting_exec_messages: Vec::new(),
            })
        );
        for role in [Role::Active, Role::Control] {
            assert_eq!(key_info(listed(role, None)).unwrap().delegation, None);
        }

        for (case, key) in [
            (
                "a delegated key without a scope",
                listed(Role::Delegated, None),
            ),
            (
                "an active key with a scope",
                listed(Role::Active, Some(scope())),
            ),
            (
                "a control key with a scope",
                listed(Role::Control, Some(scope())),
            ),
        ] {
            let refused = key_info(key).unwrap_err();

            assert_eq!(refused.code, "answer_unreadable", "{case}");
        }
    }
}
