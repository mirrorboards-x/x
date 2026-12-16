//! What the hosting account of the organization pays for the steps of `mb`, by denomination
//! (aura-spec ID-73, `xs3-spec` XS-59). It pays the deposits and the reserves: the deposit of the
//! bucket, in AKT (`uakt`), the only denomination the module's params allow (`MsgCreateBucket`
//! takes it from the hosting account), the escrow of the deployment of each replica, and, when
//! `MsgDeclareReplica` runs (XS-15), the reserve of each replica, the price of the lease times
//! `grace_reserve_blocks`, in ACT. The price of the lease is known only after the bids, so the
//! plan counts the ceiling of each reserve, the price of the replica's group times the blocks;
//! what the ceiling exceeds stays on the account. The swap in `swap` sizes itself from
//! [`Payments::of`] with no other change.
//!
//! The fees of the transactions are not here: the acting key pays them, in the network's fee
//! denomination, and the module `bme` takes no fee in ACT. The hosting account pays no fee.

use std::collections::BTreeMap;

use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure, SafeInteger};
use x_ports::chain::deployment::min_deposit;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::{ChainError, ChainRead, TxMessage};

use crate::bucket::coin_of;
use crate::continuation::Held;
use crate::escrow::{Entries, Stored};
use crate::period::Period;
use crate::price::{MaxPrice, reserve_at};
use crate::replica::place_name;
use crate::swap::ACT;

/// What one replica still takes from the hosting account at most: nothing of what its place
/// has paid already (a repeat of `mb` finds the deployment made, or the replica declared).
pub struct ReplicaCost {
    /// The deposit of its deployment's escrow, while the deployment is to be made.
    pub deposit: Option<ChainCoin>,
    /// The ceiling of its reserve, while the replica is to be declared.
    pub reserve: Option<ChainCoin>,
}

/// The coins the hosting account pays, by denomination.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Payments {
    by_denom: BTreeMap<String, u128>,
}

impl Payments {
    /// What the steps of `mb` still take from the hosting account: the bucket's deposit, in AKT,
    /// while the bucket is to be made, and for each replica the deposit of its deployment and the
    /// ceiling of its reserve while they are to be paid.
    ///
    /// A deposit whose amount is no whole number is `node_answer_unreadable`: no chain gives one,
    /// and a default would plan a bucket that costs nothing.
    pub fn of(deposit: Option<&ChainCoin>, replicas: &[ReplicaCost]) -> Result<Self, Failure> {
        let mut payments = Self::default();
        for (what, coin) in deposit
            .map(|deposit| ("the bucket deposit", deposit))
            .into_iter()
            .chain(replicas.iter().flat_map(|cost| {
                [
                    ("a replica's deposit", cost.deposit.as_ref()),
                    ("a reserve", cost.reserve.as_ref()),
                ]
                .into_iter()
                .filter_map(|(what, coin)| Some((what, coin?)))
            }))
        {
            let amount = coin.amount.parse().map_err(|_| {
                NODE_ANSWER_UNREADABLE.failure(format!(
                    "the chain answered {what} {:?}, which is no amount",
                    coin.amount
                ))
            })?;
            payments.add(&coin.denom, amount);
        }

        Ok(payments)
    }

    /// One more payment in `denom`.
    pub fn add(&mut self, denom: &str, amount: u128) {
        *self.by_denom.entry(denom.to_owned()).or_default() += amount;
    }

    /// What is paid in ACT: the part a swap can supply.
    pub fn act(&self) -> u128 {
        self.of_denom(ACT)
    }

    pub fn of_denom(&self, denom: &str) -> u128 {
        self.by_denom.get(denom).copied().unwrap_or(0)
    }

    /// Every denomination paid, with its amount.
    pub fn each(&self) -> impl Iterator<Item = (&str, u128)> {
        self.by_denom
            .iter()
            .map(|(denom, amount)| (denom.as_str(), *amount))
    }
}

/// The most the chain takes in one deposit: it reads the amount as an int64.
pub(crate) const MOST_DEPOSITED: u128 = i64::MAX as u128;

/// Why the money of a replica cannot be counted: a period whose amounts do not fit, an escrow the
/// chain stored as overdrawn or closed, or a failure of a read.
#[derive(Debug)]
pub(crate) enum Unfundable {
    PeriodInvalid {
        flag: String,
        reason: String,
    },
    EscrowUnusable {
        address: String,
        place: String,
        dseq: String,
        state: String,
    },
    Failed(Failure),
}

impl From<Failure> for Unfundable {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<ChainError> for Unfundable {
    fn from(error: ChainError) -> Self {
        Self::Failed(Failure::from(error))
    }
}

/// What each replica's deployment pays into its escrow at `MsgCreateDeployment` (the owner's
/// decision E1): `--max-price` times the blocks of the period, rounded up to a whole unit, or the
/// chain's least deposit when that is more.
pub(crate) struct ReplicaDeposit {
    pub ceiling: u128,
    pub least: u128,
    pub minimum: ChainCoin,
    pub deposit: ChainCoin,
    pub raised_to_minimum: bool,
}

/// The deposit of the escrow of a replica's deployment for `period` at `max_price`, which the chain
/// reads as an int64 (`AuthorizeDeposits`), so a larger one would fail the transaction of the
/// deployments.
pub(crate) async fn replica_escrow_deposit(
    chain: &ChainRead,
    max_price: MaxPrice,
    period: &Period,
) -> Result<ReplicaDeposit, Unfundable> {
    let minimum = min_deposit(chain, ACT).await?;
    let ceiling =
        max_price
            .reserve_ceiling(period.blocks())
            .ok_or_else(|| Unfundable::PeriodInvalid {
                flag: "--prepay".to_owned(),
                reason: format!(
                    "{} blocks at {} a block do not fit an amount: write a shorter period",
                    period.blocks(),
                    max_price.text()
                ),
            })?;
    let least: u128 = minimum.amount.parse().map_err(|_| {
        NODE_ANSWER_UNREADABLE.failure(format!(
            "the chain answered the minimum deposit {:?}, which is no amount",
            minimum.amount
        ))
    })?;
    if ceiling.max(least) > MOST_DEPOSITED {
        return Err(Unfundable::PeriodInvalid {
            flag: "--prepay".to_owned(),
            reason: format!(
                "the deposit of {} {ACT} for the escrow of each replica is more than the chain \
                 takes in one deposit, {MOST_DEPOSITED}: write a shorter period",
                ceiling.max(least)
            ),
        });
    }

    Ok(ReplicaDeposit {
        ceiling,
        least,
        raised_to_minimum: least > ceiling,
        deposit: ChainCoin {
            denom: ACT.to_owned(),
            amount: ceiling.max(least).to_string(),
        },
        minimum,
    })
}

/// The ceiling of the reserve of a replica (XS-15): the price of its group times the blocks the
/// chain's `grace_reserve_blocks` names.
pub(crate) fn reserve_ceiling_of(
    max_price: MaxPrice,
    grace_reserve_blocks: u64,
) -> Result<u128, Failure> {
    max_price
        .reserve_ceiling(grace_reserve_blocks)
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the reserve of a replica does not fit"))
}

/// What each place of the bucket costs the hosting account at most: its deployment's deposit while
/// the deployment is to be made, and the reserve of its replica while it is to be declared, which
/// is the price of its lease times the grace blocks: the lease it holds is at its own price, and
/// one to come is counted at the ceiling.
pub(crate) fn replica_costs(
    held: &Held,
    deposit: &ChainCoin,
    reserve_ceiling: u128,
    grace_reserve_blocks: u64,
) -> Vec<ReplicaCost> {
    held.places
        .iter()
        .map(|place| ReplicaCost {
            deposit: place.deploys().then(|| deposit.clone()),
            reserve: place.replica.is_none().then(|| ChainCoin {
                denom: ACT.to_owned(),
                amount: place
                    .lease_price
                    .and_then(|atoms| reserve_at(atoms, grace_reserve_blocks))
                    .unwrap_or(reserve_ceiling)
                    .to_string(),
            }),
        })
        .collect()
}

/// What the close of a paused deployment gives back to the hosting account: the entries of its
/// own in `uact`, for each other entry goes back to its depositor. `rb`'s plan truncates each entry
/// to whole units and fails on an overflow, this sums the atoms, truncates the sum and saturates:
/// the two are equal under aed68a15, which takes entries of whole units only. The closes come
/// right after the top-ups and before the new deployments, so what the new deployments and the
/// reserves take is counted less it. An escrow stored as overdrawn or closed returns nothing.
pub(crate) fn refunds_of_paused(held: &Held) -> u128 {
    held.places
        .iter()
        .filter(|place| place.paused)
        .filter_map(|place| place.escrow.as_ref())
        .filter(|escrow| escrow.state == Stored::Open)
        .fold(0_u128, |sum, escrow| sum.saturating_add(escrow.own_whole()))
}

/// The top-up of the escrow of one replica the chain holds a lease for, which a repeat of `mb`
/// makes (the owner's decision E1, `lead`'s reading): the lease's price times the blocks of
/// `--prepay`, less the funds the escrow stores. The stored funds are as the last settlement left
/// them and change only at a settlement, so the digest of the plan stays between settlements; they
/// may not include what the lease has drawn since, and `x s3 bucket fund --for` is the way to a
/// full period from now.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3MbTopUp)]
pub struct TopUp {
    /// `primary`, `backup-1`, …
    pub place: String,
    pub dseq: DecimalString,
    /// The provider of the lease that draws the escrow.
    pub provider: String,
    /// What the lease draws a block, as the chain writes it.
    pub price_per_block: String,
    /// The price times the blocks of the period, rounded up to a whole unit.
    pub target: Coin,
    /// The funds in `uact` the chain stores, as the last settlement left them, whole units.
    pub stored_funds: Coin,
    /// What the deposit adds: the target less the stored funds, 0 when they reach it.
    pub top_up: Coin,
    /// The state the chain stored: always `open`, since the others are refused.
    pub state: Stored,
    /// Whether the escrow holds nothing at the chain's last block though it is stored as open.
    pub ran_dry: bool,
    /// How many entries the escrow holds, which the gas follows.
    pub entries: SafeInteger,
}

/// A top-up as the plan computes it: the place's index, the amount in whole units, and the
/// entries the escrow holds.
pub(crate) struct Row {
    pub index: usize,
    pub amount: u128,
    pub entries: Entries,
    pub shown: TopUp,
}

/// One `MsgHostingExec` of top-ups, and the bound a simulation of it must not exceed.
pub(crate) struct TopUpBatch {
    pub messages: Vec<TxMessage>,
    pub bound: u64,
    pub deposits: Vec<TopUp>,
}

/// The top-up of each place the chain holds a lease for (E1): the escrow is the one the read of
/// the deployments gave ([`Held`]), an escrow stored as overdrawn or closed is refused
/// (`replica_escrow_unusable`), and the rest is the target of the period at the lease's price less
/// the stored funds. A place with no lease has no price to count, and gets none.
///
/// On the real chain the refusal cannot be reached: a settlement that overdraws an escrow closes
/// its lease and its deployment (`insufficient_funds`), which [`Held::read`] refuses first as
/// `replica_lease_unusable`. It stays for a state of the store the chain's own handlers never
/// make, so that the plan never tops up an escrow it cannot.
pub(crate) async fn top_ups_of(
    chain: &ChainRead,
    address: &str,
    held: &Held,
    period: &Period,
) -> Result<Vec<Row>, Unfundable> {
    if held.bucket.is_none() {
        return Ok(Vec::new());
    }
    let height = chain.status().await?.height;
    let mut rows = Vec::new();
    for (index, place) in held.places.iter().enumerate() {
        let (Some(dseq), Some(lease), Some(price), Some(escrow)) =
            (place.dseq, &place.lease, place.lease_price, &place.escrow)
        else {
            continue;
        };
        if escrow.state != Stored::Open {
            return Err(Unfundable::EscrowUnusable {
                address: address.to_owned(),
                place: place_name(index),
                dseq: dseq.to_string(),
                state: format!("{:?}", escrow.state).to_lowercase(),
            });
        }
        let target =
            reserve_at(price, period.blocks()).ok_or_else(|| Unfundable::PeriodInvalid {
                flag: "--prepay".to_owned(),
                reason: format!(
                    "{} blocks at the price of the lease of the deployment {dseq} do not fit an \
                 amount: write a shorter period",
                    period.blocks()
                ),
            })?;
        let top_up = escrow.missing_for(target)?;
        // The chain reads the amount of a deposit as an int64 (`AuthorizeDeposits`): what is
        // deposited is held to it, and the target, which no deposit is, is not.
        if top_up > MOST_DEPOSITED {
            return Err(Unfundable::PeriodInvalid {
                flag: "--prepay".to_owned(),
                reason: format!(
                    "the deposit of {top_up} {ACT} that brings the escrow of the deployment \
                     {dseq} to its target of {target} is more than the chain takes in one \
                     deposit, {MOST_DEPOSITED}: write a shorter period"
                ),
            });
        }
        let coin = |amount: u128| {
            coin_of(Some(ChainCoin {
                denom: ACT.to_owned(),
                amount: amount.to_string(),
            }))
        };
        rows.push(Row {
            index,
            amount: top_up,
            entries: escrow.entries,
            shown: TopUp {
                place: place_name(index),
                dseq: DecimalString::from(dseq),
                provider: lease.provider.clone(),
                price_per_block: MaxPrice::from_atoms(price).text(),
                target: coin(target)?,
                stored_funds: coin(escrow.stored_whole())?,
                top_up: coin(top_up)?,
                state: escrow.state,
                ran_dry: escrow.ran_dry(height)?,
                entries: SafeInteger::try_from(escrow.entries.total())?,
            },
        });
    }

    Ok(rows)
}
