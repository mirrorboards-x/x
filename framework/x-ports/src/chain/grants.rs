//! The grants of `x/authz` and the allowances of `x/feegrant` where more than one layer of `x`
//! reads or writes them (decisions X-29, X-30 and X-31): the chain port checks a delegated key's
//! grants, the routers `grant` and `identity` grant, renew, revoke and move them, and the
//! substitute node answers the same queries. Each query is declared here once, with the
//! readers of the chain's answers and the builders of the messages, so the two routers grant in
//! one shape.
//!
//! A fee allowance `x` grants a delegated key carries no term, but a tranche-key's: `x/feegrant`
//! v0.2.0 leaves a revoked allowance's expiration in its queue, and at that time its `EndBlocker`
//! deletes whatever allowance the pair holds then, one granted after the revocation too (x-spec,
//! the substitute node). The term of a delegation is the term of its `authz` grants. The one
//! allowance `x` grants with a term is a tranche-key's, a delegated key whose types are exactly
//! `MsgDrawBudget` and `MsgSettleTranche` (aura-spec MS-92): the vault requires one end for it,
//! so its two grants and its periodic allowance carry the same term, or none of them does
//! (xvault-spec XV-60). A pair that holds an allowance with a term is refused as any other.

use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
use aura_chain_sdk::aura::escrow::v1::{DepositAuthorization, MsgAccountDeposit};
use aura_chain_sdk::aura::identity::v1::{HostingExecAuthorization, MsgHostingExec};
use aura_chain_sdk::cosmos::authz::v1beta1::{
    GenericAuthorization, Grant, GrantAuthorization, MsgExec, MsgGrant, MsgRevoke,
    QueryGranteeGrantsRequest, QueryGranteeGrantsResponse, QueryGranterGrantsRequest,
    QueryGranterGrantsResponse, QueryGrantsRequest, QueryGrantsResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{MsgSend, SendAuthorization};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, Grant as FeeGrant, MsgGrantAllowance, MsgRevokeAllowance,
    PeriodicAllowance, QueryAllowanceRequest, QueryAllowanceResponse,
    QueryAllowancesByGranterRequest, QueryAllowancesByGranterResponse, QueryAllowancesRequest,
    QueryAllowancesResponse,
};
use pbjson_types::{Any, Duration, Timestamp};
use prost::{Message, Name};
use x_core::{Address, BudgetSubject, DecimalString, Failure, GrantExpiration};

use std::collections::BTreeSet;

use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainError, ChainRead, QueryMethod, RegisteredError};
use crate::clock::UnixTime;
use crate::signer::SignerRead;

/// The grants of a granter to a grantee, of one type when the request names it.
pub const GRANTS: QueryMethod<QueryGrantsRequest, QueryGrantsResponse> =
    QueryMethod::new("/cosmos.authz.v1beta1.Query/Grants");

/// Every grant of a granter.
pub const GRANTER_GRANTS: QueryMethod<QueryGranterGrantsRequest, QueryGranterGrantsResponse> =
    QueryMethod::new("/cosmos.authz.v1beta1.Query/GranterGrants");

/// Every grant to a grantee.
pub const GRANTEE_GRANTS: QueryMethod<QueryGranteeGrantsRequest, QueryGranteeGrantsResponse> =
    QueryMethod::new("/cosmos.authz.v1beta1.Query/GranteeGrants");

/// The allowance of a granter to a grantee.
pub const ALLOWANCE: QueryMethod<QueryAllowanceRequest, QueryAllowanceResponse> =
    QueryMethod::new("/cosmos.feegrant.v1beta1.Query/Allowance");

/// Every allowance to a grantee.
pub const ALLOWANCES: QueryMethod<QueryAllowancesRequest, QueryAllowancesResponse> =
    QueryMethod::new("/cosmos.feegrant.v1beta1.Query/Allowances");

/// Every allowance of a granter.
pub const ALLOWANCES_BY_GRANTER: QueryMethod<
    QueryAllowancesByGranterRequest,
    QueryAllowancesByGranterResponse,
> = QueryMethod::new("/cosmos.feegrant.v1beta1.Query/AllowancesByGranter");

/// The `authz` module's error of a missing grant (`x/authz/errors.go`).
pub const AUTHORIZATION_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: "authz",
    code: 2,
    description: "authorization not found",
};

/// The text of `x/feegrant`'s refusal of an allowance a pair does not hold (`keeper.go`,
/// `GetAllowance`), which its `Allowance` query wraps in a gRPC status of its own.
const FEE_GRANT_NOT_FOUND: &str = "fee-grant not found";

/// The one message an allowance `x` grants pays for: a delegated key's `MsgExec`.
pub fn exec_type_url() -> String {
    MsgExec::type_url()
}

/// The one message a `HostingExecAuthorization` is a grant of (ID-80): `MsgHostingExec`.
pub fn hosting_exec_type_url() -> String {
    MsgHostingExec::type_url()
}

// The tranche-key's consent has one source, xvault-aura (xvault-spec XV-60), whose check judges it.
// Until the joint cut with xvault lands, the type set, the period and the builder of its allowance
// are written here from the vault's rule, and each is replaced by xvault-aura's export at the
// joint cut: `TRANCHE_KEY_TYPES`, `TRANCHE_PERIOD` and `tranche_allowance`. The amount of a
// period is x's, with its spec reference, and stays when they are replaced.

/// The types of messages of a tranche-key, exactly: a delegated key whose types are these two and
/// no other is one, whatever its mesh kind (xvault-spec XV-60). Replaced by xvault-aura's export at
/// the joint cut.
pub const TRANCHE_KEY_TYPES: [&str; 2] = [
    "/aura.budget.v1.MsgDrawBudget",
    "/aura.budget.v1.MsgSettleTranche",
];

/// The period of a tranche-key's allowance in seconds: 24 hours (aura-spec MS-92). Replaced by
/// xvault-aura's export at the joint cut.
pub const TRANCHE_PERIOD_SECONDS: i64 = 86_400;

/// What a tranche-key's allowance pays in one period, in uakt: 32 000 000, which aura-spec MS-92
/// (version 118) computes as N × L × 0,01 uakt with N = 10 000 and L = 320 000, the heaviest gas
/// limit of a tranche transaction (BU-47); it moves with BU-47. The vault checks only that it is
/// positive, so the number is x's.
pub const TRANCHE_PERIOD_SPEND_LIMIT_UAKT: u128 = 32_000_000;

/// The denomination of [`TRANCHE_PERIOD_SPEND_LIMIT_UAKT`], the vault's rule's `uakt`.
const TRANCHE_PERIOD_DENOM: &str = "uakt";

/// What a tranche-key's allowance pays in one period, as coins.
pub fn tranche_period_spend_limit() -> Vec<ChainCoin> {
    vec![ChainCoin {
        denom: TRANCHE_PERIOD_DENOM.to_owned(),
        amount: TRANCHE_PERIOD_SPEND_LIMIT_UAKT.to_string(),
    }]
}

/// Whether `messages`, the types of a delegated key's scope, are exactly the tranche-key's two.
pub fn is_tranche_key(messages: &[String]) -> bool {
    let held: BTreeSet<&str> = messages.iter().map(String::as_str).collect();

    held.len() == TRANCHE_KEY_TYPES.len()
        && TRANCHE_KEY_TYPES
            .iter()
            .all(|message| held.contains(message))
}

/// The allowance of a tranche-key (aura-spec MS-92, xvault-spec XV-60): an `AllowedMsgAllowance`
/// for `MsgExec` alone over a `PeriodicAllowance` of [`TRANCHE_PERIOD_SECONDS`] and
/// [`TRANCHE_PERIOD_SPEND_LIMIT_UAKT`] a period, with no total limit and nothing the chain keeps in
/// it, `period_can_spend` and `period_reset`, which its first fee sets. Its `basic.expiration` is
/// the term `expiration` of the key's two grants, or unset when they have none: the vault requires
/// one end for a tranche-key. Replaced by xvault-aura's export (`tranche_allowance`) at the joint
/// cut, whose signature this one follows.
pub fn tranche_key_allowance(
    granter: &Address,
    grantee: &Address,
    expiration: Option<UnixTime>,
) -> MsgGrantAllowance {
    let periodic = PeriodicAllowance {
        basic: Some(BasicAllowance {
            spend_limit: Vec::new(),
            expiration: expiration.map(timestamp_of),
        }),
        period: Some(Duration {
            seconds: TRANCHE_PERIOD_SECONDS,
            nanos: 0,
        }),
        period_spend_limit: tranche_period_spend_limit(),
        period_can_spend: Vec::new(),
        period_reset: None,
    };

    MsgGrantAllowance {
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        allowance: Some(any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&periodic)),
            allowed_messages: vec![exec_type_url()],
        })),
    }
}

/// An `authz` grant on the chain.
#[derive(Debug, Clone, PartialEq)]
pub struct GrantOnChain {
    pub granter: Address,
    pub grantee: Address,
    /// The authorization as the chain holds it.
    pub authorization: Any,
    /// The type of the messages it allows, as `MsgRevoke` names them: a
    /// `GenericAuthorization`'s `msg`, `/cosmos.bank.v1beta1.MsgSend` of a `SendAuthorization`,
    /// `/aura.escrow.v1.MsgAccountDeposit` of a `DepositAuthorization`,
    /// `/aura.identity.v1.MsgHostingExec` of a `HostingExecAuthorization` (ID-80);
    /// `None` for an authorization whose type x cannot derive from `aura-chain-sdk`, which x
    /// neither revokes nor moves.
    pub message: Option<String>,
    /// Until when it holds; `None` until it is revoked.
    pub expiration: Option<UnixTime>,
}

impl GrantOnChain {
    fn of_chain(grant: GrantAuthorization) -> Result<Self, Failure> {
        let authorization = grant.authorization.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a grant without an authorization")
        })?;
        let message = match authorization.type_url.as_str() {
            url if url == GenericAuthorization::type_url() => Some(
                GenericAuthorization::decode(authorization.value.as_ref())
                    .map_err(|error| {
                        NODE_ANSWER_UNREADABLE.failure(format!(
                            "a grant's authorization is no {}: {error}",
                            GenericAuthorization::NAME
                        ))
                    })?
                    .msg,
            ),
            url if url == SendAuthorization::type_url() => Some(MsgSend::type_url()),
            url if url == DepositAuthorization::type_url() => Some(MsgAccountDeposit::type_url()),
            url if url == HostingExecAuthorization::type_url() => {
                HostingExecAuthorization::decode(authorization.value.as_ref()).map_err(
                    |error| {
                        NODE_ANSWER_UNREADABLE.failure(format!(
                            "a grant's authorization is no {}: {error}",
                            HostingExecAuthorization::NAME
                        ))
                    },
                )?;

                Some(MsgHostingExec::type_url())
            }
            _ => None,
        };

        Ok(Self {
            granter: address_of(&grant.granter, "a grant's granter")?,
            grantee: address_of(&grant.grantee, "a grant's grantee")?,
            authorization,
            message,
            expiration: grant.expiration.as_ref().map(time_of),
        })
    }

    /// Whether it is a `GenericAuthorization`, which x grants for every type of a scope but
    /// `MsgHostingExec`.
    pub fn is_generic(&self) -> bool {
        self.authorization.type_url == GenericAuthorization::type_url()
    }

    /// Its `HostingExecAuthorization` (ID-80), the authorization x grants for `MsgHostingExec`
    /// alone; `None` for any other authorization.
    pub fn hosting_exec(&self) -> Option<HostingExecAuthorization> {
        (self.authorization.type_url == HostingExecAuthorization::type_url())
            .then(|| HostingExecAuthorization::decode(self.authorization.value.as_ref()).ok())
            .flatten()
    }

    /// The grant of the same authorization with the budget subject `subject`, `None` for the
    /// organization's root: a `HostingExecAuthorization` names it (ID-80); any other
    /// authorization stays as it is.
    pub fn with_budget_subject(&self, subject: Option<Subject>) -> Self {
        let Some(hosting_exec) = self.hosting_exec() else {
            return self.clone();
        };

        Self {
            authorization: any_of(&HostingExecAuthorization {
                budget_subject: subject,
                ..hosting_exec
            }),
            ..self.clone()
        }
    }

    /// The type of the messages it allows, or its authorization's type when x cannot derive
    /// them: what a plan says of it.
    pub fn described(&self) -> String {
        self.message
            .clone()
            .unwrap_or_else(|| format!("an authorization {}", self.authorization.type_url))
    }

    /// The grant from `granter`, of the same authorization to the same grantee, until
    /// `expiration`: a renewal's new term, or the same term from a new key.
    pub fn granted_by(&self, granter: &Address, expiration: Option<UnixTime>) -> MsgGrant {
        MsgGrant {
            granter: granter.to_string(),
            grantee: self.grantee.to_string(),
            grant: Some(Grant {
                authorization: Some(self.authorization.clone()),
                expiration: expiration.map(timestamp_of),
            }),
        }
    }

    /// Its revocation, which its granter signs, by the type of the messages it allows; `None`
    /// when x cannot derive that type: `MsgRevoke` never names an authorization's own type.
    pub fn revoked(&self) -> Option<MsgRevoke> {
        self.message.as_ref().map(|message| MsgRevoke {
            granter: self.granter.to_string(),
            grantee: self.grantee.to_string(),
            msg_type_url: message.clone(),
        })
    }
}

/// A delegated key of the signer's list of keys whose scope names the identity in question: its
/// address, the types of messages of its scope and the inner types of its `MsgHostingExec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegatedKey {
    pub address: Address,
    pub messages: Vec<String>,
    /// The types its `MsgHostingExec` may execute (ID-74); empty without `MsgHostingExec`.
    pub hosting_exec_messages: Vec<String>,
}

impl DelegatedKey {
    /// Whether `grant` is a delegation of this key: to its address, a `GenericAuthorization` of
    /// a type of its scope other than `MsgHostingExec`, or a `HostingExecAuthorization` when
    /// `MsgHostingExec` is in its scope, whose types are among the key's inner types.
    fn delegates(&self, grant: &GrantOnChain) -> bool {
        if self.address != grant.grantee {
            return false;
        }
        let in_scope = |message: &String| self.messages.contains(message);
        let hosting_exec = MsgHostingExec::type_url();

        if grant.is_generic() {
            return grant
                .message
                .as_ref()
                .is_some_and(|message| *message != hosting_exec && in_scope(message));
        }

        grant.hosting_exec().is_some_and(|authorization| {
            in_scope(&hosting_exec)
                && !authorization.msg_type_urls.is_empty()
                && authorization
                    .msg_type_urls
                    .iter()
                    .all(|inner| self.hosting_exec_messages.contains(inner))
        })
    }
}

/// The delegations of one granter (decisions X-30, X-31): for each delegated key of the signer's
/// list of keys whose scope names the identity, the granter's `GenericAuthorization` grants to it
/// of types of its scope, its `HostingExecAuthorization` grant on `MsgHostingExec` whose types
/// are among the key's inner types (ID-80), and the pair's fee allowance when x reads its shape.
/// These are what the vault signs without a term, to its own delegated keys, so a renewal and a
/// move touch these only; every other grant and allowance of the granter stays as it is.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DelegationGrants {
    pub pairs: Vec<DelegationPair>,
    /// The granter's other grants, which x leaves untouched.
    pub untouched_grants: Vec<GrantOnChain>,
    /// The granter's other allowances, which x leaves untouched.
    pub untouched_allowances: Vec<AllowanceOnChain>,
}

/// One delegated key's grants from one granter.
#[derive(Debug, Clone, PartialEq)]
pub struct DelegationPair {
    pub grantee: Address,
    /// Whether the delegated key is a tranche-key: its types are exactly the two of
    /// [`TRANCHE_KEY_TYPES`], so its allowance is the periodic one.
    pub tranche_key: bool,
    /// Its fee allowance; `None` when it holds none, or one whose shape x does not read, which
    /// stays untouched.
    pub allowance: Option<AllowanceOnChain>,
    /// Its `GenericAuthorization` grants of types of its scope, and its
    /// `HostingExecAuthorization` of `MsgHostingExec`.
    pub grants: Vec<GrantOnChain>,
}

/// The delegated keys of `identity` on the signer's list of keys: those whose scope names it.
pub async fn delegated_keys_of(
    signer: &dyn SignerRead,
    identity: &str,
) -> Result<Vec<DelegatedKey>, Failure> {
    Ok(signer
        .keys()
        .await?
        .into_iter()
        .filter_map(|key| {
            key.delegation
                .filter(|delegation| delegation.identity == identity)
                .map(|delegation| DelegatedKey {
                    address: key.public_key.address(),
                    messages: delegation.messages,
                    hosting_exec_messages: delegation.hosting_exec_messages,
                })
        })
        .collect())
}

impl DelegationGrants {
    /// The grants and allowances of one granter, sorted into the delegations of `delegated`, the
    /// delegated keys of the identity, and the rest.
    pub fn of(
        grants: Vec<GrantOnChain>,
        allowances: Vec<AllowanceOnChain>,
        delegated: &[DelegatedKey],
    ) -> Self {
        let mut sorted = Self::default();
        let pair_of = |grantee: &Address, sorted: &mut Self| -> Option<usize> {
            let key = delegated.iter().find(|key| key.address == *grantee)?;
            match sorted
                .pairs
                .iter()
                .position(|pair| pair.grantee == *grantee)
            {
                Some(index) => Some(index),
                None => {
                    sorted.pairs.push(DelegationPair {
                        grantee: grantee.clone(),
                        tranche_key: is_tranche_key(&key.messages),
                        allowance: None,
                        grants: Vec::new(),
                    });
                    Some(sorted.pairs.len() - 1)
                }
            }
        };
        for grant in grants {
            let scoped = delegated.iter().any(|key| key.delegates(&grant));
            match scoped
                .then(|| pair_of(&grant.grantee, &mut sorted))
                .flatten()
            {
                Some(index) => sorted.pairs[index].grants.push(grant),
                None => sorted.untouched_grants.push(grant),
            }
        }
        for allowance in allowances {
            let index = allowance
                .readable
                .then(|| pair_of(&allowance.grantee, &mut sorted))
                .flatten();
            match index {
                Some(index) => sorted.pairs[index].allowance = Some(allowance),
                None => sorted.untouched_allowances.push(allowance),
            }
        }

        sorted
    }
}

/// The revocation of a tranche-key's delegation, one consent of exactly three messages the vault
/// takes (xvault-spec XV-60, aura-spec MS-92): `MsgRevoke` of `MsgDrawBudget`, `MsgRevoke` of
/// `MsgSettleTranche` and `MsgRevokeAllowance`, from `granter` to `grantee`, in this order. A lone
/// revocation, or one without the allowance's, is refused before the window. Replaced by
/// xvault-aura's export (`tranche_revocation`) at the joint cut.
pub fn tranche_key_revocation(granter: &Address, grantee: &Address) -> Vec<Any> {
    let mut messages: Vec<Any> = TRANCHE_KEY_TYPES
        .iter()
        .map(|message| {
            any_of(&MsgRevoke {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                msg_type_url: (*message).to_owned(),
            })
        })
        .collect();
    messages.push(any_of(&MsgRevokeAllowance {
        granter: granter.to_string(),
        grantee: grantee.to_string(),
    }));

    messages
}

impl DelegationPair {
    /// The grant from `granter` of this pair's fee allowance, as a renewal or a move gives it: a
    /// tranche-key's is the periodic allowance with the term `expiration`, built again from
    /// nothing, whatever shape the chain holds (a `--spend-limit` is no limit of it, and the
    /// `period_can_spend` and `period_reset` the chain set are not copied); any other key's is the
    /// allowance it holds with the limit `spend_limit` and no term, or the basic allowance when it
    /// holds none.
    pub fn allowance_granted_by(
        &self,
        granter: &Address,
        spend_limit: Vec<ChainCoin>,
        expiration: Option<UnixTime>,
    ) -> MsgGrantAllowance {
        match (&self.allowance, self.tranche_key) {
            (_, true) => tranche_key_allowance(granter, &self.grantee, expiration),
            (Some(allowance), false) => allowance.granted_by(granter, spend_limit),
            (None, false) => basic_allowance_for_exec(granter, &self.grantee, spend_limit),
        }
    }
}

/// A fee allowance on the chain.
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceOnChain {
    pub granter: Address,
    pub grantee: Address,
    /// The allowance as the chain holds it.
    pub allowance: Any,
    /// What it may still pay: the chain lowers it by every fee it paid; empty for no limit, as
    /// the chain holds it.
    pub spend_limit: Vec<ChainCoin>,
    /// Until when it pays; `None` until it is revoked.
    pub expiration: Option<UnixTime>,
    /// The types of messages it pays for; empty for every type.
    pub allowed_messages: Vec<String>,
    /// Whether x reads its shape: a `BasicAllowance` or a `PeriodicAllowance`, alone or inside
    /// one `AllowedMsgAllowance`. Of another, x knows only the pair and the type: no limit, no
    /// term and no types are read, and x neither moves nor renews it.
    pub readable: bool,
}

/// What a `PeriodicAllowance` holds, as the chain shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodicOnChain {
    pub period_seconds: i64,
    pub period_spend_limit: Vec<ChainCoin>,
    /// What the period may still pay; `None` until the first fee it pays, which the keeper of
    /// `x/feegrant` v0.2.0 leaves to `Accept`.
    pub period_can_spend: Option<Vec<ChainCoin>>,
    /// When the period ends; `None` until the first fee, which the chain shows as year 1.
    pub period_reset: Option<UnixTime>,
}

/// The seconds of Go's zero time, 0001-01-01T00:00:00Z, which an unset `period_reset` is.
const GO_ZERO_TIME_SECONDS: i64 = -62_135_596_800;

impl AllowanceOnChain {
    /// Its period, when it is a `PeriodicAllowance`, alone or inside an `AllowedMsgAllowance`.
    pub fn periodic(&self) -> Option<PeriodicOnChain> {
        let mut any = self.allowance.clone();
        if any.type_url == AllowedMsgAllowance::type_url() {
            any = AllowedMsgAllowance::decode(any.value.as_ref())
                .ok()?
                .allowance?;
        }
        if any.type_url != PeriodicAllowance::type_url() {
            return None;
        }
        let periodic = PeriodicAllowance::decode(any.value.as_ref()).ok()?;
        let reset = periodic
            .period_reset
            .as_ref()
            .filter(|time| time.seconds > GO_ZERO_TIME_SECONDS)
            .map(time_of);

        Some(PeriodicOnChain {
            period_seconds: periodic.period.map_or(0, |period| period.seconds),
            period_spend_limit: periodic.period_spend_limit,
            period_can_spend: reset.map(|_| periodic.period_can_spend),
            period_reset: reset,
        })
    }

    fn of_chain(grant: FeeGrant) -> Result<Self, Failure> {
        let allowance = grant.allowance.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a fee grant without an allowance")
        })?;
        let read = basic_of(&allowance).ok();
        let readable = read.is_some();
        let (basic, allowed_messages) = read.unwrap_or_default();

        Ok(Self {
            granter: address_of(&grant.granter, "a fee grant's granter")?,
            grantee: address_of(&grant.grantee, "a fee grant's grantee")?,
            spend_limit: basic.spend_limit,
            expiration: basic.expiration.as_ref().map(time_of),
            allowed_messages,
            allowance,
            readable,
        })
    }

    /// The grant from `granter` of the same allowance to the same grantee, with the spend
    /// limit `spend_limit` and no term: a renewal's new limit, or what is left of it from a new
    /// key. The types it pays for stay.
    pub fn granted_by(&self, granter: &Address, spend_limit: Vec<ChainCoin>) -> MsgGrantAllowance {
        MsgGrantAllowance {
            granter: granter.to_string(),
            grantee: self.grantee.to_string(),
            allowance: Some(without_term(&self.allowance, spend_limit)),
        }
    }

    /// Its revocation, which its granter signs.
    pub fn revoked(&self) -> MsgRevokeAllowance {
        MsgRevokeAllowance {
            granter: self.granter.to_string(),
            grantee: self.grantee.to_string(),
        }
    }
}

/// The allowance `x` grants a delegated key whose types are `scope` (decision X-30): for a
/// tranche-key the periodic allowance of aura-spec MS-92 with the term `expiration` of its grants
/// ([`tranche_key_allowance`]), which takes no `spend_limit`; for any other key only its
/// `MsgExec`, up to `spend_limit`, without a term.
pub fn allowance_for_exec(
    granter: &Address,
    grantee: &Address,
    scope: &[String],
    spend_limit: Vec<ChainCoin>,
    expiration: Option<UnixTime>,
) -> MsgGrantAllowance {
    if is_tranche_key(scope) {
        return tranche_key_allowance(granter, grantee, expiration);
    }

    basic_allowance_for_exec(granter, grantee, spend_limit)
}

/// The allowance of every delegated key but a tranche-key's: only its `MsgExec`, up to
/// `spend_limit`, without a term.
fn basic_allowance_for_exec(
    granter: &Address,
    grantee: &Address,
    spend_limit: Vec<ChainCoin>,
) -> MsgGrantAllowance {
    let basic = BasicAllowance {
        spend_limit,
        expiration: None,
    };

    MsgGrantAllowance {
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        allowance: Some(any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&basic)),
            allowed_messages: vec![exec_type_url()],
        })),
    }
}

/// The `authz` grant of `message` from `granter` to `grantee` until `expiration`, or until it is
/// revoked: a `GenericAuthorization`, which x grants for every type but `MsgHostingExec`
/// ([`hosting_exec_grant`]).
pub fn generic_grant(
    granter: &Address,
    grantee: &Address,
    message: &str,
    expiration: Option<UnixTime>,
) -> MsgGrant {
    MsgGrant {
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        grant: Some(Grant {
            authorization: Some(any_of(&GenericAuthorization {
                msg: message.to_owned(),
            })),
            expiration: expiration.map(timestamp_of),
        }),
    }
}

/// The `authz` grant of `MsgHostingExec` from `granter` to `grantee` until `expiration`, or until
/// it is revoked: a `HostingExecAuthorization` (ID-80) whose list is exactly `inner`, the inner
/// types of the grantee's scope, charging the budget subject `subject`, the organization's root
/// when `None`. x never grants a `GenericAuthorization` on `MsgHostingExec`, which would let it
/// execute every type of ID-74.
pub fn hosting_exec_grant(
    granter: &Address,
    grantee: &Address,
    inner: &[String],
    subject: Option<Subject>,
    expiration: Option<UnixTime>,
) -> MsgGrant {
    MsgGrant {
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        grant: Some(Grant {
            authorization: Some(any_of(&HostingExecAuthorization {
                msg_type_urls: inner.to_vec(),
                budget_subject: subject,
            })),
            expiration: expiration.map(timestamp_of),
        }),
    }
}

/// A budget subject as a plan and a contract say its kind: `identity` or `service`; `unknown`
/// for a kind this x does not know.
pub fn subject_kind_text(subject: &Subject) -> &'static str {
    match SubjectKind::try_from(subject.kind) {
        Ok(SubjectKind::Service) => "service",
        Ok(SubjectKind::Identity) => "identity",
        _ => "unknown",
    }
}

/// The contract's form of the budget subject `subject` of a grant.
pub fn budget_subject_contract(subject: &Subject) -> BudgetSubject {
    BudgetSubject {
        kind: subject_kind_text(subject).to_owned(),
        id: DecimalString::from(u128::from(subject.id)),
    }
}

/// The contract's expiration of a grant that ends at `expiration`, or holds until it is revoked.
pub fn expiration_of(expiration: Option<UnixTime>) -> GrantExpiration {
    match expiration {
        None => GrantExpiration::UntilRevoked,
        Some(time) => GrantExpiration::At {
            time: time.to_string(),
        },
    }
}

/// A term as a plan says it: `until revoked` or `until <time>`.
pub fn term_text(expiration: Option<UnixTime>) -> String {
    match expiration {
        None => "until revoked".to_owned(),
        Some(time) => format!("until {time}"),
    }
}

/// `coins` as the chain writes them, `5000000uakt,7uatom`.
pub fn coins_text(coins: &[ChainCoin]) -> String {
    coins
        .iter()
        .map(|coin| format!("{}{}", coin.amount, coin.denom))
        .collect::<Vec<_>>()
        .join(",")
}

/// The limit of an allowance as a contract shows it: its coins as the chain writes them, or
/// `None` for an allowance without a limit.
pub fn limit_text(coins: &[ChainCoin]) -> Option<String> {
    (!coins.is_empty()).then(|| coins_text(coins))
}

impl ChainRead {
    /// The time of the chain's last block, from its node's status: the time its queries and its
    /// next block's `BeginBlocker` and `EndBlocker` measure a grant's expiration against.
    pub async fn last_block_time(&self) -> Result<UnixTime, Failure> {
        let status = self.status().await?;

        UnixTime::parse(&status.block_time).map_err(|problem| {
            NODE_ANSWER_UNREADABLE.failure(format!("the time of the node's last block: {problem}"))
        })
    }

    /// The grants and allowances of `granter`, sorted into the delegations of `delegated` and
    /// the rest.
    pub async fn delegation_grants_of(
        &self,
        granter: &Address,
        delegated: &[DelegatedKey],
    ) -> Result<DelegationGrants, ChainError> {
        Ok(DelegationGrants::of(
            self.grants_of_granter(granter).await?,
            self.allowances_of_granter(granter).await?,
            delegated,
        ))
    }

    /// The fee allowance of `granter` to `grantee`, or `None` when the pair holds none: the
    /// module's `Allowance`, which answers a missing one with its `not found` wrapped in an
    /// internal gRPC status.
    pub async fn allowance_of_pair(
        &self,
        granter: &Address,
        grantee: &Address,
    ) -> Result<Option<AllowanceOnChain>, ChainError> {
        let request = QueryAllowanceRequest {
            granter: granter.to_string(),
            grantee: grantee.to_string(),
        };
        match self.query(ALLOWANCE, &request).await {
            Ok(answer) => Ok(answer
                .allowance
                .map(AllowanceOnChain::of_chain)
                .transpose()?),
            Err(ChainError::Refused(refusal)) if refusal.log.contains(FEE_GRANT_NOT_FOUND) => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Every `authz` grant of `granter`, through every page.
    pub async fn grants_of_granter(
        &self,
        granter: &Address,
    ) -> Result<Vec<GrantOnChain>, ChainError> {
        let grants = self
            .query_every_page(
                GRANTER_GRANTS,
                |pagination| QueryGranterGrantsRequest {
                    granter: granter.to_string(),
                    pagination: Some(pagination),
                },
                |answer| (answer.grants, answer.pagination),
            )
            .await?;

        Ok(grants
            .into_iter()
            .map(GrantOnChain::of_chain)
            .collect::<Result<_, _>>()?)
    }

    /// Every `authz` grant to `grantee`, through every page.
    pub async fn grants_of_grantee(
        &self,
        grantee: &Address,
    ) -> Result<Vec<GrantOnChain>, ChainError> {
        let grants = self
            .query_every_page(
                GRANTEE_GRANTS,
                |pagination| QueryGranteeGrantsRequest {
                    grantee: grantee.to_string(),
                    pagination: Some(pagination),
                },
                |answer| (answer.grants, answer.pagination),
            )
            .await?;

        Ok(grants
            .into_iter()
            .map(GrantOnChain::of_chain)
            .collect::<Result<_, _>>()?)
    }

    /// Every fee allowance of `granter`, through every page.
    pub async fn allowances_of_granter(
        &self,
        granter: &Address,
    ) -> Result<Vec<AllowanceOnChain>, ChainError> {
        let allowances = self
            .query_every_page(
                ALLOWANCES_BY_GRANTER,
                |pagination| QueryAllowancesByGranterRequest {
                    granter: granter.to_string(),
                    pagination: Some(pagination),
                },
                |answer| (answer.allowances, answer.pagination),
            )
            .await?;

        Ok(allowances
            .into_iter()
            .map(AllowanceOnChain::of_chain)
            .collect::<Result<_, _>>()?)
    }

    /// Every fee allowance to `grantee`, through every page.
    pub async fn allowances_of_grantee(
        &self,
        grantee: &Address,
    ) -> Result<Vec<AllowanceOnChain>, ChainError> {
        let allowances = self
            .query_every_page(
                ALLOWANCES,
                |pagination| QueryAllowancesRequest {
                    grantee: grantee.to_string(),
                    pagination: Some(pagination),
                },
                |answer| (answer.allowances, answer.pagination),
            )
            .await?;

        Ok(allowances
            .into_iter()
            .map(AllowanceOnChain::of_chain)
            .collect::<Result<_, _>>()?)
    }
}

/// The `BasicAllowance` at the heart of `allowance` and the types it pays for: a
/// `BasicAllowance` itself, the `basic` of a `PeriodicAllowance`, or either inside an
/// `AllowedMsgAllowance`. `node_answer_unreadable` for any other.
fn basic_of(allowance: &Any) -> Result<(BasicAllowance, Vec<String>), Failure> {
    let unreadable = |problem: String| NODE_ANSWER_UNREADABLE.failure(problem);
    let decoded = |name: &str, error: prost::DecodeError| {
        unreadable(format!("a fee grant's allowance is no {name}: {error}"))
    };
    let value = allowance.value.as_ref();

    match allowance.type_url.as_str() {
        url if url == BasicAllowance::type_url() => Ok((
            BasicAllowance::decode(value).map_err(|error| decoded(BasicAllowance::NAME, error))?,
            Vec::new(),
        )),
        url if url == PeriodicAllowance::type_url() => Ok((
            PeriodicAllowance::decode(value)
                .map_err(|error| decoded(PeriodicAllowance::NAME, error))?
                .basic
                .unwrap_or_default(),
            Vec::new(),
        )),
        url if url == AllowedMsgAllowance::type_url() => {
            let allowed = AllowedMsgAllowance::decode(value)
                .map_err(|error| decoded(AllowedMsgAllowance::NAME, error))?;
            let inner = allowed.allowance.ok_or_else(|| {
                unreadable("an AllowedMsgAllowance of the chain holds no allowance".to_owned())
            })?;
            if inner.type_url == AllowedMsgAllowance::type_url() {
                return Err(unreadable(
                    "an AllowedMsgAllowance of the chain holds another".to_owned(),
                ));
            }
            let (basic, _) = basic_of(&inner)?;

            Ok((basic, allowed.allowed_messages))
        }
        other => Err(unreadable(format!(
            "a fee grant's allowance is a {other}, which x does not read"
        ))),
    }
}

/// `allowance` with the spend limit `spend_limit` and no term, for a delegated key that is no
/// tranche-key: the `BasicAllowance` at its heart changed, every `AllowedMsgAllowance` around it
/// kept. A `PeriodicAllowance` becomes the basic one: the vault takes no other shape for such a
/// key (xvault-spec XV-60), and the limit of its period is no total limit.
fn without_term(allowance: &Any, spend_limit: Vec<ChainCoin>) -> Any {
    let value = allowance.value.as_ref();

    match allowance.type_url.as_str() {
        url if url == AllowedMsgAllowance::type_url() => {
            let allowed = AllowedMsgAllowance::decode(value).unwrap_or_default();
            let inner = allowed
                .allowance
                .as_ref()
                .map(|inner| without_term(inner, spend_limit.clone()));
            any_of(&AllowedMsgAllowance {
                allowance: inner,
                ..allowed
            })
        }
        _ => any_of(&BasicAllowance {
            spend_limit,
            expiration: None,
        }),
    }
}

fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// The address the chain answered in `field`.
fn address_of(text: &str, field: &str) -> Result<Address, Failure> {
    Address::parse(text)
        .map_err(|problem| NODE_ANSWER_UNREADABLE.failure(format!("{field}: {problem}")))
}

/// The moment of a protobuf timestamp of the chain.
pub fn time_of(timestamp: &Timestamp) -> UnixTime {
    UnixTime {
        seconds: timestamp.seconds,
        nanoseconds: u32::try_from(timestamp.nanos).unwrap_or(0),
    }
}

/// The protobuf timestamp of a moment.
pub fn timestamp_of(time: UnixTime) -> Timestamp {
    Timestamp {
        seconds: time.seconds,
        nanos: i32::try_from(time.nanoseconds).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uakt(amount: &str) -> ChainCoin {
        ChainCoin {
            denom: "uakt".to_owned(),
            amount: amount.to_owned(),
        }
    }

    #[test]
    fn an_allowance_moves_with_its_types_its_new_limit_and_no_term() {
        let basic = BasicAllowance {
            spend_limit: vec![uakt("5")],
            expiration: Some(Timestamp {
                seconds: 9,
                nanos: 0,
            }),
        };
        let allowed = any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&basic)),
            allowed_messages: vec![exec_type_url()],
        });
        let (read, types) = basic_of(&allowed).unwrap();
        assert_eq!(read, basic);
        assert_eq!(types, [exec_type_url()]);

        let moved = without_term(&allowed, vec![uakt("3")]);
        let (moved_basic, moved_types) = basic_of(&moved).unwrap();
        assert_eq!(moved.type_url, AllowedMsgAllowance::type_url());
        assert_eq!(moved_types, [exec_type_url()]);
        assert_eq!(moved_basic.spend_limit, [uakt("3")]);
        assert_eq!(moved_basic.expiration, None);

        // A periodic allowance of a key that is no tranche-key is the basic one the vault takes
        // for it: x grants no other shape to such a key, and the limit of a period is no total.
        let periodic = any_of(&PeriodicAllowance {
            basic: Some(basic.clone()),
            period_spend_limit: vec![uakt("1")],
            ..Default::default()
        });
        let moved = without_term(&periodic, vec![uakt("2")]);
        assert_eq!(moved.type_url, BasicAllowance::type_url());
        let kept = BasicAllowance::decode(moved.value.as_ref()).unwrap();
        assert_eq!(kept.spend_limit, [uakt("2")]);
        assert_eq!(kept.expiration, None);
    }

    /// The type set of a tranche-key (xvault-spec XV-60): exactly the two types, in any order.
    #[test]
    fn a_tranche_key_has_exactly_the_two_types() {
        let types = |texts: &[&str]| -> Vec<String> {
            texts.iter().map(|text| (*text).to_owned()).collect()
        };
        let draw = "/aura.budget.v1.MsgDrawBudget";
        let settle = "/aura.budget.v1.MsgSettleTranche";

        assert!(is_tranche_key(&types(&[draw, settle])));
        assert!(is_tranche_key(&types(&[settle, draw])));
        assert!(!is_tranche_key(&types(&[draw])));
        assert!(!is_tranche_key(&types(&[settle])));
        assert!(!is_tranche_key(&types(&[])));
        assert!(!is_tranche_key(&types(&[
            draw,
            settle,
            "/aura.service.v1.MsgCreateService"
        ])));
        assert!(!is_tranche_key(&types(&[
            draw,
            "/aura.budget.v1.MsgCancelTranche"
        ])));
    }

    /// The consent of a tranche-key (aura-spec MS-92, xvault-spec XV-60), field by field as the
    /// vault's rule writes it: `AllowedMsgAllowance` for `MsgExec` over a `PeriodicAllowance` with
    /// no total limit, the term of the grants or none, 86400 seconds, 32000000 uakt a period, and
    /// nothing that the chain keeps.
    #[test]
    fn a_tranche_key_s_allowance_is_the_periodic_shape_of_the_vault() {
        let granter = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let grantee = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let term = UnixTime {
            seconds: 1_799_539_200,
            nanoseconds: 0,
        };
        for expiration in [Some(term), None] {
            let granted = tranche_key_allowance(&granter, &grantee, expiration);
            assert_eq!(granted.granter, granter.to_string());
            assert_eq!(granted.grantee, grantee.to_string());
            let outer = granted.allowance.expect("an allowance");
            assert_eq!(outer.type_url, AllowedMsgAllowance::type_url());
            let allowed = AllowedMsgAllowance::decode(outer.value.as_ref()).unwrap();
            assert_eq!(allowed.allowed_messages, [exec_type_url()]);
            let inner = allowed.allowance.expect("an allowance inside");
            assert_eq!(inner.type_url, PeriodicAllowance::type_url());
            let periodic = PeriodicAllowance::decode(inner.value.as_ref()).unwrap();

            assert_eq!(
                periodic.basic,
                Some(BasicAllowance {
                    spend_limit: Vec::new(),
                    expiration: expiration.map(timestamp_of),
                })
            );
            assert_eq!(
                periodic.period,
                Some(pbjson_types::Duration {
                    seconds: 86_400,
                    nanos: 0
                })
            );
            assert_eq!(periodic.period_spend_limit, [uakt("32000000")]);
            assert!(periodic.period_can_spend.is_empty());
            assert_eq!(periodic.period_reset, None);
        }
    }

    /// The revocation of a tranche-key is the three messages of the vault's rule, in its order.
    #[test]
    fn a_tranche_key_is_revoked_by_the_three_messages_of_the_vault() {
        use aura_chain_sdk::cosmos::authz::v1beta1::MsgRevoke;
        use aura_chain_sdk::cosmos::feegrant::v1beta1::MsgRevokeAllowance;

        let granter = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let grantee = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let revoked = tranche_key_revocation(&granter, &grantee);

        assert_eq!(revoked.len(), 3);
        for (any, message) in revoked.iter().zip(TRANCHE_KEY_TYPES) {
            assert_eq!(any.type_url, MsgRevoke::type_url());
            let revoke = MsgRevoke::decode(any.value.as_ref()).unwrap();
            assert_eq!(revoke.granter, granter.to_string());
            assert_eq!(revoke.grantee, grantee.to_string());
            assert_eq!(revoke.msg_type_url, message);
        }
        assert_eq!(revoked[2].type_url, MsgRevokeAllowance::type_url());
        let allowance = MsgRevokeAllowance::decode(revoked[2].value.as_ref()).unwrap();
        assert_eq!(allowance.granter, granter.to_string());
        assert_eq!(allowance.grantee, grantee.to_string());
    }

    /// `allowance_for_exec` chooses the shape by the grantee's types: the periodic allowance for
    /// a tranche-key, whose `--spend-limit` it ignores, the basic one for every other key.
    #[test]
    fn the_shape_of_an_allowance_follows_the_grantee_s_types() {
        let granter = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let grantee = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let scope = |texts: &[&str]| -> Vec<String> {
            texts.iter().map(|text| (*text).to_owned()).collect()
        };
        let draw = "/aura.budget.v1.MsgDrawBudget";
        let settle = "/aura.budget.v1.MsgSettleTranche";

        let tranche = allowance_for_exec(
            &granter,
            &grantee,
            &scope(&[draw, settle]),
            vec![uakt("5")],
            None,
        );
        assert_eq!(
            tranche,
            tranche_key_allowance(&granter, &grantee, None),
            "a tranche-key's limit is the period's, not the request's"
        );
        for other in [
            scope(&[draw]),
            scope(&[draw, settle, "/aura.service.v1.MsgCreateService"]),
        ] {
            let granted = allowance_for_exec(&granter, &grantee, &other, vec![uakt("5")], None);
            let outer = granted.allowance.expect("an allowance");
            let allowed = AllowedMsgAllowance::decode(outer.value.as_ref()).unwrap();
            let inner = allowed.allowance.expect("an allowance inside");
            assert_eq!(inner.type_url, BasicAllowance::type_url());
            let basic = BasicAllowance::decode(inner.value.as_ref()).unwrap();
            assert_eq!(basic.spend_limit, [uakt("5")]);
            assert_eq!(basic.expiration, None);
        }
    }

    /// The period of an allowance as `grant list` shows it: none for a basic one; for a periodic
    /// one the period and its limit, and `period_can_spend` and `period_reset` only once the
    /// first fee set them, the chain showing the reset until then as Go's zero time.
    #[test]
    fn a_periodic_allowance_shows_its_period_and_what_the_first_fee_set() {
        let granter = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let grantee = Address::parse("aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye").unwrap();
        let on_chain = |allowance: Any| AllowanceOnChain {
            granter: granter.clone(),
            grantee: grantee.clone(),
            allowance,
            spend_limit: Vec::new(),
            expiration: None,
            allowed_messages: vec![exec_type_url()],
            readable: true,
        };
        let held = |reset: Option<i64>, can_spend: Vec<ChainCoin>| {
            let periodic = PeriodicAllowance {
                basic: Some(BasicAllowance::default()),
                period: Some(pbjson_types::Duration {
                    seconds: 86_400,
                    nanos: 0,
                }),
                period_spend_limit: vec![uakt("32000000")],
                period_can_spend: can_spend,
                period_reset: reset.map(|seconds| Timestamp { seconds, nanos: 0 }),
            };

            on_chain(any_of(&AllowedMsgAllowance {
                allowance: Some(any_of(&periodic)),
                allowed_messages: vec![exec_type_url()],
            }))
        };

        let basic = on_chain(any_of(&BasicAllowance::default()));
        assert_eq!(basic.periodic(), None);
        for unset in [None, Some(-62_135_596_800)] {
            let shown = held(unset, Vec::new()).periodic().unwrap();
            assert_eq!(shown.period_seconds, 86_400);
            assert_eq!(shown.period_spend_limit, [uakt("32000000")]);
            assert_eq!((shown.period_can_spend, shown.period_reset), (None, None));
        }
        let shown = held(Some(1_800_000_000), vec![uakt("31000000")])
            .periodic()
            .unwrap();
        assert_eq!(shown.period_can_spend, Some(vec![uakt("31000000")]));
        assert_eq!(shown.period_reset.unwrap().seconds, 1_800_000_000);
    }

    #[test]
    fn an_allowance_x_does_not_read_is_node_answer_unreadable() {
        let other = Any {
            type_url: "/cosmos.feegrant.v1beta1.Unknown".to_owned(),
            value: Vec::new().into(),
        };

        assert_eq!(
            basic_of(&other).unwrap_err().code,
            NODE_ANSWER_UNREADABLE.code
        );
    }
}
