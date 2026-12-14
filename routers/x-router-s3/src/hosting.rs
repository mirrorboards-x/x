//! The hosting account that pays for a bucket and the grant that lets the acting key spend from
//! it (aura-spec ID-73, ID-74, ID-80; `xs3-spec` XS-59). `MsgHostingExec` is signed by the
//! current active key of the organization's top-level identity, also through `authz`: an
//! identity in the organization's space creates a bucket and declares its replicas only with the
//! grant of that key.

use aura_chain_sdk::aura::identity::v1::{
    HostingExecAuthorization, Identity, MsgHostingExec, MsgHostingExecResponse,
};
use aura_chain_sdk::cosmos::authz::v1beta1::{MsgExec, MsgExecResponse};
use prost::{Message, Name};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::grants::hosting_exec_type_url;
use x_ports::chain::identity::hosting_account;
use x_ports::chain::{ChainRead, Submitted, TxMessage};
use x_ports::clock::UnixTime;

use crate::gas::Path;

/// Whether the grant ending at `a` lasts longer than the one ending at `b`; `None` never ends.
fn outlasts(a: Option<UnixTime>, b: Option<UnixTime>) -> bool {
    match (a, b) {
        (None, Some(_)) => true,
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Whether the acting key may send `MsgHostingExec` for the organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3HostingGrant)]
#[serde(rename_all = "snake_case")]
pub enum GrantState {
    /// The acting key is the active key of the organization's top-level identity: it signs
    /// `MsgHostingExec` itself.
    NotNeeded,
    /// The organization's active key granted `MsgHostingExec` to the acting key, for every type
    /// the steps of `mb` that are left run, and the grant is in force.
    Present,
    /// No such grant is in force, or its list of types lacks some of those the steps of `mb` that
    /// are left run: the chain refuses the transaction, so the grant comes first.
    Missing,
}

/// The hosting account of the bucket's organization and the grant that opens it to the acting
/// key.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Hosting)]
pub struct Hosting {
    /// The hosting account, `aura1…`, which pays the deposit and the reserves (XS-59).
    pub account: String,
    /// The organization's active key, `aura1…`, which signs `MsgHostingExec` or grants it.
    pub signer: String,
    pub grant: GrantState,
    /// The types of messages the steps of `mb` that are left run inside `MsgHostingExec` that the
    /// grant does not cover; empty unless the grant is missing.
    pub lacking: Vec<String>,
    /// The identifier of the organization's top-level identity, which `MsgHostingExec` names.
    #[serde(skip)]
    organization_id: u64,
    /// Whether the acting key is a delegated key, whose transaction the chain port wraps in its
    /// own `MsgExec` (decision X-29).
    #[serde(skip)]
    delegated: bool,
    /// The acting key's own address, the grantee of the grant.
    #[serde(skip)]
    key: Address,
    /// When the grant in force ends; `None` for one that does not, and for no grant.
    #[serde(skip)]
    expires: Option<UnixTime>,
}

impl Hosting {
    /// The hosting account of `organization`, a top-level identity, and the state of the grant
    /// to `acting`, the address of the key that signs, at the time of the chain's last block;
    /// `delegated` for a delegated key; `needed` are the types of messages the grant must cover.
    pub async fn read(
        chain: &ChainRead,
        organization: &Identity,
        acting: &Address,
        delegated: bool,
        needed: Vec<String>,
    ) -> Result<Self, Failure> {
        let account = hosting_account(organization.id).to_string();
        let (grant, lacking, expires) = if organization.active_key == acting.as_str() {
            (GrantState::NotNeeded, Vec::new(), None)
        } else {
            let now = chain.last_block_time().await?;
            let grants = chain
                .grants_of_grantee(acting)
                .await
                .map_err(Failure::from)?;
            let mut fewest: Option<(Vec<String>, Option<UnixTime>)> = None;

            for grant in grants.iter().filter(|grant| {
                grant.granter.as_str() == organization.active_key
                    && grant.message.as_deref() == Some(hosting_exec_type_url().as_str())
                    && grant.expiration.is_none_or(|until| until > now)
            }) {
                let lacking: Vec<String> =
                    if grant.authorization.type_url == HostingExecAuthorization::type_url() {
                        // A grant of the type that the chain gave and x cannot decode is no grant
                        // to default over.
                        let listed = grant.hosting_exec().ok_or_else(|| {
                            NODE_ANSWER_UNREADABLE
                                .failure("a grant of MsgHostingExec is no HostingExecAuthorization")
                        })?;
                        needed
                            .iter()
                            .filter(|inner| !listed.msg_type_urls.contains(inner))
                            .cloned()
                            .collect()
                    } else {
                        // A generic grant of `MsgHostingExec` lets every type through (ID-80).
                        Vec::new()
                    };
                // The grant that lacks the fewest types, and of those the one that lasts longest.
                if fewest.as_ref().is_none_or(|(best, ends)| {
                    lacking.len() < best.len()
                        || (lacking.len() == best.len() && outlasts(grant.expiration, *ends))
                }) {
                    fewest = Some((lacking, grant.expiration));
                }
            }

            match fewest {
                Some((lacking, expires)) if lacking.is_empty() => {
                    (GrantState::Present, lacking, expires)
                }
                Some((lacking, _)) => (GrantState::Missing, lacking, None),
                None => (GrantState::Missing, needed, None),
            }
        };

        Ok(Self {
            account,
            signer: organization.active_key.clone(),
            grant,
            lacking,
            organization_id: organization.id,
            delegated,
            key: acting.clone(),
            expires,
        })
    }

    /// The acting key, the grantee of the grant.
    pub fn grantee(&self) -> &Address {
        &self.key
    }

    /// When the grant of the acting key ends; `None` when it does not, or when none is needed.
    pub fn grant_expires(&self) -> Option<UnixTime> {
        self.expires
    }

    /// `MsgHostingExec` of `inner` as the organization's active key sends it, never inside a
    /// `MsgExec`: the swap goes this way, since the chain reverts one that goes through a grant
    /// or a delegated key (BU-30).
    pub fn direct(&self, inner: &[TxMessage]) -> TxMessage {
        TxMessage::of(&MsgHostingExec {
            signer: self.signer.clone(),
            identity_id: self.organization_id,
            msgs: inner
                .iter()
                .map(|message| message.as_any().clone())
                .collect(),
        })
    }

    /// `MsgHostingExec` of `inner`, which the organization's active key signs: sent as it is by
    /// that key and by a delegated key, whose chain port wraps it, and inside the acting key's
    /// own `MsgExec` by a key that holds the grant (ID-74).
    pub fn exec(&self, inner: &[TxMessage]) -> TxMessage {
        let hosting = TxMessage::of(&MsgHostingExec {
            signer: self.signer.clone(),
            identity_id: self.organization_id,
            msgs: inner
                .iter()
                .map(|message| message.as_any().clone())
                .collect(),
        });
        if self.grant == GrantState::NotNeeded || self.delegated {
            return hosting;
        }

        TxMessage::of(&MsgExec {
            grantee: self.key.to_string(),
            msgs: vec![hosting.as_any().clone()],
        })
    }

    /// The path of the transactions `exec` makes: direct when the organization's active key
    /// signs them, through a `MsgExec` of the acting key otherwise (its own, or the one the chain
    /// port wraps for a delegated key). The gas of every `MsgHostingExec` of `mb` follows it.
    pub fn path(&self) -> Path {
        if self.grant == GrantState::NotNeeded && !self.delegated {
            Path::Direct
        } else {
            Path::Exec
        }
    }

    /// The responses of the messages `exec` carried, each as its protobuf bytes, from the
    /// response of the transaction's message `index`.
    pub fn results(&self, submitted: &Submitted, index: usize) -> Result<Vec<Vec<u8>>, Failure> {
        let unreadable = |problem: String| NODE_ANSWER_UNREADABLE.failure(problem);

        let hosted = if self.grant == GrantState::NotNeeded || self.delegated {
            submitted.response::<MsgHostingExecResponse>(index)?
        } else {
            let executed = submitted.response::<MsgExecResponse>(index)?;
            let bytes = executed
                .results
                .first()
                .ok_or_else(|| unreadable("the MsgExec answered no result".to_owned()))?;

            MsgHostingExecResponse::decode(bytes.as_ref()).map_err(|error| {
                unreadable(format!(
                    "the MsgExec's result is no MsgHostingExec: {error}"
                ))
            })?
        };

        Ok(hosted
            .results
            .iter()
            .map(|result| result.value.to_vec())
            .collect())
    }
}
