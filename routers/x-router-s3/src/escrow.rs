//! What the router reads of the escrow account of a replica's deployment (aura-node `x/escrow`):
//! how many entries it holds, which is what its gas follows.
//!
//! Every deposit, settlement and close reads and writes all the entries of an account, so the gas
//! of a deposit and of a close grows with their number. Since the escrow cut (aura-node aed68a15)
//! the number is bounded: the owner's deposits from its balance merge into one entry for each
//! denomination (`uact` and `uakt`, the only ones it may deposit), and the other entries, a third
//! party's and a grant's, are at most 16 (`MaxDepositEntries`), one for each depositor, source and
//! denomination. The plan counts the entries of each escrow it touches, as the chain's state says,
//! and the digest may depend on that count: it is chain state, not a simulation (G2).
//!
//! The slopes of [`crate::gas`] are those of entries paid from a balance. An entry of the owner's
//! own grant (K-59: a deposit with the source grant walks every grant given to the owner) costs
//! more at its close than the slope says, and no bound covers it; it is counted as the balance
//! entry of its denomination, and the simulation of every batch of closes that `rb` runs before
//! the deletion refuses a close that goes over its bound.

use std::collections::BTreeSet;

use aura_chain_sdk::aura::base::deposit::v1::{Deposit, Source};
use aura_chain_sdk::aura::deployment::v1beta4::QueryDeploymentResponse;
use aura_chain_sdk::aura::escrow::id::v1::{Account as EscrowId, Scope};
use aura_chain_sdk::aura::escrow::types::v1::{AccountState, State};
use aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit;
use aura_chain_sdk::aura::market::v1::lease;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Failure};
use x_ports::chain::deployment::{active_deployments, deployments_of};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::market::leases_of;
use x_ports::chain::xs3::replicas;
use x_ports::chain::{ChainRead, TxMessage};

use crate::replica::deployment_hash;
use crate::swap::ACT;

/// The atoms of a `uact`: the chain keeps the funds of an escrow as a decimal of 18 places.
pub const ATOMS: i128 = 1_000_000_000_000_000_000;

/// The code of the warning for an escrow stored as open whose funds ran dry, which `mb` and
/// `bucket fund` give.
pub const ESCROW_RAN_DRY: &str = "escrow_ran_dry";

/// The failure of a lease at the price 0, which no bid has: the runway of its escrow is no number.
pub fn lease_at_price_zero(dseq: u64) -> Failure {
    NODE_ANSWER_UNREADABLE.failure(format!(
        "the chain answered the lease of the deployment {dseq} with the price 0, which no bid \
         has (ErrBidZeroPrice)"
    ))
}

/// The entries an escrow holds, by what each costs (aura-node 4fd23651 measured the slope of
/// each kind, aed68a15 its rows, see [`crate::gas`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entries {
    /// Entries in `uact`.
    pub balance: u64,
    /// Entries in another denomination, `uakt` after the cut: they cost the slope of the heavier
    /// case, an entry in another denomination (the chain measured the shared denomination at about
    /// the `uact` slope plus 1 640 once).
    pub denom: u64,
}

impl Entries {
    /// The entries of the escrow `state`, one for each depositor it lists; the amounts are never
    /// read.
    pub fn of(state: &AccountState) -> Self {
        let mut entries = Self::default();
        for depositor in &state.deposits {
            match depositor
                .balance
                .as_ref()
                .map(|balance| balance.denom.as_str())
            {
                Some(ACT) => entries.balance += 1,
                _ => entries.denom += 1,
            }
        }

        entries
    }

    /// `count` entries in `uact`.
    pub const fn plain(count: u64) -> Self {
        Self {
            balance: count,
            denom: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.balance.saturating_add(self.denom)
    }
}

/// The state of an escrow account as the chain stored it (`x/escrow`, `AccountState.state`): an
/// account is settled only when something touches it, so a stored `open` may hold no funds
/// already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3EscrowState)]
#[serde(rename_all = "snake_case")]
pub enum Stored {
    Open,
    /// The settlement of the lease overdrew it: the chain closes its deployment, and a deposit
    /// pays its debt and closes it.
    Overdrawn,
    Closed,
}

impl Stored {
    fn of_chain(state: i32) -> Result<Self, Failure> {
        match State::try_from(state) {
            Ok(State::Open) => Ok(Self::Open),
            Ok(State::Overdrawn) => Ok(Self::Overdrawn),
            Ok(State::Closed) => Ok(Self::Closed),
            _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the escrow state {state}, which it has not"
            ))),
        }
    }
}

/// An open deployment of a replica of a bucket, with the escrow of the hosting account and the
/// lease that draws it, as `bucket show` and `bucket fund` read them.
#[derive(Debug, Clone)]
pub struct ReplicaEscrow {
    pub dseq: u64,
    /// The name of the deployment's group: `primary`, `backup-1`, …
    pub place: String,
    /// The provider of the lease that lasts (active, or reclaiming, which stays payable).
    pub provider: Option<String>,
    /// What that lease draws a block, as the atoms of its `DecCoin` in `uact`.
    pub price: Option<u128>,
    pub state: Stored,
    pub entries: Entries,
    /// The funds in `uact` as the last settlement left them, in atoms; below zero by what an
    /// overdraft owes.
    pub funds: i128,
    /// What the entries of the hosting account in `uact` hold, in atoms: the part of the funds
    /// that goes back to it when the deployment closes. The entries of others go back to their
    /// depositors.
    pub own_funds: u128,
    /// The height of that settlement.
    pub settled_at: u64,
}

impl ReplicaEscrow {
    /// The escrow of the deployment `dseq` at the place `place` as the chain stored it in `state`,
    /// with no lease: the provider and the price come from the lease the caller reads.
    pub fn of_state(
        dseq: u64,
        place: String,
        hosting: &str,
        state: &AccountState,
    ) -> Result<Self, Failure> {
        let mut own_funds = 0_u128;
        for depositor in &state.deposits {
            if let Some(balance) = depositor
                .balance
                .as_ref()
                .filter(|balance| depositor.owner == hosting && balance.denom == ACT)
            {
                let atoms = balance.amount.parse::<u128>().map_err(|_| {
                    NODE_ANSWER_UNREADABLE.failure(format!(
                        "the chain answered the entry {:?} of an escrow, which is no amount",
                        balance.amount
                    ))
                })?;
                own_funds = own_funds.saturating_add(atoms);
            }
        }

        let funds = match state.funds.iter().find(|funds| funds.denom == ACT) {
            Some(funds) => funds.amount.parse::<i128>().map_err(|_| {
                NODE_ANSWER_UNREADABLE.failure(format!(
                    "the chain answered the funds {:?} of an escrow, which are no amount",
                    funds.amount
                ))
            })?,
            None => 0,
        };

        Ok(Self {
            dseq,
            place,
            provider: None,
            price: None,
            state: Stored::of_chain(state.state)?,
            entries: Entries::of(state),
            funds,
            own_funds,
            settled_at: u64::try_from(state.settled_at).map_err(|_| {
                NODE_ANSWER_UNREADABLE
                    .failure("the chain answered a settlement at a negative height")
            })?,
        })
    }

    /// What the escrow holds at `height` as the chain would settle it now: the funds less the
    /// rate times the blocks since the settlement (`accountSettle`), in atoms; the funds as
    /// stored for an escrow with no lease, which draws nothing, and one not stored as open.
    pub fn balance_at(&self, height: u64) -> Result<i128, Failure> {
        let (Some(price), Stored::Open) = (self.price, self.state) else {
            return Ok(self.funds);
        };
        let drawn = i128::try_from(price)
            .ok()
            .and_then(|price| price.checked_mul(i128::from(height.saturating_sub(self.settled_at))))
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("a lease that draws more than fits"))?;

        Ok(self.funds - drawn)
    }

    /// What the hosting account's own entries hold in whole units of `uact`: what the close of
    /// the deployment gives back to it.
    pub fn own_whole(&self) -> u128 {
        self.own_funds / ATOMS.unsigned_abs()
    }

    /// What the escrow stores in whole units of `uact`, as the last settlement left it: 0 when it
    /// stores nothing or a debt.
    pub fn stored_whole(&self) -> u128 {
        u128::try_from(self.funds).unwrap_or(0) / ATOMS.unsigned_abs()
    }

    /// The units of `uact` a deposit must add so that the funds the escrow stores reach `target`:
    /// 0 when they do. The funds change only at a settlement, so this does not move between
    /// settlements and the plan that shows it keeps its digest.
    pub fn missing_for(&self, target: u128) -> Result<u128, Failure> {
        let wanted = i128::try_from(target)
            .ok()
            .and_then(|target| target.checked_mul(ATOMS))
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("a target that does not fit"))?;
        let missing = wanted - self.funds;

        Ok(u128::try_from(missing)
            .unwrap_or(0)
            .div_ceil(ATOMS.unsigned_abs()))
    }

    /// The blocks the escrow lasts at `height` at the lease's price: 0 when it is spent; `None`
    /// without a lease.
    pub fn runway_blocks(&self, height: u64) -> Result<Option<u128>, Failure> {
        let Some(price) = self.price else {
            return Ok(None);
        };
        let balance = u128::try_from(self.balance_at(height)?).unwrap_or(0);

        balance.checked_div(price).map(Some).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a lease with the price 0")
        })
    }

    /// Whether the escrow holds nothing at `height` though the chain stored it as open.
    pub fn ran_dry(&self, height: u64) -> Result<bool, Failure> {
        Ok(self.state == Stored::Open && self.price.is_some() && self.balance_at(height)? <= 0)
    }
}

/// The open deployments of the hosting account that carry the hash of bucket `bucket_id` (XS-8),
/// each with its escrow and its lease, in the order of their places.
pub async fn read(
    chain: &ChainRead,
    hosting: &Address,
    bucket_id: u64,
) -> Result<Vec<ReplicaEscrow>, Failure> {
    let hash = deployment_hash(bucket_id);
    let mut found = Vec::new();
    for entry in active_deployments(chain, hosting)
        .await
        .map_err(Failure::from)?
    {
        if let Some(held) = replica_escrow(chain, hosting, entry, &hash).await? {
            found.push(held);
        }
    }
    found.sort_by_key(|each| (place_index(&each.place), each.dseq));

    Ok(found)
}

/// What [`read`] gives, and the deployments the bucket's replicas still sit at that are no longer
/// active: the transaction that overdraws an escrow closes its deployment too (the hooks of
/// `x/market`), so an escrow stored as overdrawn or closed is found only there, at the lease of a
/// replica the bucket keeps (RETAINED). Each is read in any state, and none has a lease that
/// lasts, so it has no price.
pub async fn read_held(
    chain: &ChainRead,
    hosting: &Address,
    bucket_id: u64,
) -> Result<Vec<ReplicaEscrow>, Failure> {
    let hash = deployment_hash(bucket_id);
    let mut found = read(chain, hosting, bucket_id).await?;
    let mut looked_up = BTreeSet::new();
    for replica in replicas(chain, bucket_id).await.map_err(Failure::from)? {
        let Some(lease) = replica.lease else { continue };
        if lease.owner != hosting.as_str()
            || found.iter().any(|each| each.dseq == lease.dseq)
            || !looked_up.insert(lease.dseq)
        {
            continue;
        }
        for entry in deployments_of(chain, hosting, lease.dseq)
            .await
            .map_err(Failure::from)?
        {
            if let Some(held) = replica_escrow(chain, hosting, entry, &hash).await? {
                found.push(held);
            }
        }
    }
    found.sort_by_key(|each| (place_index(&each.place), each.dseq));

    Ok(found)
}

/// The escrow and the lease of a deployment that carries `hash`, as the chain answered it; `None`
/// for another bucket's.
async fn replica_escrow(
    chain: &ChainRead,
    hosting: &Address,
    entry: QueryDeploymentResponse,
    hash: &[u8],
) -> Result<Option<ReplicaEscrow>, Failure> {
    let Some(deployment) = entry.deployment.filter(|held| *held.hash == *hash) else {
        return Ok(None);
    };
    let dseq = deployment.id.map(|id| id.dseq).unwrap_or_default();
    let account = entry
        .escrow_account
        .as_ref()
        .and_then(|account| account.state.as_ref())
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered no escrow of a deployment")
        })?;
    let place = entry
        .groups
        .first()
        .and_then(|group| group.group_spec.as_ref())
        .map(|spec| spec.name.clone())
        .unwrap_or_default();
    let mut escrow = ReplicaEscrow::of_state(dseq, place, hosting.as_str(), account)?;
    let mut lease = None;
    for held in leases_of(chain, hosting, dseq)
        .await
        .map_err(Failure::from)?
    {
        let state = lease::State::try_from(held.state).unwrap_or(lease::State::Invalid);
        if state == lease::State::Active || state == lease::State::Reclaiming {
            let price = held
                .price
                .as_ref()
                .and_then(|price| price.amount.parse::<u128>().ok())
                .ok_or_else(|| {
                    NODE_ANSWER_UNREADABLE
                        .failure("the chain answered a lease with a price that is no amount")
                })?;
            if price == 0 {
                return Err(lease_at_price_zero(dseq));
            }
            lease = Some((held.id.map(|id| id.provider).unwrap_or_default(), price));
        }
    }
    if let Some((provider, price)) = lease {
        escrow.provider = Some(provider);
        escrow.price = Some(price);
    }

    Ok(Some(escrow))
}

/// The `MsgAccountDeposit` of `amount` `uact` from the balance of the hosting account `account`
/// into the escrow of its deployment `dseq`, for `bucket fund` and the repeat of `mb`.
pub fn deposit_message(account: &str, dseq: &str, amount: &str) -> TxMessage {
    TxMessage::of(&MsgAccountDeposit {
        signer: account.to_owned(),
        id: Some(EscrowId {
            scope: Scope::Deployment as i32,
            xid: format!("{account}/{dseq}"),
        }),
        deposit: Some(Deposit {
            amount: Some(ChainCoin {
                denom: ACT.to_owned(),
                amount: amount.to_owned(),
            }),
            sources: vec![Source::Balance as i32],
        }),
    })
}

/// The order of a place: `primary` first, then `backup-1`, `backup-2`, …
fn place_index(place: &str) -> usize {
    match place {
        "primary" => 0,
        other => other
            .strip_prefix("backup-")
            .and_then(|number| number.parse().ok())
            .unwrap_or(usize::MAX),
    }
}

#[cfg(test)]
mod tests {
    use aura_chain_sdk::aura::base::deposit::v1::Source;
    use aura_chain_sdk::aura::escrow::types::v1::Depositor;
    use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;

    use super::*;
    use crate::swap::AKT;

    fn depositor(source: Source, denom: &str) -> Depositor {
        Depositor {
            owner: "aura1depositor".to_owned(),
            height: 1,
            source: source as i32,
            balance: Some(DecCoin {
                denom: denom.to_owned(),
                amount: "not read".to_owned(),
            }),
        }
    }

    fn state(deposits: Vec<Depositor>) -> AccountState {
        AccountState {
            deposits,
            ..Default::default()
        }
    }

    #[test]
    fn an_entry_in_uact_or_in_another_denomination_is_of_the_kind_its_denomination_makes_it() {
        let entries = Entries::of(&state(vec![
            depositor(Source::Balance, ACT),
            depositor(Source::Balance, AKT),
            depositor(Source::Grant, ACT),
        ]));

        assert_eq!(
            entries,
            Entries {
                balance: 2,
                denom: 1
            }
        );
        assert_eq!(entries.total(), 3);
        assert_eq!(Entries::of(&AccountState::default()), Entries::default());
    }

    fn replica(price: Option<u128>, funds: i128) -> ReplicaEscrow {
        ReplicaEscrow {
            dseq: 5,
            place: "primary".to_owned(),
            provider: None,
            price,
            state: Stored::Open,
            entries: Entries::default(),
            funds,
            own_funds: 0,
            settled_at: 0,
        }
    }

    #[test]
    fn a_lease_at_the_price_zero_has_no_runway_and_is_no_panic() {
        let held = replica(Some(0), 100 * ATOMS);

        assert!(held.runway_blocks(10).is_err());
        assert_eq!(replica(None, 100 * ATOMS).runway_blocks(10).unwrap(), None);
    }

    #[test]
    fn the_deposit_that_reaches_a_target_is_the_whole_units_the_stored_funds_lack() {
        let held = replica(Some(ATOMS.unsigned_abs() * 8), 500_000 * ATOMS);

        assert_eq!(held.missing_for(1_000_000).unwrap(), 500_000);
        assert_eq!(held.missing_for(500_000).unwrap(), 0);
        assert_eq!(held.missing_for(400_000).unwrap(), 0);
        assert_eq!(
            replica(Some(1), 500_000 * ATOMS + 1)
                .missing_for(500_001)
                .unwrap(),
            1,
            "a part of a unit is paid whole"
        );
        assert_eq!(replica(Some(1), -3 * ATOMS).missing_for(10).unwrap(), 13);
        assert!(held.missing_for(u128::MAX).is_err());
    }
}
