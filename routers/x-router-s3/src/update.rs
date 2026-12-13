//! Who signs the `MsgUpdateBucket` of `mb`, which sets the bucket's primary (XS-41, X-48).
//!
//! The keeper's `checkManager` takes the signer of the message as the active key of an identity
//! (`IdentityByActiveKey`) and wants that identity to be the bucket's. Inside a `MsgExec` the
//! signer of the message is the granter, so the message is the active key of the bucket's
//! identity's own, sent by it, or sent by a key that holds an `authz` grant of
//! `MsgUpdateBucket` from it. It is no message of the hosting account (ID-74): the organization's
//! key is not the one that signs it unless the bucket belongs to the organization's own identity.
//!
//! The grant is read as the chain's `authz` reads it (`DispatchActions`): a grant from the
//! granter to the grantee of the message's type, which has not expired, and whose authorization
//! accepts the message; a `GenericAuthorization` accepts every message of its type.

use aura_chain_sdk::aura::identity::v1::Identity;
use aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use prost::Name;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Failure, NamedKey};
use x_ports::chain::{ChainRead, TxMessage};

use crate::gas::Path;

/// How the update reaches the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3BucketUpdateVia)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// The acting key is the active key of the bucket's identity: it sends the message itself.
    Direct,
    /// The acting key holds the active key's `authz` grant of `MsgUpdateBucket`: the message is
    /// the active key's, inside the acting key's `MsgExec`.
    Grant,
}

/// The signer of the update and the way it is sent.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3BucketUpdate)]
pub struct BucketUpdate {
    /// The active key of the bucket's identity, `aura1…`: the signer of `MsgUpdateBucket`.
    pub signer: String,
    pub via: Via,
    /// The acting key's own address, whose `MsgExec` carries the message, when `x` wraps it
    /// itself: not for a delegated key, whose transaction the chain port wraps (decision X-29).
    #[serde(skip)]
    wrapper: Option<Address>,
}

/// What lets the acting key send the update, or what it lacks.
#[derive(Debug)]
pub enum Allowed {
    Yes(BucketUpdate),
    /// What the acting key lacks, in words, and what to do about it, by the cause: a missing
    /// grant, a scope without the message, a key that acts for another identity.
    No {
        reason: String,
    },
}

impl BucketUpdate {
    /// Whether the acting key `key` may send `MsgUpdateBucket` for a bucket of `identity`, from the
    /// chain's grants at the time of its last block.
    pub async fn read(
        chain: &ChainRead,
        identity: &Identity,
        key: &NamedKey,
    ) -> Result<Allowed, Failure> {
        let url = MsgUpdateBucket::type_url();
        let manager = Address::parse(&identity.active_key).map_err(|problem| {
            x_ports::chain::failures::NODE_ANSWER_UNREADABLE.failure(format!(
                "the active key of the identity {}: {problem}",
                identity.name
            ))
        })?;
        let own = key.address();
        let no = |lacking: String, hint: String| {
            Ok(Allowed::No {
                reason: format!("{lacking}: {hint}"),
            })
        };
        let grant_it = format!(
            "have {manager} grant {own} {url} with an authz grant (a generic authorization of it)"
        );
        let yes = |via, wrapper| {
            Ok(Allowed::Yes(Self {
                signer: manager.to_string(),
                via,
                wrapper,
            }))
        };

        match &key.delegated {
            None if own == manager => yes(Via::Direct, None),
            None if holds_grant(chain, &manager, &own, &url).await? => yes(Via::Grant, Some(own)),
            None => no(
                format!("holds no unexpired authz grant of {url} from {manager}"),
                format!("sign the command with {manager}, or {grant_it}"),
            ),
            Some(delegated) if delegated.acts_for != manager => no(
                format!(
                    "is a delegated key that acts for {}, not for {manager}",
                    delegated.acts_for
                ),
                format!("act with {manager}, or with a delegated key that acts for it"),
            ),
            Some(delegated) if !delegated.delegation.messages.contains(&url) => no(
                format!("is a delegated key whose scope does not list {url}"),
                format!(
                    "the scope of a delegated key is fixed when the key is made, so make a new \
                     delegated key whose scope lists {url}"
                ),
            ),
            Some(_) if holds_grant(chain, &manager, &own, &url).await? => yes(Via::Grant, None),
            Some(_) => no(
                format!(
                    "is a delegated key that holds no unexpired authz grant of {url} from {manager}"
                ),
                grant_it,
            ),
        }
    }

    /// The message of the update, as the acting key sends it.
    pub fn message(&self, update: &MsgUpdateBucket) -> TxMessage {
        let message = TxMessage::of(update);
        match &self.wrapper {
            None => message,
            Some(grantee) => TxMessage::of(&MsgExec {
                grantee: grantee.to_string(),
                msgs: vec![message.as_any().clone()],
            }),
        }
    }

    /// The path of the update's gas: direct when the active key sends it, through a `MsgExec`
    /// of the acting key under a grant otherwise (wrapped by `x` or, for a delegated key, by the
    /// chain port).
    pub fn path(&self) -> Path {
        match self.via {
            Via::Direct => Path::Direct,
            Via::Grant => Path::Exec,
        }
    }

    /// How the plan says the update is sent.
    pub fn describe(&self) -> String {
        match self.via {
            Via::Direct => "which is the acting key, so it sends the message itself".to_owned(),
            Via::Grant => "sent inside a MsgExec of the acting key, under the authz grant of \
                           MsgUpdateBucket it holds from that key"
                .to_owned(),
        }
    }
}

/// Whether `grantee` holds a grant of the messages of `url` from `granter` that has not expired at
/// the chain's last block and accepts them: a `GenericAuthorization` of that type.
async fn holds_grant(
    chain: &ChainRead,
    granter: &Address,
    grantee: &Address,
    url: &str,
) -> Result<bool, Failure> {
    let now = chain.last_block_time().await?;
    let grants = chain
        .grants_of_grantee(grantee)
        .await
        .map_err(Failure::from)?;

    Ok(grants.iter().any(|grant| {
        grant.granter == *granter
            && grant.is_generic()
            && grant.message.as_deref() == Some(url)
            && grant.expiration.is_none_or(|until| until > now)
    }))
}
