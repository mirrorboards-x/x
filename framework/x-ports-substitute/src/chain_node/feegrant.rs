//! The SDK's `x/feegrant` on the substitute node (`cosmossdk.io/x/feegrant` v0.2.0): a
//! `BasicAllowance` with an optional spend limit and expiration, or a `PeriodicAllowance`, each
//! alone or inside an `AllowedMsgAllowance` that names the types of messages it pays for;
//! `MsgGrantAllowance`, which refuses a second allowance of the same granter and grantee;
//! `MsgRevokeAllowance`; the fee of a transaction whose `fee.granter` is set, taken from the
//! granter's account through the allowance, which shrinks by it and is removed once its spend
//! limit is used up (`UseGrantedFees`); and the queries `Allowance`, `Allowances` and
//! `AllowancesByGranter`.
//!
//! The store keeps, beside the allowances, the module's queue of their expirations, which the
//! `EndBlocker` reads at the end of every block (`RemoveExpiredAllowances`): it takes the keys of
//! the queue whose expiration is before the block's time, at most 200 a block in the store's
//! order, and deletes each key and whatever allowance its pair holds then. The substitute keeps
//! the module's fault in `revokeAllowance`, which `MsgRevokeAllowance` and the removal of a used-up
//! allowance both run: `GrantAllowance` puts the key of an allowance with an expiration under
//! `FeeAllowanceKey(granter, grantee)`, and `revokeAllowance` deletes the key built from
//! `FeeAllowanceKey(grantee, granter)`, the pair the other way round. The key of a revoked
//! allowance stays, so at its expiration the `EndBlocker` deletes the allowance the pair holds
//! then, one granted after the revocation too, with an expiration or without; the revocation
//! deletes instead the key of the opposite pair's allowance of the same expiration, which then
//! outlives it until it is used, `fee allowance expired`, or revoked.
//!
//! A `PeriodicAllowance` is modelled as the SDK's `Accept` and `tryResetPeriod` do, and its
//! `ValidateBasic`. The grant stores it as it is given: the keeper sets neither `period_can_spend`
//! nor `period_reset` (only the SDK's command line client does), so both are unset until the first
//! fee it pays, whose block's time is not before the unset reset, a year 1 time, and starts the
//! first period: `period_can_spend` becomes the period's limit, the lesser of it and what is left
//! of the total limit when there is one, and `period_reset` one period after that block. The
//! fee lowers `period_can_spend` and the total limit; one above what is left of the period is
//! `period limit` of `fee limit exceeded`, and one above the total `absolute limit`; once a block's
//! time is not before `period_reset`, the next fee starts a new period from the last reset when it
//! is within one period of it, else from that block. An expiration passed is `absolute limit`
//! of `fee allowance expired`. What the substitute does not model: the gas the SDK charges to
//! read and write an allowance, `Accept`'s events, and the grantee's `BlockedAddr` refusal.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, Grant, MsgGrantAllowance, MsgGrantAllowanceResponse,
    MsgRevokeAllowance, MsgRevokeAllowanceResponse, PeriodicAllowance, QueryAllowanceRequest,
    QueryAllowanceResponse, QueryAllowancesByGranterRequest, QueryAllowancesByGranterResponse,
    QueryAllowancesRequest, QueryAllowancesResponse,
};
use pbjson_types::{Any, Duration, Timestamp};
use prost::Name;
use x_core::Address;
use x_ports::chain::grants::{ALLOWANCE, ALLOWANCES, ALLOWANCES_BY_GRANTER};
use x_ports::chain::{ChainRefusal, RegisteredError};
use x_ports::clock::UnixTime;

use super::{
    GrpcCode, NodeError, NodeRefusal, SDK_INVALID_ADDRESS, SDK_INVALID_COINS, SDK_INVALID_REQUEST,
    SDK_INVALID_TYPE, SDK_NOT_FOUND, SubstituteNode, any_of, decode_any, decode_request, page_of,
    time_of,
};

/// The errors of `x/feegrant` (`errors.go`).
const fn feegrant_error(code: u32, description: &'static str) -> NodeError {
    NodeError {
        registered: RegisteredError {
            codespace: "feegrant",
            code,
            description,
        },
        grpc: GrpcCode::Unknown,
    }
}

pub const FEEGRANT_FEE_LIMIT_EXCEEDED: NodeError = feegrant_error(2, "fee limit exceeded");
pub const FEEGRANT_FEE_LIMIT_EXPIRED: NodeError = feegrant_error(3, "fee allowance expired");
pub const FEEGRANT_INVALID_DURATION: NodeError = feegrant_error(4, "invalid duration");
pub const FEEGRANT_NO_ALLOWANCE: NodeError = feegrant_error(5, "no allowance");
pub const FEEGRANT_NO_MESSAGES: NodeError = feegrant_error(6, "allowed messages are empty");
pub const FEEGRANT_MESSAGE_NOT_ALLOWED: NodeError = feegrant_error(7, "message not allowed");

/// How many keys of the queue the `EndBlocker` takes in one block (`module/abci.go`).
const EXPIRED_PER_BLOCK: usize = 200;

/// One allowance of the module's store, as its grant holds it.
#[derive(Debug, Clone, PartialEq)]
struct StoredAllowance {
    granter: Address,
    grantee: Address,
    allowance: Allowance,
}

/// The allowance at the heart of one the substitute takes: a `BasicAllowance` or a
/// `PeriodicAllowance`.
#[derive(Debug, Clone, PartialEq)]
enum Core {
    Basic(BasicAllowance),
    Periodic(PeriodicAllowance),
}

/// An allowance the substitute takes.
#[derive(Debug, Clone, PartialEq)]
enum Allowance {
    Plain(Core),
    AllowedMessages {
        allowed: Vec<String>,
        core: Core,
    },
    /// An allowance of another shape a test set as it is ([`SubstituteNode::set_foreign_allowance`]),
    /// which pays no fee on the node; `basic` is an empty one, without a limit or a term.
    Foreign {
        any: Any,
        basic: BasicAllowance,
    },
}

/// The time Go's zero `time.Time` is, 0001-01-01T00:00:00Z, which an unset `period_reset` reads as.
const GO_ZERO_TIME_SECONDS: i64 = -62_135_596_800;

/// The amounts of `coins` by denomination; `None` when an amount is no whole number.
fn amounts_of(coins: &[ChainCoin]) -> Option<Vec<(String, u128)>> {
    coins
        .iter()
        .map(|coin| Some((coin.denom.clone(), coin.amount.parse::<u128>().ok()?)))
        .collect()
}

/// `Coins.SafeSub`: `have` less `take`, without the coins that reach zero; `None` when `take`
/// holds more of a denomination than `have`, or one it holds none of.
fn safe_sub(have: &[ChainCoin], take: &[(String, u128)]) -> Option<Vec<ChainCoin>> {
    let mut left = have.to_vec();
    for (denom, amount) in take.iter().filter(|(_, amount)| *amount > 0) {
        let coin = left.iter_mut().find(|coin| coin.denom == *denom)?;
        let held = coin.amount.parse::<u128>().ok()?;
        coin.amount = held.checked_sub(*amount)?.to_string();
    }
    left.retain(|coin| coin.amount != "0");

    Some(left)
}

/// `time` and `period` later.
fn after(time: UnixTime, period: Option<&Duration>) -> UnixTime {
    let (seconds, nanos) =
        period.map_or((0, 0), |period| (period.seconds, i64::from(period.nanos)));
    let nanoseconds = i64::from(time.nanoseconds) + nanos;

    UnixTime {
        seconds: time.seconds + seconds + nanoseconds.div_euclid(1_000_000_000),
        nanoseconds: u32::try_from(nanoseconds.rem_euclid(1_000_000_000)).unwrap_or(0),
    }
}

fn timestamp_of(time: UnixTime) -> Timestamp {
    Timestamp {
        seconds: time.seconds,
        nanos: i32::try_from(time.nanoseconds).unwrap_or(0),
    }
}

impl Core {
    /// The allowance of `any`, checked as `ValidateBasic` checks it.
    fn of_any(any: &Any) -> Result<Self, NodeRefusal> {
        let core = if any.type_url == BasicAllowance::type_url() {
            Self::Basic(decode_any(any)?)
        } else if any.type_url == PeriodicAllowance::type_url() {
            Self::Periodic(decode_any(any)?)
        } else {
            return Err(SDK_INVALID_TYPE.wrap(format!(
                "the substitute node takes BasicAllowance and PeriodicAllowance, not {}",
                any.type_url
            )));
        };
        core.validate()?;

        Ok(core)
    }

    /// `ValidateBasic` of `BasicAllowance`, and of `PeriodicAllowance` after it.
    fn validate(&self) -> Result<(), NodeRefusal> {
        let is_positive =
            |coin: &ChainCoin| coin.amount.parse::<u128>().is_ok_and(|amount| amount > 0);
        let basic = self.basic();
        if !basic.spend_limit.iter().all(is_positive) {
            return Err(SDK_INVALID_COINS.wrap("spend limit must be positive"));
        }
        let Self::Periodic(periodic) = self else {
            return Ok(());
        };

        if periodic.period_spend_limit.is_empty()
            || !periodic.period_spend_limit.iter().all(is_positive)
        {
            return Err(SDK_INVALID_COINS.wrap("spend limit must be positive"));
        }
        if !periodic.period_can_spend.iter().all(is_positive) {
            return Err(SDK_INVALID_COINS.wrap("can spend amount is invalid"));
        }
        if !basic.spend_limit.is_empty()
            && !periodic.period_spend_limit.iter().all(|coin| {
                basic
                    .spend_limit
                    .iter()
                    .any(|total| total.denom == coin.denom)
            })
        {
            return Err(SDK_INVALID_COINS
                .wrap("period spend limit has different currency than basic spend limit"));
        }
        if periodic
            .period
            .as_ref()
            .is_some_and(|period| (period.seconds, period.nanos) < (0, 0))
        {
            return Err(FEEGRANT_INVALID_DURATION.wrap("negative clock step"));
        }

        Ok(())
    }

    fn basic(&self) -> &BasicAllowance {
        static NONE: BasicAllowance = BasicAllowance {
            spend_limit: Vec::new(),
            expiration: None,
        };
        match self {
            Self::Basic(basic) => basic,
            Self::Periodic(periodic) => periodic.basic.as_ref().unwrap_or(&NONE),
        }
    }

    fn any(&self) -> Any {
        match self {
            Self::Basic(basic) => any_of(basic),
            Self::Periodic(periodic) => any_of(periodic),
        }
    }

    /// `Accept` of the allowance: whether it pays `fee` at the block time `now`, and whether it
    /// is used up after, so the keeper removes it.
    fn accept(&mut self, fee: &[(String, u128)], now: UnixTime) -> Result<bool, NodeRefusal> {
        let exceeded = |what: &str| FEEGRANT_FEE_LIMIT_EXCEEDED.wrap(what.to_owned());

        match self {
            Self::Basic(basic) => {
                if basic
                    .expiration
                    .as_ref()
                    .map(time_of)
                    .is_some_and(|until| until < now)
                {
                    return Err(FEEGRANT_FEE_LIMIT_EXPIRED.wrap("basic allowance"));
                }
                if basic.spend_limit.is_empty() {
                    return Ok(false);
                }
                let left =
                    safe_sub(&basic.spend_limit, fee).ok_or_else(|| exceeded("basic allowance"))?;
                let used_up = left.is_empty();
                basic.spend_limit = left;

                Ok(used_up)
            }
            Self::Periodic(periodic) => {
                let basic = periodic.basic.get_or_insert_with(BasicAllowance::default);
                if basic
                    .expiration
                    .as_ref()
                    .map(time_of)
                    .is_some_and(|until| until < now)
                {
                    return Err(FEEGRANT_FEE_LIMIT_EXPIRED.wrap("absolute limit"));
                }
                Self::try_reset_period(periodic, now);

                // Both the current period and the total limit are lowered by the fee.
                periodic.period_can_spend = safe_sub(&periodic.period_can_spend, fee)
                    .ok_or_else(|| exceeded("period limit"))?;
                let basic = periodic.basic.get_or_insert_with(BasicAllowance::default);
                if basic.spend_limit.is_empty() {
                    return Ok(false);
                }
                let left =
                    safe_sub(&basic.spend_limit, fee).ok_or_else(|| exceeded("absolute limit"))?;
                let used_up = left.is_empty();
                basic.spend_limit = left;

                Ok(used_up)
            }
        }
    }

    /// `tryResetPeriod`: at a block time not before `period_reset`, `period_can_spend` is the
    /// period's limit, or what is left of the total limit when that is less, and `period_reset`
    /// moves one period on from the last one, or from `now` when that is a period behind.
    fn try_reset_period(periodic: &mut PeriodicAllowance, now: UnixTime) {
        let reset = periodic.period_reset.as_ref().map_or(
            UnixTime {
                seconds: GO_ZERO_TIME_SECONDS,
                nanoseconds: 0,
            },
            time_of,
        );
        if now < reset {
            return;
        }

        let total = periodic
            .basic
            .as_ref()
            .map(|basic| basic.spend_limit.clone())
            .unwrap_or_default();
        let total_is_less = !total.is_empty()
            && amounts_of(&periodic.period_spend_limit)
                .is_none_or(|limit| safe_sub(&total, &limit).is_none());
        periodic.period_can_spend = if total_is_less {
            total
        } else {
            periodic.period_spend_limit.clone()
        };

        let mut next = after(reset, periodic.period.as_ref());
        if now > next {
            next = after(now, periodic.period.as_ref());
        }
        periodic.period_reset = Some(timestamp_of(next));
    }
}

impl Allowance {
    /// The allowance of `any`, checked as `ValidateBasic` checks it.
    fn of_any(any: &Any) -> Result<Self, NodeRefusal> {
        if any.type_url == AllowedMsgAllowance::type_url() {
            let allowed: AllowedMsgAllowance = decode_any(any)?;
            let inner = allowed
                .allowance
                .ok_or_else(|| FEEGRANT_NO_ALLOWANCE.wrap("allowance should not be empty"))?;
            if allowed.allowed_messages.is_empty() {
                return Err(FEEGRANT_NO_MESSAGES.wrap("allowed messages shouldn't be empty"));
            }
            if inner.type_url == AllowedMsgAllowance::type_url() {
                return Err(SDK_INVALID_TYPE.wrap(
                    "the substitute node takes a BasicAllowance or a PeriodicAllowance inside an \
                     AllowedMsgAllowance",
                ));
            }

            return Ok(Self::AllowedMessages {
                allowed: allowed.allowed_messages,
                core: Core::of_any(&inner)?,
            });
        }

        Core::of_any(any).map(Self::Plain)
    }

    fn basic(&self) -> &BasicAllowance {
        match self {
            Self::Plain(core) | Self::AllowedMessages { core, .. } => core.basic(),
            Self::Foreign { basic, .. } => basic,
        }
    }

    /// `ExpiresAt`.
    fn expiration(&self) -> Option<UnixTime> {
        self.basic().expiration.as_ref().map(time_of)
    }

    /// The allowance as its grant holds it.
    fn any(&self) -> Any {
        match self {
            Self::Plain(core) => core.any(),
            Self::AllowedMessages { allowed, core } => any_of(&AllowedMsgAllowance {
                allowance: Some(core.any()),
                allowed_messages: allowed.clone(),
            }),
            Self::Foreign { any, .. } => any.clone(),
        }
    }

    /// `Accept`: whether the allowance pays `fee` for messages of `types` at `now`, and whether
    /// it is used up after, so the keeper removes it. An allowance whose expiration is before
    /// `now` is refused.
    fn accept(
        &mut self,
        fee: &[(String, u128)],
        types: &[String],
        now: UnixTime,
    ) -> Result<bool, NodeRefusal> {
        match self {
            Self::Foreign { any, .. } => Err(FEEGRANT_MESSAGE_NOT_ALLOWED.wrap(format!(
                "the substitute node pays no fee through a {}",
                any.type_url
            ))),
            Self::Plain(core) => core.accept(fee, now),
            Self::AllowedMessages { allowed, core } => {
                if !types.iter().all(|url| allowed.contains(url)) {
                    return Err(FEEGRANT_MESSAGE_NOT_ALLOWED
                        .wrap("message does not exist in allowed messages"));
                }

                core.accept(fee, now)
            }
        }
    }
}

impl StoredAllowance {
    fn grant(&self) -> Grant {
        Grant {
            granter: self.granter.to_string(),
            grantee: self.grantee.to_string(),
            allowance: Some(self.allowance.any()),
        }
    }

    fn of_pair(&self, granter: &str, grantee: &str) -> bool {
        self.granter.as_str() == granter && self.grantee.as_str() == grantee
    }
}

/// A key of the module's queue of expirations (`FeeAllowancePrefixQueue`): the expiration, then
/// the pair as `FeeAllowanceKey` writes it, the grantee before the granter.
#[derive(Debug, Clone, PartialEq, Eq)]
struct QueueKey {
    expiration: UnixTime,
    grantee: Address,
    granter: Address,
}

impl QueueKey {
    /// The key as the store orders it, by its bytes: the expiration (`sdk.FormatTimeBytes`),
    /// then each address with its length before it.
    fn store_order(&self) -> (UnixTime, Vec<u8>, Vec<u8>) {
        let length_prefixed = |address: &Address| {
            let bytes = address.to_bytes();
            let length = u8::try_from(bytes.len()).expect("an address holds 20 or 32 bytes");

            [vec![length], bytes].concat()
        };

        (
            self.expiration,
            length_prefixed(&self.grantee),
            length_prefixed(&self.granter),
        )
    }
}

impl Ord for QueueKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.store_order().cmp(&other.store_order())
    }
}

impl PartialOrd for QueueKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The module's store: the allowances, and the queue of their expirations.
#[derive(Debug, Clone, Default)]
pub(super) struct FeegrantStore {
    allowances: Vec<StoredAllowance>,
    queue: BTreeSet<QueueKey>,
}

impl FeegrantStore {
    fn of_pair(&self, granter: &str, grantee: &str) -> Option<&StoredAllowance> {
        self.allowances
            .iter()
            .find(|stored| stored.of_pair(granter, grantee))
    }

    /// The end of `GrantAllowance`: the allowance, and the key of its expiration in the queue.
    fn insert(&mut self, stored: StoredAllowance) {
        if let Some(expiration) = stored.allowance.expiration() {
            self.queue.insert(QueueKey {
                expiration,
                grantee: stored.grantee.clone(),
                granter: stored.granter.clone(),
            });
        }
        self.allowances.push(stored);
    }

    /// `revokeAllowance`: the SDK's `not found` without an allowance of the pair. Of the queue it
    /// deletes the key of the pair the other way round, as the module does.
    fn revoke(&mut self, granter: &str, grantee: &str) -> Result<(), NodeRefusal> {
        let index = self
            .allowances
            .iter()
            .position(|stored| stored.of_pair(granter, grantee))
            .ok_or_else(|| SDK_NOT_FOUND.wrap("fee-grant not found"))?;
        let revoked = self.allowances.remove(index);

        if let Some(expiration) = revoked.allowance.expiration() {
            // `FeeAllowanceKey(grantee, granter)`: the granter where the grantee belongs.
            self.queue.remove(&QueueKey {
                expiration,
                grantee: revoked.granter,
                granter: revoked.grantee,
            });
        }

        Ok(())
    }

    /// `UseGrantedFees`: the allowance of `granter` to `grantee` pays `fee` for messages of
    /// `types` at `now` and shrinks by it; a used-up one is revoked, as `revokeAllowance` does.
    /// The SDK's `not found` without one. The ante handler wraps a refusal with who does not
    /// allow whom.
    pub(super) fn use_granted_fees(
        &mut self,
        granter: &str,
        grantee: &str,
        fee: &[(String, u128)],
        types: &[String],
        now: UnixTime,
    ) -> Result<(), NodeRefusal> {
        let stored = self
            .allowances
            .iter_mut()
            .find(|stored| stored.of_pair(granter, grantee))
            .ok_or_else(|| SDK_NOT_FOUND.wrap("fee-grant not found"))?;

        if stored.allowance.accept(fee, types, now)? {
            self.revoke(granter, grantee)?;
        }

        Ok(())
    }

    /// `RemoveExpiredAllowances` of the `EndBlocker` at the block's time `now`: the keys of the
    /// queue whose expiration is before `now`, at most [`EXPIRED_PER_BLOCK`] in the store's
    /// order; each key goes, and so does the allowance its pair holds now, whatever its
    /// expiration.
    pub(super) fn remove_expired(&mut self, now: UnixTime) {
        let due: Vec<QueueKey> = self
            .queue
            .iter()
            .take_while(|key| key.expiration < now)
            .take(EXPIRED_PER_BLOCK)
            .cloned()
            .collect();

        for key in due {
            self.queue.remove(&key);
            self.allowances
                .retain(|stored| !(stored.granter == key.granter && stored.grantee == key.grantee));
        }
    }
}

/// The signer of an `x/feegrant` message, its granter; `None` for a message of another module.
pub(super) fn signer_of(message: &Any) -> Option<Result<String, NodeRefusal>> {
    let url = message.type_url.as_str();
    if url == MsgGrantAllowance::type_url() {
        return Some(decode_any::<MsgGrantAllowance>(message).map(|grant| grant.granter));
    }
    if url == MsgRevokeAllowance::type_url() {
        return Some(decode_any::<MsgRevokeAllowance>(message).map(|revoke| revoke.granter));
    }

    None
}

impl SubstituteNode {
    /// Sets an allowance of `granter` to `grantee`, as if `MsgGrantAllowance` had made it in the
    /// last block: a `BasicAllowance` of `spend_limit`, no limit when it is empty, until
    /// `expiration`, inside an `AllowedMsgAllowance` of `allowed_messages` unless they are none,
    /// with the key of its expiration in the queue. The grantee's account is created when it has
    /// none.
    ///
    /// # Panics
    ///
    /// When the pair holds an allowance already, or `expiration` is before the last block's
    /// time: `MsgGrantAllowance` refuses both.
    pub fn set_allowance(
        &self,
        granter: &Address,
        grantee: &Address,
        spend_limit: &[(&str, u128)],
        expiration: Option<UnixTime>,
        allowed_messages: &[String],
    ) {
        assert!(
            expiration.is_none_or(|until| until >= self.block_time()),
            "an allowance's expiration is not before the last block's time"
        );
        let basic = BasicAllowance {
            spend_limit: spend_limit
                .iter()
                .map(|(denom, amount)| ChainCoin {
                    denom: (*denom).to_owned(),
                    amount: amount.to_string(),
                })
                .collect(),
            expiration: expiration.map(|until| Timestamp {
                seconds: until.seconds,
                nanos: i32::try_from(until.nanoseconds).unwrap_or(0),
            }),
        };
        let allowance = match allowed_messages {
            [] => Allowance::Plain(Core::Basic(basic)),
            allowed => Allowance::AllowedMessages {
                allowed: allowed.to_vec(),
                core: Core::Basic(basic),
            },
        };
        self.create_account(grantee);
        let mut state = self.state.borrow_mut();
        assert!(
            state
                .feegrant
                .of_pair(granter.as_str(), grantee.as_str())
                .is_none(),
            "the pair holds no allowance yet"
        );
        state.feegrant.insert(StoredAllowance {
            granter: granter.clone(),
            grantee: grantee.clone(),
            allowance,
        });
    }

    /// Sets an allowance of `granter` to `grantee` of any shape, `any` as it is, as if the SDK's
    /// `MsgGrantAllowance` had made it, e.g. an `AllowedMsgAllowance` inside another, which the
    /// node's own message refuses: its queries show it, and it pays no fee.
    ///
    /// # Panics
    ///
    /// When the pair holds an allowance already.
    pub fn set_foreign_allowance(&self, granter: &Address, grantee: &Address, any: Any) {
        self.create_account(grantee);
        let mut state = self.state.borrow_mut();
        assert!(
            state
                .feegrant
                .of_pair(granter.as_str(), grantee.as_str())
                .is_none(),
            "the pair holds no allowance yet"
        );
        state.feegrant.insert(StoredAllowance {
            granter: granter.clone(),
            grantee: grantee.clone(),
            allowance: Allowance::Foreign {
                any,
                basic: BasicAllowance::default(),
            },
        });
    }

    /// Runs an `x/feegrant` message; `None` for a message of another module.
    pub(super) fn deliver_feegrant(&self, message: &Any) -> Option<Result<Any, NodeRefusal>> {
        let url = message.type_url.as_str();
        if url == MsgGrantAllowance::type_url() {
            return Some(decode_any(message).and_then(|grant| self.grant_allowance(grant)));
        }
        if url == MsgRevokeAllowance::type_url() {
            return Some(decode_any(message).and_then(|revoke| self.revoke_allowance(revoke)));
        }

        None
    }

    /// `GrantAllowance`: the grantee's account is created when it has none.
    fn grant_allowance(&self, message: MsgGrantAllowance) -> Result<Any, NodeRefusal> {
        if message.grantee.eq_ignore_ascii_case(&message.granter) {
            return Err(SDK_INVALID_ADDRESS.wrap("cannot self-grant fee authorization"));
        }
        let grantee = Address::parse(&message.grantee)
            .map_err(|problem| SDK_INVALID_ADDRESS.wrap(problem))?;
        let granter = Address::parse(&message.granter)
            .map_err(|problem| SDK_INVALID_ADDRESS.wrap(problem))?;
        if self
            .state
            .borrow()
            .feegrant
            .of_pair(granter.as_str(), grantee.as_str())
            .is_some()
        {
            return Err(SDK_INVALID_REQUEST.wrap("fee allowance already exists"));
        }
        let allowance = message
            .allowance
            .as_ref()
            .ok_or_else(|| SDK_INVALID_TYPE.wrap("the allowance is nil"))
            .and_then(Allowance::of_any)?;

        self.create_account(&grantee);
        if allowance
            .expiration()
            .is_some_and(|expiration| expiration < self.block_time())
        {
            return Err(SDK_INVALID_REQUEST.wrap("expiration is before current block time"));
        }

        self.state.borrow_mut().feegrant.insert(StoredAllowance {
            granter,
            grantee,
            allowance,
        });

        Ok(any_of(&MsgGrantAllowanceResponse {}))
    }

    /// `RevokeAllowance`.
    fn revoke_allowance(&self, message: MsgRevokeAllowance) -> Result<Any, NodeRefusal> {
        if message.grantee == message.granter {
            return Err(SDK_INVALID_ADDRESS.wrap("addresses must be different"));
        }

        self.state
            .borrow_mut()
            .feegrant
            .revoke(&message.granter, &message.grantee)?;

        Ok(any_of(&MsgRevokeAllowanceResponse {}))
    }

    /// The `EndBlocker` at the block's time.
    pub(super) fn drop_expired_allowances(&self) {
        let now = self.block_time();

        self.state.borrow_mut().feegrant.remove_expired(now);
    }

    /// Answers a query of the module; `None` for a query of another module.
    pub(super) fn query_feegrant(
        &self,
        path: &str,
        data: &[u8],
    ) -> Option<Result<Vec<u8>, ChainRefusal>> {
        let store = self.state.borrow().feegrant.clone();

        if path == ALLOWANCE.path() {
            return Some(
                decode_request(data)
                    .map_err(|refusal| refusal.of_query())
                    .and_then(|request: QueryAllowanceRequest| {
                        // The query answers the keeper's `not found` with a gRPC status
                        // `Internal` of its own (`status.Errorf(codes.Internal, err.Error())`).
                        let found = store
                            .of_pair(&request.granter, &request.grantee)
                            .ok_or_else(|| {
                                GrpcCode::Internal.status_refusal(
                                    &SDK_NOT_FOUND.wrap("fee-grant not found").text(),
                                )
                            })?;

                        Ok(prost::Message::encode_to_vec(&QueryAllowanceResponse {
                            allowance: Some(found.grant()),
                        }))
                    }),
            );
        }
        if path == ALLOWANCES.path() {
            return Some(
                decode_request(data)
                    .and_then(|request: QueryAllowancesRequest| {
                        let listed: Vec<Grant> = store
                            .allowances
                            .iter()
                            .filter(|stored| stored.grantee.as_str() == request.grantee)
                            .map(StoredAllowance::grant)
                            .collect();
                        let (allowances, page) = page_of(&listed, request.pagination.as_ref())?;

                        Ok(prost::Message::encode_to_vec(&QueryAllowancesResponse {
                            allowances,
                            pagination: Some(page),
                        }))
                    })
                    .map_err(|refusal| refusal.of_query()),
            );
        }
        if path == ALLOWANCES_BY_GRANTER.path() {
            return Some(
                decode_request(data)
                    .and_then(|request: QueryAllowancesByGranterRequest| {
                        let listed: Vec<Grant> = store
                            .allowances
                            .iter()
                            .filter(|stored| stored.granter.as_str() == request.granter)
                            .map(StoredAllowance::grant)
                            .collect();
                        let (allowances, page) = page_of(&listed, request.pagination.as_ref())?;

                        Ok(prost::Message::encode_to_vec(
                            &QueryAllowancesByGranterResponse {
                                allowances,
                                pagination: Some(page),
                            },
                        ))
                    })
                    .map_err(|refusal| refusal.of_query()),
            );
        }

        None
    }
}
