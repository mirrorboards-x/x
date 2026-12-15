use aura_chain_sdk::aura::bme::v1::MsgMintAct;
use aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use x_core::{CallContext, Coin, DecimalString, SafeInteger};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::bme::PendingSwap;
use x_ports::chain::identity::{hosting_account, organization_id};
use x_ports::chain::subject::organization_of;
use x_ports::chain::{ChainLimits, ChainRead, Estimate, TxMessage};

use crate::bucket::{coin_of, identity_of};
use crate::escrow::{self, Entries, Stored};
use crate::gas::{ManagerStep, Path, batches};
use crate::hosting::{GrantState, Hosting};
use crate::managed;
use crate::period::Period;
use crate::price::{MaxPrice, reserve_at};
use crate::routes::bucket::_command::fund::swap_refusal;
pub use crate::routes::bucket::_command::fund::{Error, Request};
use crate::steps::{CostRefusal, PlannedStep, check_costs};
use crate::swap::{ACT, AKT, PRICE_THRESHOLD_BPS};
use crate::swapping::{Funding, SwapPlan, akt_coin, cover, decimal_of, quote};

/// The most the chain takes in one deposit: it reads the amount as an int64.
pub(crate) const MOST_DEPOSITED: u128 = i64::MAX as u128;

/// What the command deposits into the escrow of one replica.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[schema(as = S3BucketFundReplica)]
pub struct Funded {
    /// `primary`, `backup-1`, …: the name of the deployment's group.
    pub place: String,
    pub dseq: DecimalString,
    /// The provider of the lease that draws the escrow.
    pub provider: String,
    /// What the lease draws a block, as the chain writes it.
    pub price_per_block: String,
    /// The price times the blocks of the period, rounded up to a whole unit.
    pub deposit: Coin,
    /// The state the chain stored: always `open`, since the others are refused.
    pub state: Stored,
    /// Whether the escrow holds nothing at the chain's last block though it is stored as open:
    /// the chain settles only when something touches it, and a withdraw of the provider before
    /// this deposit closes the deployment.
    pub ran_dry: bool,
    /// How many entries the escrow holds, which the gas follows.
    pub entries: SafeInteger,
}

/// A replica the command leaves out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = S3BucketFundSkipped)]
pub struct Skipped {
    pub place: String,
    pub dseq: DecimalString,
    pub reason: String,
}

/// A warning the person confirms by confirming the plan.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = S3BucketFundWarning)]
pub struct Warning {
    /// `escrow_ran_dry`.
    pub code: String,
    pub text: String,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = S3BucketFundPlan)]
pub struct Response {
    /// A deposit moves money, so it asks the person first.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    pub identity: String,
    pub bucket_id: DecimalString,
    /// The period as written, e.g. `30d`, and its blocks at 6 s a block.
    pub period: String,
    pub blocks: DecimalString,
    /// The hosting account that pays, and the grant that opens it to the acting key.
    pub hosting: Hosting,
    /// The replicas that get a deposit, in the order of their places.
    pub replicas: Vec<Funded>,
    /// The replicas that get none.
    pub skipped: Vec<Skipped>,
    /// All the deposits together, in `uact`.
    pub total: Coin,
    /// What the hosting account holds of the ACT the deposits take and the swap that makes up
    /// what it lacks.
    pub funding: Funding,
    /// The transactions in order: the swap, then the deposits, a batch each.
    pub transactions: Vec<PlannedStep>,
    /// The block's gas limit of the consensus params; `null` when there is none (-1).
    pub block_max_gas: Option<DecimalString>,
    pub warnings: Vec<Warning>,
}

/// One `MsgHostingExec` of deposits, and the bound a simulation of it must not exceed.
pub(crate) struct Batch {
    pub messages: Vec<TxMessage>,
    pub bound: u64,
    pub deposits: Vec<Funded>,
}

pub(crate) struct Planned {
    pub plan: Response,
    pub swap: Option<MsgMintAct>,
    pub pending: Vec<PendingSwap>,
    pub batches: Vec<Batch>,
}

/// The plan of `s3 bucket fund`: the bucket's replica deployments (XS-8 hash on the hosting
/// account) with their leases and escrows as the chain holds them, and for each leased one the
/// deposit of the lease's price times the blocks of `--for`, batched as `MsgHostingExec`
/// carries them and bounded by the entries of each escrow. An escrow stored as overdrawn or closed
/// is refused: the chain closes the deployment of an escrow it overdraws, so it is found at the
/// lease of a replica the bucket keeps, in any state of its deployment ([`escrow::read_held`]);
/// one stored as open whose funds ran dry is funded, with a warning.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let period = Period::parse(&request.period).map_err(|reason| Error::PeriodInvalid {
        flag: "--for".to_owned(),
        reason,
    })?;
    let key = context.required_acting_key()?;
    let identified = managed::identify(context, chain, &request.bucket).await?;
    let held = &identified.record.bucket;
    if held.destroyed {
        return Err(Error::BucketDestroyed {
            address: identified.address.clone(),
        }
        .into());
    }
    // A deleted bucket's replicas are retained and their deployments closed or closing, so the
    // refusal comes before any escrow is read.
    if held.deleted {
        return Err(Error::BucketDeleted {
            address: identified.address.clone(),
        }
        .into());
    }
    for checked in [&identified.identity, &identified.acting] {
        if checked.status == aura_chain_sdk::aura::identity::v1::IdentityStatus::Disabled as i32
            || checked.status == aura_chain_sdk::aura::identity::v1::IdentityStatus::Deleted as i32
        {
            return Err(Error::IdentityDisabled {
                identity: checked.name.clone(),
            }
            .into());
        }
    }
    let organization = match organization_id(&identified.acting) {
        id if id == identified.acting.id => identified.acting.clone(),
        id => identity_of(chain, id).await?,
    };
    let hosting_address = hosting_account(organization.id);
    let escrows = escrow::read_held(chain, &hosting_address, held.id).await?;
    let height = chain.status().await?.height;

    let mut replicas = Vec::new();
    let mut skipped = Vec::new();
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    for each in &escrows {
        if each.state != Stored::Open {
            return Err(Error::ReplicaEscrowUnusable {
                address: identified.address.clone(),
                place: each.place.clone(),
                dseq: each.dseq.to_string(),
                state: format!("{:?}", each.state).to_lowercase(),
            }
            .into());
        }
        let (Some(price), Some(provider)) = (each.price, each.provider.clone()) else {
            skipped.push(Skipped {
                place: each.place.clone(),
                dseq: DecimalString::from(each.dseq),
                reason: "no active lease: nothing to fund".to_owned(),
            });
            continue;
        };
        let amount = reserve_at(price, period.blocks()).ok_or_else(|| Error::PeriodInvalid {
            flag: "--for".to_owned(),
            reason: format!(
                "{} blocks at the price of the lease of the deployment {} do not fit an amount: \
                 write a shorter period",
                period.blocks(),
                each.dseq
            ),
        })?;
        // The chain reads the amount of a deposit as an int64 (`AuthorizeDeposits`), and a larger
        // one fails the transaction.
        if amount > MOST_DEPOSITED {
            return Err(Error::PeriodInvalid {
                flag: "--for".to_owned(),
                reason: format!(
                    "the deposit of {amount} {ACT} into the escrow of the deployment {} is more \
                     than the chain takes in one deposit, {MOST_DEPOSITED}: write a shorter period",
                    each.dseq
                ),
            }
            .into());
        }
        replicas.push(Funded {
            place: each.place.clone(),
            dseq: DecimalString::from(each.dseq),
            provider,
            price_per_block: MaxPrice::from_atoms(price).text(),
            deposit: coin_of(Some(ChainCoin {
                denom: ACT.to_owned(),
                amount: amount.to_string(),
            }))?,
            state: each.state,
            ran_dry: each.ran_dry(height)?,
            entries: SafeInteger::try_from(each.entries.total())?,
        });
        entries.push(each.entries);
    }
    let total: u128 = replicas
        .iter()
        .map(|each| each.deposit.amount.as_str().parse::<u128>().unwrap_or(0))
        .try_fold(0_u128, u128::checked_add)
        .ok_or_else(|| Error::PeriodInvalid {
            flag: "--for".to_owned(),
            reason: "the deposits together do not fit an amount: write a shorter period".to_owned(),
        })?;
    if replicas.iter().any(|each| each.ran_dry) {
        warnings.push(Warning {
            code: escrow::ESCROW_RAN_DRY.to_owned(),
            text: "the escrow of a replica holds nothing now though the chain stored it as open \
                   (it settles only when something touches it): this deposit saves it only if it \
                   lands before the provider's next withdraw of its lease, which settles the \
                   account, finds it overdrawn and closes the deployment"
                .to_owned(),
        });
    }

    let hosting = Hosting::read(
        chain,
        &organization,
        &key.address(),
        key.delegated.is_some(),
        vec![MsgAccountDeposit::type_url()],
    )
    .await?;
    let covered = cover(chain, &hosting_address, total)
        .await
        .map_err(swap_refusal)?;
    let signs_as_the_active_key =
        key.delegated.is_none() && key.address().as_str() == organization.active_key;
    if covered.shortfall > 0 && !signs_as_the_active_key {
        return Err(Error::SwapNeedsActiveKey {
            key: key.address().to_string(),
            active_key: organization.active_key.clone(),
            organization: organization_of(&identified.acting.name).to_owned(),
            shortfall: covered.shortfall.to_string(),
        }
        .into());
    }
    let quoted = match covered.shortfall {
        0 => None,
        shortfall => Some(quote(chain, shortfall).await.map_err(swap_refusal)?),
    };
    let burn_ceiling = quoted.as_ref().map_or(0, |quote| quote.ceiling.amount);
    if burn_ceiling > 0 {
        let balance = spendable_balance(chain, &hosting_address, AKT).await?;
        if balance < burn_ceiling {
            return Err(Error::HostingAccountFundsInsufficient {
                organization: organization_of(&identified.acting.name).to_owned(),
                hosting_account: hosting_address.to_string(),
                needed: format!("{burn_ceiling} {AKT}"),
                purpose: "the most the swap that supplies the ACT of the deposits may burn"
                    .to_owned(),
                balance: format!("{balance} {AKT}"),
            }
            .into());
        }
    }

    // The deposits go in batches of at most 16 messages, each within the block's gas limit by the
    // bound of the entries of its escrows.
    let block_limit = chain.block_max_gas().await?;
    let path = hosting.path();
    let items: Vec<((TxMessage, Funded), Entries)> = replicas
        .iter()
        .zip(&entries)
        .map(|(each, entries)| {
            let message = escrow::deposit_message(
                &hosting.account,
                each.dseq.as_str(),
                each.deposit.amount.as_str(),
            );

            ((message, each.clone()), *entries)
        })
        .collect();
    let mut steps_of_cost: Vec<(ManagerStep, Estimate)> = Vec::new();
    if quoted.is_some() {
        steps_of_cost.push((
            ManagerStep::MintAct,
            chain.estimate_of_gas_wanted(ManagerStep::MintAct.expected_gas(Path::Direct, 0))?,
        ));
    }
    let mut made = Vec::new();
    for (bound, items) in batches(ManagerStep::DepositEscrows, path, items, block_limit) {
        steps_of_cost.push((
            ManagerStep::DepositEscrows,
            chain.estimate_of_gas_wanted(bound)?,
        ));
        let (messages, deposits): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        made.push(Batch {
            messages,
            bound,
            deposits,
        });
    }
    let costed: Vec<(ManagerStep, &Estimate)> = steps_of_cost
        .iter()
        .map(|(step, estimate)| (*step, estimate))
        .collect();
    if let Some(refusal) = check_costs(chain, &key.acting_address(), &costed).await? {
        return Err(match refusal {
            CostRefusal::OverBlockGas {
                transaction,
                gas,
                limit,
            } => Error::TransactionOverBlockGas {
                transaction: transaction.to_owned(),
                gas,
                limit,
            },
            CostRefusal::SignerFunds {
                key,
                needed,
                balance,
            } => Error::SignerFundsInsufficient {
                key,
                needed,
                balance,
            },
        }
        .into());
    }
    if hosting.grant == GrantState::Missing && !made.is_empty() {
        return Err(Error::HostingGrantMissing {
            signer: hosting.signer.clone(),
            key: key.address().to_string(),
            lacking: hosting.lacking.join(", "),
        }
        .into());
    }
    // A grant the deposits go through must outlast the command: each transaction and its block, and
    // the swap's wait.
    if let (true, GrantState::Present, Some(expires)) =
        (!made.is_empty(), hosting.grant, hosting.grant_expires())
    {
        let run = longest_run(
            chain.limits(),
            costed.len(),
            covered.pending.len() + usize::from(quoted.is_some()),
        );
        let now = chain.last_block_time().await?;
        let until = x_ports::clock::UnixTime {
            seconds: now
                .seconds
                .saturating_add(i64::try_from(run.as_secs()).unwrap_or(i64::MAX)),
            nanoseconds: now.nanoseconds,
        };
        if expires <= until {
            return Err(Error::GrantExpiresTooSoon {
                grant: format!(
                    "{} from {} to {}",
                    x_ports::chain::grants::hosting_exec_type_url(),
                    hosting.signer,
                    key.address()
                ),
                expires: expires.to_string(),
                until: until.to_string(),
                run: run.as_secs(),
            }
            .into());
        }
    }

    let swap = quoted.as_ref().map(|quote| MsgMintAct {
        owner: hosting.account.clone(),
        to: hosting.account.clone(),
        coins_to_burn: Some(akt_coin(quote.burn.amount)),
    });
    let mut steps = Vec::new();
    if !covered.incoming.is_empty() {
        steps.push(format!(
            "wait for the {} swap(s) of AKT for ACT that an earlier call sent and the module has \
             not settled: {} ACT are incoming at the oracle's price of the moment; no swap is made \
             again for that ACT",
            covered.incoming.len(),
            covered.act_incoming
        ));
    }
    if let Some(quote) = &quoted {
        steps.push(format!(
            "swap AKT for ACT in bme with MsgMintACT, sent directly as MsgHostingExec by the \
             organization's active key, never through a grant (BU-30), from the hosting account \
             {}: the least AKT that gives the {} ACT it lacks after the module's spread of {} \
             basis points, never more than {} {AKT}, the burn at a price at most {}% lower; asking \
             at most {} gas; then wait until the module settles it at an epoch block (ID-71)",
            hosting.account,
            covered.shortfall,
            quote.rule.mint_spread_bps,
            quote.ceiling.amount,
            PRICE_THRESHOLD_BPS / 100,
            ManagerStep::MintAct.expected_gas(Path::Direct, 0),
        ));
    }
    let blocks = period.blocks();
    for skip in &skipped {
        steps.push(format!(
            "the place {} (deployment {}): {}",
            skip.place,
            skip.dseq.as_str(),
            skip.reason
        ));
    }
    let batch_count = made.len();
    for (index, batch) in made.iter().enumerate() {
        steps.push(format!(
            "deposit into the escrow of {} replica(s) with MsgAccountDeposit from the hosting \
             account {}'s balance, one MsgHostingExec of the hosting account (ID-74), batch {} of \
             {batch_count}: {}; each deposit is the price of the replica's lease times the \
             {blocks} blocks of {period} at 6 s a block, so that the escrow lasts that long at \
             that price; asking at most {} gas",
            batch.deposits.len(),
            hosting.account,
            index + 1,
            batch
                .deposits
                .iter()
                .map(|each| format!(
                    "{} (deployment {}, at {} a block) {} {ACT}",
                    each.place,
                    each.dseq.as_str(),
                    each.price_per_block,
                    each.deposit.amount.as_str()
                ))
                .collect::<Vec<_>>()
                .join("; "),
            batch.bound,
        ));
    }
    if made.is_empty() {
        steps.push("no replica has a lease to fund, so nothing is sent".to_owned());
    }
    for warning in &warnings {
        steps.push(format!("WARNING: {}", warning.text));
    }

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: identified.address.clone(),
        identity: identified.identity.name.clone(),
        bucket_id: DecimalString::from(held.id),
        period: period.to_string(),
        blocks: DecimalString::from(blocks),
        hosting,
        replicas,
        skipped,
        total: coin_of(Some(ChainCoin {
            denom: ACT.to_owned(),
            amount: total.to_string(),
        }))?,
        funding: Funding {
            act_needed: decimal_of(total)?,
            act_held: decimal_of(covered.act_held)?,
            act_incoming: decimal_of(covered.act_incoming)?,
            pending_swaps: covered.pending_plans()?,
            act_shortfall: decimal_of(covered.shortfall)?,
            swap: quoted.as_ref().map(SwapPlan::of).transpose()?,
        },
        transactions: costed
            .iter()
            .map(|(step, estimate)| PlannedStep::of(*step, estimate))
            .collect::<Result<_, _>>()?,
        block_max_gas: chain.block_max_gas().await?.map(DecimalString::from),
        warnings,
    };

    Ok(Planned {
        plan,
        swap,
        pending: covered.pending,
        batches: made,
    })
}

/// The longest the command may run: a block wait for each of its `transactions`, and a swap wait
/// for the swaps it waits for.
fn longest_run(limits: ChainLimits, transactions: usize, swaps: usize) -> std::time::Duration {
    limits.block_wait * u32::try_from(transactions).unwrap_or(u32::MAX)
        + limits.swap_wait * u32::try_from(swaps).unwrap_or(u32::MAX)
}

/// The plan of `s3 bucket fund`: what the command would deposit, from the chain's reads; the
/// person confirms it, and the command refuses a plan that changed (`plan_changed`).
#[operation(
    summary = "Plan the funding of the escrow of the replicas of a bucket of XS3",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &crate::ports::S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command waits for each swap that waits, one after the other, and for its own: the
    /// longest run holds one wait of the swaps for each of them.
    #[test]
    fn the_longest_run_holds_a_swap_wait_for_each_swap_it_waits_for() {
        let limits = ChainLimits::default();
        let run = |swaps: usize| longest_run(limits, 2, swaps);
        let blocks = 2 * limits.block_wait;

        assert_eq!(run(0), blocks);
        assert_eq!(run(1), blocks + limits.swap_wait);
        assert_eq!(run(3), blocks + 3 * limits.swap_wait);
    }
}
