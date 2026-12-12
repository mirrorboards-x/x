//! What the hosting account of the organization pays for the steps of `mb`, by denomination
//! (aura-spec ID-73, `xs3-spec` XS-59). Today it pays the deposit of the bucket, in the
//! denomination the module's params name: `MsgCreateBucket` takes it from the hosting account.
//!
//! The seam of the replicas: the step that makes them adds here what `MsgDeclareReplica` takes
//! as the reserve of each (XS-15, the price of the chosen lease times `grace_reserve_blocks`, in
//! ACT) and the escrow of each deployment, so that [`Payments::of`] has one place to grow and the
//! swap in `swap` sizes itself from it with no other change.
//!
//! The fees of the transactions are not here: the acting key pays them, in the network's fee
//! denomination, and the module `bme` takes no fee in ACT. The hosting account pays no fee.

use std::collections::BTreeMap;

use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use x_core::Failure;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

use crate::swap::ACT;

/// The coins the hosting account pays, by denomination.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Payments {
    by_denom: BTreeMap<String, u128>,
}

impl Payments {
    /// What the steps of `mb` take from the hosting account: the bucket's deposit.
    ///
    /// A deposit whose amount is no whole number is `node_answer_unreadable`: no chain gives one,
    /// and a default would plan a bucket that costs nothing.
    pub fn of(deposit: &ChainCoin) -> Result<Self, Failure> {
        let amount = deposit.amount.parse().map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the bucket deposit {:?}, which is no amount",
                deposit.amount
            ))
        })?;
        let mut payments = Self::default();
        payments.add(&deposit.denom, amount);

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
