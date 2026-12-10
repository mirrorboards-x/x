//! The transaction of a delegated key (decision X-29): its messages, which a router built from
//! the address of the key it acts for, the active key of its identity, wrapped in one `MsgExec`
//! with the delegated key as the grantee, and its fee paid by the fee grant of the key it acts
//! for. Before anything is simulated, the chain port refuses with `approval_out_of_scope`, the
//! code of the vault, which checks the same (xvault-spec XV-61): a delegated key among several
//! signers, a message ID-67 keeps outside `authz` at any depth, a message that carries other
//! messages, a type of message outside the key's scope, and, read from the chain, a type without
//! an `authz` grant from the key it acts for to the delegated key, or with one whose expiration
//! passed by the host's clock.
//!
//! The port does not check the signer each message names: the types are the chain's, so it
//! cannot read it from each one. A message whose signer is not the key the delegated key acts for
//! finds no grant on the chain and is refused there.

use aura_chain_sdk::aura::identity::v1::QueryIdentityByNameRequest;
use aura_chain_sdk::cosmos::authz::v1beta1::{MsgExec, QueryGrantsRequest, QueryGrantsResponse};
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::{Address, Delegated, Delegation, Failure, KeyLabel, NamedKey};

use super::identity::{IDENTITY_BY_NAME, IDENTITY_NOT_FOUND};
use super::{ChainError, ChainRead, QueryMethod, RegisteredError, TxMessage};
use crate::clock::UnixTime;
use crate::signer::failures::APPROVAL_OUT_OF_SCOPE;

/// The messages `authz` never executes (aura-spec ID-67): a key signs them directly, never
/// through `MsgExec`, at any depth. `aura.xs3.v1.MsgRotateBucketKey` is on the list only with a
/// non-empty `owner_key`; `aura-chain-sdk` has no protobuf of `aura.xs3.v1`, so x cannot read
/// that field and keeps every `MsgRotateBucketKey` outside a delegated key's transaction.
pub const OUTSIDE_AUTHZ: &[&str] = &[
    "/aura.identity.v1.MsgSetEncryptionKey",
    "/aura.xs3.v1.MsgRotateBucketKey",
    "/aura.xs3.v1.MsgAddWrappedKeys",
];

/// The types of messages that carry other messages, which the chain runs as theirs: of the types
/// `aura-chain-sdk` has, `authz`'s `MsgExec` alone.
fn carries_messages(message: &Any) -> bool {
    message.type_url == MsgExec::type_url()
}

/// `messages` and every message they carry, at any depth, each before those it carries.
fn at_every_depth(messages: &[Any]) -> Vec<Any> {
    let mut every = Vec::new();
    for message in messages {
        every.push(message.clone());
        if carries_messages(message) {
            let carried = MsgExec::decode(message.value.as_ref())
                .map(|exec| exec.msgs)
                .unwrap_or_default();
            every.extend(at_every_depth(&carried));
        }
    }

    every
}

/// The grants of a granter to a grantee, of one type when the request names it.
pub const GRANTS: QueryMethod<QueryGrantsRequest, QueryGrantsResponse> =
    QueryMethod::new("/cosmos.authz.v1beta1.Query/Grants");

/// The `authz` module's error of a missing grant (`x/authz/errors.go`).
const AUTHORIZATION_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: "authz",
    code: 2,
    description: "authorization not found",
};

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
/// messages, whose types its scope would not see, and a type outside its scope. The grants the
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
    for message in at_every_depth(&anys) {
        let type_url = message.type_url.as_str();
        if OUTSIDE_AUTHZ.contains(&type_url) {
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
        }),
    })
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
                .map(|grant| {
                    grant.expiration.as_ref().map(|expiration| UnixTime {
                        seconds: expiration.seconds,
                        nanoseconds: u32::try_from(expiration.nanos).unwrap_or(0),
                    })
                })
                .collect();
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
        }

        Ok(())
    }
}
