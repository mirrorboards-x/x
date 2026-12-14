//! What the hosting account of the organization pays for the steps of `mb`, by denomination
//! (aura-spec ID-73, `xs3-spec` XS-59). It pays the deposits and the reserves: the deposit of the
//! bucket, in AKT (`uakt`), the only denomination the module's params allow (`MsgCreateBucket`
//! takes it from the hosting account), the escrow of the deployment of each replica, and, when
//! `MsgDeclareReplica`
//! runs (XS-15), the reserve of each replica, the price of the lease times `grace_reserve_blocks`,
//! in ACT. The price of the lease is known only after the bids, so the plan counts the ceiling of
//! each reserve, the price of the replica's group times the blocks; what the ceiling exceeds stays
//! on the account. The swap in `swap` sizes itself from [`Payments::of`]
//! with no other change.
//!
//! The fees of the transactions are not here: the acting key pays them, in the network's fee
//! denomination, and the module `bme` takes no fee in ACT. The hosting account pays no fee.

use std::collections::BTreeMap;

use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use x_core::Failure;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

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
    /// while the bucket is to be made, and for each replica the deposit of its deployment and the ceiling
    /// of its reserve while they are to be paid.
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
