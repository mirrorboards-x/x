//! The transaction of a delegated key (decision X-29): its messages, which a router built from
//! the address of the key it acts for, the active key of its identity, wrapped in one `MsgExec`
//! with the delegated key as the grantee, and its fee paid by the fee grant of the key it acts
//! for. Before anything is simulated, the chain port refuses with `approval_out_of_scope`, the
//! code of the vault, which checks the same (xvault-spec XV-61): a delegated key among several
//! signers, a message ID-67 keeps outside `authz` at any depth, a message that carries other
//! messages, a type of message outside the key's scope, an inner type of a `MsgHostingExec`
//! outside the key's `hosting_exec_messages` (XV-58, XV-61), and, read from the chain, a type
//! without an `authz` grant from the key it acts for to the delegated key, or with one whose
//! expiration passed by the host's clock, or a `MsgHostingExec` whose only grants are
//! `HostingExecAuthorization`s (ID-80) that do not list each of its inner types.
//!
//! The port does not check the signer each message names: the types are the chain's, so it
//! cannot read it from each one. A message whose signer is not the key the delegated key acts for
//! finds no grant on the chain and is refused there.

use aura_chain_sdk::aura::identity::v1::{
    DelegationKind, HostingExecAuthorization, MsgHostingExec, MsgRevokeDelegation,
    QueryIdentityByNameRequest,
};
use aura_chain_sdk::aura::xs3::v1::MsgRotateBucketKey;
use aura_chain_sdk::cosmos::authz::v1beta1::{MsgExec, QueryGrantsRequest};
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::{Address, Delegated, Delegation, Failure, KeyLabel, NamedKey};

use super::grants::{AUTHORIZATION_NOT_FOUND, GRANTS, time_of};
use super::identity::{IDENTITY_BY_NAME, IDENTITY_NOT_FOUND};
use super::{ChainError, ChainRead, TxMessage};
use crate::clock::UnixTime;
use crate::signer::failures::APPROVAL_OUT_OF_SCOPE;

/// The messages `authz` never executes (aura-spec ID-67) whatever they carry: a key signs them
/// directly, never through `MsgExec`, at any depth. Two more are on the chain's list only with a
/// field set, `aura.identity.v1.MsgRevokeDelegation` with `kind` `SERVICE` or `CI` and
/// `aura.xs3.v1.MsgRotateBucketKey` with a non-empty `owner_key`; [`is_outside_authz`] reads them.
pub const OUTSIDE_AUTHZ: &[&str] = &[
    "/aura.identity.v1.MsgSetEncryptionKey",
    "/aura.identity.v1.MsgBulkRevokeDelegations",
    "/aura.xs3.v1.MsgAddWrappedKeys",
    "/aura.budget.v1.MsgSetBudget",
    "/aura.budget.v1.MsgUnfreezeBudget",
    "/aura.budget.v1.MsgDeleteRootBudget",
    "/aura.budget.v1.MsgAttach",
    "/aura.budget.v1.MsgDetach",
];

/// Whether `message` is on the list of ID-67: a type of [`OUTSIDE_AUTHZ`], a
/// `MsgRevokeDelegation` of kind `SERVICE` or `CI` (ID-58), or a `MsgRotateBucketKey` with a
/// non-empty `owner_key` (`xs3-spec` XS-55). A message of those two types that cannot be read
/// stays outside, as the chain would not execute what it cannot read.
pub fn is_outside_authz(message: &Any) -> bool {
    let type_url = message.type_url.as_str();
    if OUTSIDE_AUTHZ.contains(&type_url) {
        return true;
    }
    if type_url == MsgRevokeDelegation::type_url() {
        return MsgRevokeDelegation::decode(message.value.as_ref()).map_or(true, |revoke| {
            matches!(
                DelegationKind::try_from(revoke.kind),
                Ok(DelegationKind::Service | DelegationKind::Ci)
            )
        });
    }
    if type_url == MsgRotateBucketKey::type_url() {
        return MsgRotateBucketKey::decode(message.value.as_ref()).map_or(true, |rotation| {
            // A present `owner_key` is non-nil to the chain, however empty (`22 00` on the wire).
            rotation.owner_key.is_some()
        });
    }

    false
}

/// The messages X-29 refuses a delegated key to carry: `authz`'s `MsgExec` alone, whose inner
/// messages the key's own `MsgExec` would run past its scope. `MsgHostingExec` is left out by
/// choice: it carries the tenant messages of ID-74's closed list, and whether a delegated key may
/// send it at all is a question of its scope (XV-59), which the check of the type answers. ID-67
/// descends into both ([`carried_by`]).
fn carries_messages(message: &Any) -> bool {
    message.type_url == MsgExec::type_url()
}

/// A `MsgExec` or `MsgHostingExec` whose messages cannot be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreadableCarrier;

/// The messages `message` carries as the chain's ante decorator of ID-67 sees them: those of a
/// `MsgExec` (`authz`) and of a `MsgHostingExec` (ID-74), none for any other message. `Err` when
/// a carrier's messages cannot be decoded, which the check of ID-67 takes as outside, failing
/// closed.
pub fn carried_by(message: &Any) -> Result<Vec<Any>, UnreadableCarrier> {
    if message.type_url == MsgExec::type_url() {
        return MsgExec::decode(message.value.as_ref())
            .map(|exec| exec.msgs)
            .map_err(|_| UnreadableCarrier);
    }
    if message.type_url == MsgHostingExec::type_url() {
        return MsgHostingExec::decode(message.value.as_ref())
            .map(|exec| exec.msgs)
            .map_err(|_| UnreadableCarrier);
    }

    Ok(Vec::new())
}

/// `messages` and every message they carry ([`carried_by`]), at any depth, each before those it
/// carries; the type of a carrier whose messages cannot be read otherwise.
fn at_every_depth(messages: &[Any]) -> Result<Vec<Any>, String> {
    let mut every = Vec::new();
    for message in messages {
        every.push(message.clone());
        let carried = carried_by(message).map_err(|UnreadableCarrier| message.type_url.clone())?;
        every.extend(at_every_depth(&carried)?);
    }

    Ok(every)
}

/// What a transaction of its signers carries: the messages a router gave, or one `MsgExec` of a
/// delegated key with them, and the delegated key, whose grants the chain must hold.
pub(crate) struct Carried {
    pub(crate) messages: Vec<TxMessage>,
    /// The delegated key that signs alone, and the types of the messages its `MsgExec` carries.
    pub(crate) delegated: Option<DelegatedTx>,
}

/// The delegated key of a transaction and what its `MsgExec` carries.
pub(crate) struct DelegatedTx {
    pub(crate) label: String,
    pub(crate) grantee: Address,
    pub(crate) acts_for: Address,
    pub(crate) types: Vec<String>,
    /// The inner types of every `MsgHostingExec` the `MsgExec` carries, each once, ascending.
    pub(crate) hosted: Vec<String>,
}

impl Carried {
    /// The key whose fee grant pays the fee: the key a delegated key acts for.
    pub(crate) fn fee_granter(&self) -> Option<&Address> {
        self.delegated.as_ref().map(|delegated| &delegated.acts_for)
    }
}

/// `approval_out_of_scope` of the delegated key `label` for `problem`.
fn out_of_scope(label: &str, problem: &str) -> Failure {
    APPROVAL_OUT_OF_SCOPE.failure(format!(
        "the delegated key `{label}` cannot sign this transaction: {problem}; nothing was \
         simulated or signed"
    ))
}

/// The transaction `signers` sign with `messages`: the messages as they are when no signer is
/// delegated; for a delegated key, which signs alone, one `MsgExec` with it as the grantee.
/// `approval_out_of_scope` for a delegated key among several signers, a message of ID-67 at any
/// depth, since inside its `MsgExec` every message is inside one, a message that carries other
/// messages, whose types its scope would not see, a type outside its scope, and an inner type of
/// a `MsgHostingExec` outside the key's `hosting_exec_messages`. The grants the
/// chain holds are checked later ([`ChainRead::refuse_what_the_grants_do_not_allow`]).
pub(crate) fn carried(signers: &[&NamedKey], messages: &[TxMessage]) -> Result<Carried, Failure> {
    let found = signers
        .iter()
        .find_map(|key| key.delegated.as_ref().map(|delegated| (key, delegated)));
    let Some((
        key,
        Delegated {
            delegation,
            acts_for,
        },
    )) = found
    else {
        return Ok(Carried {
            messages: messages.to_vec(),
            delegated: None,
        });
    };
    let label = key.label.as_str();

    if signers.len() > 1 {
        return Err(out_of_scope(
            label,
            &format!(
                "a delegated key signs only alone, and the transaction names {} signers",
                signers.len()
            ),
        ));
    }
    let anys: Vec<Any> = messages
        .iter()
        .map(|message| message.as_any().clone())
        .collect();
    let every = at_every_depth(&anys).map_err(|type_url| {
        out_of_scope(
            label,
            &format!(
                "the messages {type_url} carries cannot be read, so ID-67 cannot be checked at any \
                 depth"
            ),
        )
    })?;
    for message in every {
        let type_url = message.type_url.as_str();
        if is_outside_authz(&message) {
            return Err(out_of_scope(
                label,
                &format!(
                    "{type_url} is a message authz never executes (ID-67), at any depth: only its \
                     own key signs it, directly"
                ),
            ));
        }
    }
    for message in &anys {
        let type_url = message.type_url.as_str();
        if carries_messages(message) {
            return Err(out_of_scope(
                label,
                &format!(
                    "{type_url} carries other messages, which would run past its scope; the \
                     MsgExec of a delegated key carries messages of its scope only"
                ),
            ));
        }
        if !delegation.messages.iter().any(|scoped| scoped == type_url) {
            let scope = match delegation.messages.as_slice() {
                [] => "no type".to_owned(),
                types => types.join(", "),
            };

            return Err(out_of_scope(
                label,
                &format!("{type_url} is outside its scope, which holds {scope}"),
            ));
        }
    }
    let mut hosted = Vec::new();
    for message in &anys {
        if message.type_url != MsgHostingExec::type_url() {
            continue;
        }
        let hosting = MsgHostingExec::decode(message.value.as_ref())
            .map_err(|_| out_of_scope(label, "its MsgHostingExec cannot be read"))?;
        for inner in &hosting.msgs {
            let inner = inner.type_url.as_str();
            if !delegation
                .hosting_exec_messages
                .iter()
                .any(|listed| listed == inner)
            {
                let listed = match delegation.hosting_exec_messages.as_slice() {
                    [] => "no type".to_owned(),
                    types => types.join(", "),
                };

                return Err(out_of_scope(
                    label,
                    &format!(
                        "{inner} in its MsgHostingExec is outside the inner types of its scope \
                         (hosting_exec_messages, fixed when the key was made), which hold {listed}"
                    ),
                ));
            }
            hosted.push(inner.to_owned());
        }
    }
    hosted.sort();
    hosted.dedup();

    let types = anys
        .iter()
        .map(|message| message.type_url.clone())
        .collect();
    let exec = MsgExec {
        grantee: key.address().to_string(),
        msgs: anys,
    };

    Ok(Carried {
        messages: vec![TxMessage::of(&exec)],
        delegated: Some(DelegatedTx {
            label: label.to_owned(),
            grantee: key.address(),
            acts_for: acts_for.clone(),
            types,
            hosted,
        }),
    })
}

/// The inner types of `hosted` that no grant of `MsgHostingExec` in force at `now` lets through,
/// or `None` when one does: a grant that is no `HostingExecAuthorization` (a `GenericAuthorization`
/// lets every type through, and the chain judges any other), or a `HostingExecAuthorization`
/// whose list holds every type. When none does, the types the best such list lacks.
fn lacking_inner_types(
    grants: &[aura_chain_sdk::cosmos::authz::v1beta1::Grant],
    now: UnixTime,
    hosted: &[String],
) -> Option<Vec<String>> {
    let mut fewest: Option<Vec<String>> = None;
    for grant in grants {
        let in_force = grant
            .expiration
            .as_ref()
            .map(time_of)
            .is_none_or(|until| until > now);
        let Some(authorization) = grant.authorization.as_ref().filter(|_| in_force) else {
            continue;
        };
        if authorization.type_url != HostingExecAuthorization::type_url() {
            return None;
        }
        let listed = HostingExecAuthorization::decode(authorization.value.as_ref())
            .map(|listed| listed.msg_type_urls)
            .unwrap_or_default();
        let lacking: Vec<String> = hosted
            .iter()
            .filter(|inner| !listed.contains(inner))
            .cloned()
            .collect();
        if lacking.is_empty() {
            return None;
        }
        if fewest
            .as_ref()
            .is_none_or(|best| lacking.len() < best.len())
        {
            fewest = Some(lacking);
        }
    }

    fewest
}

impl ChainRead {
    /// The delegated key `label` of the scope `delegation` as a call names it: with the active
    /// key its identity has on the bound network now, which it acts for (decision X-29). The
    /// call flow reads it once per call, before the operation runs. `approval_out_of_scope`
    /// when the chain has no identity of the name or the identity has no active key.
    pub async fn delegated(
        &self,
        label: &KeyLabel,
        delegation: Delegation,
    ) -> Result<Delegated, Failure> {
        let identity = &delegation.identity;
        let acts_for_nobody = |problem: String| {
            APPROVAL_OUT_OF_SCOPE.failure(format!(
                "the delegated key `{label}` acts for the active key of the identity {identity}, \
                 and {problem}; nothing was sent"
            ))
        };
        let request = QueryIdentityByNameRequest {
            name: identity.clone(),
        };

        let found = match self.query(IDENTITY_BY_NAME, &request).await {
            Ok(answer) => answer.identity,
            Err(ChainError::Refused(refusal))
                if refusal.registered_in(&[IDENTITY_NOT_FOUND]).is_some() =>
            {
                return Err(acts_for_nobody(format!(
                    "the chain has no identity {identity}"
                )));
            }
            Err(error) => return Err(error.into()),
        };
        let active_key = found.map(|found| found.active_key).unwrap_or_default();
        if active_key.is_empty() {
            return Err(acts_for_nobody(format!("{identity} has no active key")));
        }
        let acts_for = Address::parse(&active_key).map_err(|problem| {
            super::failures::NODE_ANSWER_UNREADABLE
                .failure(format!("the active key of {identity}: {problem}"))
        })?;

        Ok(Delegated {
            delegation,
            acts_for,
        })
    }

    /// Refuses, with `approval_out_of_scope`, a delegated key's transaction a type of whose
    /// messages has no `authz` grant from the key it acts for on the chain, or one whose
    /// expiration is the host's time `now` or earlier; a grant without an expiration holds until
    /// it is revoked. Any other refusal of the query stays the chain's.
    pub(crate) async fn refuse_what_the_grants_do_not_allow(
        &self,
        delegated: &DelegatedTx,
        now: UnixTime,
    ) -> Result<(), ChainError> {
        let mut types = delegated.types.clone();
        types.sort();
        types.dedup();

        for type_url in types {
            let request = QueryGrantsRequest {
                granter: delegated.acts_for.to_string(),
                grantee: delegated.grantee.to_string(),
                msg_type_url: type_url.clone(),
                pagination: None,
            };
            let refuse =
                |problem: String| -> ChainError { out_of_scope(&delegated.label, &problem).into() };
            let grants = match self.query(GRANTS, &request).await {
                Ok(answer) => answer.grants,
                Err(ChainError::Refused(refusal))
                    if refusal.registered_in(&[AUTHORIZATION_NOT_FOUND]).is_some() =>
                {
                    Vec::new()
                }
                Err(error) => return Err(error),
            };

            let expirations: Vec<Option<UnixTime>> = grants
                .iter()
                .map(|grant| grant.expiration.as_ref().map(time_of))
                .collect();
            let hosting_exec = type_url == MsgHostingExec::type_url();
            if expirations.is_empty() {
                return Err(refuse(format!(
                    "{} has granted it no {type_url} on the chain",
                    delegated.acts_for
                )));
            }
            if !expirations
                .iter()
                .any(|until| until.is_none_or(|until| until > now))
            {
                let until = expirations
                    .iter()
                    .flatten()
                    .max()
                    .map(ToString::to_string)
                    .unwrap_or_default();

                return Err(refuse(format!(
                    "the grant of {type_url} from {} expired at {until}, and the host's clock \
                     says {now}",
                    delegated.acts_for
                )));
            }
            if hosting_exec {
                let lacking = lacking_inner_types(&grants, now, &delegated.hosted);
                if let Some(lacking) = lacking {
                    return Err(refuse(format!(
                        "the HostingExecAuthorization of {type_url} from {} to the key does not \
                         list {}, and the chain would refuse them with `not allowed`",
                        delegated.acts_for,
                        lacking.join(", ")
                    )));
                }
            }
        }

        Ok(())
    }
}
