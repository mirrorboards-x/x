//! Who signs a message of the bucket's manager: the `MsgUpdateBucket` of `mb`, which sets the
//! bucket's primary, and of `bucket update`, and the `MsgDeleteBucket` of `rb` (XS-41, X-48).
//!
//! The keeper's `checkManager` takes the signer of these messages as the active key of an identity
//! (`IdentityByActiveKey`) and wants that identity to be the bucket's. Inside a `MsgExec` the
//! signer of the message is the granter, so the message is the active key of the bucket's
//! identity's own, sent by it, or sent by a key that holds an `authz` grant of
//! `MsgUpdateBucket` from it. It is no message of the hosting account (ID-74): the organization's
//! key is not the one that signs it unless the bucket belongs to the organization's own identity.
//!
//! The grant is read as the chain's `authz` reads it (`DispatchActions`): a grant from the
//! granter to the grantee of the message's type, which has not expired, and whose authorization
//! accepts the message; a `GenericAuthorization` accepts every message of its type.

use std::time::Duration;

use aura_chain_sdk::aura::identity::v1::Identity;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Failure, NamedKey, Transaction};
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::UnixTime;

use crate::gas::{ManagerStep, Path};
use crate::made::MadeFailure;
use crate::ports::S3Ports;
use crate::steps::{CostRefusal, Sender, StepFailure, check_costs};

/// How the message reaches the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ManagerVia)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// The acting key is the active key of the bucket's identity: it sends the message itself.
    Direct,
    /// The acting key holds the active key's `authz` grant of the message's type: the message is
    /// the active key's, inside the acting key's `MsgExec`.
    Grant,
}

/// The signer of a message of the bucket's manager and the way it is sent.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3Manager)]
pub struct Manager {
    /// The active key of the bucket's identity, `aura1…`: the signer of the message.
    pub signer: String,
    pub via: Via,
    /// The acting key's own address, whose `MsgExec` carries the message, when `x` wraps it
    /// itself: not for a delegated key, whose transaction the chain port wraps (decision X-29).
    /// The type URL of the message.
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    wrapper: Option<Address>,
    /// When the grant the message goes through ends; `None` for one that does not, and for a key
    /// that needs none.
    #[serde(skip)]
    expires: Option<UnixTime>,
}

/// What lets the acting key send the message, or what it lacks.
#[derive(Debug)]
pub enum Allowed {
    Yes(Manager),
    /// What the acting key lacks, in words, and what to do about it, by the cause: a missing
    /// grant, a scope without the message, a key that acts for another identity.
    No {
        reason: String,
    },
}

impl Manager {
    /// Whether the acting key `key` may send the message of the type `url` for a bucket of
    /// `identity`, from the chain's grants at the time of its last block.
    pub async fn read(
        chain: &ChainRead,
        identity: &Identity,
        key: &NamedKey,
        url: String,
    ) -> Result<Allowed, Failure> {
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
        let yes = |via, wrapper, expires| {
            Ok(Allowed::Yes(Self {
                signer: manager.to_string(),
                url: url.clone(),
                via,
                wrapper,
                expires,
            }))
        };

        match &key.delegated {
            None if own == manager => yes(Via::Direct, None, None),
            None => match grant_ending(chain, &manager, &own, &url).await? {
                Some(expires) => yes(Via::Grant, Some(own), expires),
                None => no(
                    format!("holds no unexpired authz grant of {url} from {manager}"),
                    format!("sign the command with {manager}, or {grant_it}"),
                ),
            },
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
            Some(_) => match grant_ending(chain, &manager, &own, &url).await? {
                Some(expires) => yes(Via::Grant, None, expires),
                None => no(
                    format!(
                        "is a delegated key that holds no unexpired authz grant of {url} from \
                         {manager}"
                    ),
                    grant_it,
                ),
            },
        }
    }

    /// The message, as the acting key sends it.
    pub fn message(&self, message: TxMessage) -> TxMessage {
        match &self.wrapper {
            None => message,
            Some(grantee) => TxMessage::of(&MsgExec {
                grantee: grantee.to_string(),
                msgs: vec![message.as_any().clone()],
            }),
        }
    }

    /// When the grant the message goes through ends, for a message that goes through one and whose
    /// grant ends; the chain's `authz` refuses the message once the block's time reaches it.
    pub fn grant_expires(&self) -> Option<UnixTime> {
        self.expires
    }

    /// The path of the message's gas: direct when the active key sends it, through a `MsgExec`
    /// of the acting key under a grant otherwise (wrapped by `x` or, for a delegated key, by the
    /// chain port).
    pub fn path(&self) -> Path {
        match self.via {
            Via::Direct => Path::Direct,
            Via::Grant => Path::Exec,
        }
    }

    /// The type URL of the message, e.g. `/aura.xs3.v1.MsgUpdateBucket`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The name of the message, e.g. `MsgUpdateBucket`.
    pub fn name(&self) -> &str {
        self.url.rsplit('.').next().unwrap_or(&self.url)
    }

    /// How the plan says the message is sent.
    pub fn describe(&self) -> String {
        match self.via {
            Via::Direct => "which is the acting key, so it sends the message itself".to_owned(),
            Via::Grant => format!(
                "sent inside a MsgExec of the acting key, under the authz grant of {} it holds \
                 from that key",
                self.name()
            ),
        }
    }
}

/// The end of the grant of the messages of `url` from `granter` that `grantee` holds, at the chain's
/// last block: `None` for no grant, `Some(None)` for one that does not end, otherwise the latest
/// end among the grants that have not expired and accept them (a `GenericAuthorization` of that
/// type).
async fn grant_ending(
    chain: &ChainRead,
    granter: &Address,
    grantee: &Address,
    url: &str,
) -> Result<Option<Option<UnixTime>>, Failure> {
    let now = chain.last_block_time().await?;
    let grants = chain
        .grants_of_grantee(grantee)
        .await
        .map_err(Failure::from)?;
    let mut ending: Option<Option<UnixTime>> = None;

    for grant in grants.iter().filter(|grant| {
        grant.granter == *granter
            && grant.is_generic()
            && grant.message.as_deref() == Some(url)
            && grant.expiration.is_none_or(|until| until > now)
    }) {
        ending = Some(match (ending, grant.expiration) {
            (Some(None), _) | (_, None) => None,
            (Some(Some(held)), Some(until)) => Some(held.max(until)),
            (None, until) => until,
        });
    }

    Ok(ending)
}

/// What the plan of a message of the bucket's manager needs of its cost: the bound, the estimate at
/// the bound and the acting key.
pub(crate) struct Costed<'a> {
    pub bound: u64,
    pub estimate: Estimate,
    pub key: &'a NamedKey,
}

/// Why a message of the bucket's manager cannot be afforded.
pub(crate) enum Unaffordable {
    Costs(CostRefusal),
    GrantExpiresTooSoon {
        grant: String,
        expires: String,
        until: String,
        run: u64,
    },
    Failed(Failure),
}

impl From<Failure> for Unaffordable {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<x_ports::chain::ChainError> for Unaffordable {
    fn from(error: x_ports::chain::ChainError) -> Self {
        Self::Failed(Failure::from(error))
    }
}

/// The bound of `step`, the transaction of the message `signer` sends, through `signer`, its
/// estimate, and the checks of the plan: the block's gas, the fee of the acting key, and a grant the
/// message goes through outlasting the command (one transaction and its block).
pub(crate) async fn costed<'a>(
    context: &'a CallContext,
    chain: &ChainRead,
    signer: &Manager,
    step: ManagerStep,
    replicas_count: u64,
) -> Result<Costed<'a>, Unaffordable> {
    let path = signer.path();
    let bound = step.expected_gas(path, replicas_count);
    let estimate = chain.estimate_of_gas_wanted(bound)?;
    let key = context.required_acting_key()?;
    if let Some(refusal) = check_costs(chain, &key.acting_address(), &[(step, &estimate)]).await? {
        return Err(Unaffordable::Costs(refusal));
    }
    if let (Path::Exec, Some(expires)) = (path, signer.grant_expires()) {
        let run: Duration = chain.limits().block_wait;
        let now = chain.last_block_time().await?;
        let until = UnixTime {
            seconds: now
                .seconds
                .saturating_add(i64::try_from(run.as_secs()).unwrap_or(i64::MAX)),
            nanoseconds: now.nanoseconds,
        };
        if expires <= until {
            return Err(Unaffordable::GrantExpiresTooSoon {
                grant: format!(
                    "{} from {} to {}",
                    signer.url(),
                    signer.signer,
                    key.address()
                ),
                expires: expires.to_string(),
                until: until.to_string(),
                run: run.as_secs(),
            });
        }
    }

    Ok(Costed {
        bound,
        estimate,
        key,
    })
}

/// Why the update was not sent.
pub(crate) enum NotSent {
    /// Nothing was signed, or the transaction changed nothing.
    Failure(Failure),
    /// The simulation used more gas than the plan assumed.
    OverExpected { gas: u64, expected: u64 },
}

/// What a sent message of the bucket's manager left: the transaction, or why its answer cannot be shown while a
/// block took it.
pub(crate) struct Sent {
    pub transaction: Option<Transaction>,
    pub failure: Option<MadeFailure>,
}

/// Sends the message of the bucket's manager through `signer`, simulated first and signed by G2.
/// `what` names it in the failure of a transaction a block took whose answer cannot be shown.
pub(crate) async fn send(
    context: &CallContext,
    ports: &S3Ports,
    reading: &ChainRead,
    signer: &Manager,
    message: TxMessage,
    bound: u64,
    what: &str,
) -> Result<Sent, NotSent> {
    let sender = Sender {
        ports,
        reading,
        signers: &[context
            .required_acting_key()
            .map_err(NotSent::Failure)?
            .label
            .clone()],
    };
    let transaction = signer.message(message);
    match sender.send(bound, transaction).await {
        // The transaction is in a block: a number of its answer over 2^53 is part of the answer,
        // which names the transaction.
        Ok(submitted) => Ok(match submitted.transaction() {
            Ok(transaction) => Sent {
                transaction: Some(transaction),
                failure: None,
            },
            Err(unreadable) => Sent {
                transaction: None,
                failure: Some(MadeFailure::of_landed_unreadable(
                    what,
                    &submitted.hash,
                    unreadable,
                )),
            },
        }),
        Err(
            StepFailure::NotSent(failure)
            | StepFailure::Refused(failure)
            | StepFailure::Unknown {
                failure,
                included: false,
                ..
            },
        ) => Err(NotSent::Failure(failure)),
        Err(StepFailure::OverExpected { gas, expected }) => {
            Err(NotSent::OverExpected { gas, expected })
        }
        // A block took it with code 0: the message took effect, and only the node's answer for
        // the transaction is unreadable (D1).
        Err(StepFailure::Unknown {
            failure,
            included: true,
            ..
        }) => Ok(Sent {
            transaction: None,
            failure: Some(MadeFailure::of_failure(failure)),
        }),
    }
}
