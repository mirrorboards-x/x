//! What `rb` and `bucket update` share in the plan and in the sending of their transactions: the
//! transaction a plan lists, the checks of its costs (the block's gas limit, the fee of the acting
//! key), and the one place a step is simulated against the plan's bound and signed (x-spec
//! 04-porty: a router writes no retry loop; the limits are the host's).
//!
//! The gas a step signs (decision G2 of `lead`, 2026-12-13): the plan assumes the bound of the step
//! (the chain's limit of its gas, 1.5 times the simulated gas rounded up to 10 000) and shows its gas
//! and its fee as the most the step can ask and cost. Right before it signs, [`estimate_to_sign`] simulates the step, and the step signs the gas of that
//! simulation times the network's adjustment, with the fee that follows, but not more than the
//! bound ([`G2_NOTE`] says it in a plan).
//! The plan and its digest hold the bound only, so a simulation lower than the bound changes
//! neither. `mb` signs its steps through the same function.

use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Coin, Failure, KeyLabel, SafeInteger};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::{ChainError, ChainRead, Estimate, Submitted, TxMessage};

use crate::continuation::{Held, HeldPlace, ToDo};
use crate::escrow::Entries;
use crate::gas::{ManagerStep, Path, Step};
use crate::ports::S3Ports;

/// What a plan says of the gas of a step (G2): the bound, and what the command signs. The
/// plan's gas and fee are upper bounds, `at most` in the text; the command signs the gas of its
/// simulation times the network's adjustment, which is never above them.
pub const G2_NOTE: &str = "the step's bound, the chain's limit of its gas, 1.5 times the \
    simulated gas, rounded up to 10 000: the command simulates it right before it signs, and \
    signs the gas of that simulation times the network's adjustment, not more than the bound";

/// A transaction the command signs, as the plan shows it: the most it asks and costs. The command
/// simulates it right before it signs and signs the gas of the simulation times the network's
/// adjustment, but not more than the bound, so its gas and fee are never more than these.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3ManagedTransaction)]
pub struct PlannedStep {
    pub what: ManagerStep,
    /// The most gas the transaction asks for: the step's bound ([`ManagerStep::expected_gas`], the
    /// chain's limit of its gas, 1.5 times the simulated gas rounded up to 10 000). The command signs the gas of a simulation times the
    /// network's adjustment, but not more than the bound.
    pub gas: SafeInteger,
    /// The most the fee is: the fee of that gas. The command signs the fee of the gas it signs.
    pub fee: Coin,
    /// Whether the gas is the plan's assumption and not a simulation: always, for the plan holds
    /// the bound and not the result of a simulation.
    pub gas_assumed: bool,
}

impl PlannedStep {
    pub fn of(what: ManagerStep, estimate: &Estimate) -> Result<Self, Failure> {
        Ok(Self {
            what,
            gas: SafeInteger::try_from(estimate.gas_wanted())?,
            fee: estimate.fee().clone(),
            gas_assumed: true,
        })
    }
}

/// Why the costs of the transactions cannot be met.
#[derive(Debug)]
pub(crate) enum CostRefusal {
    /// A block takes no transaction that asks for more gas than its limit.
    OverBlockGas {
        transaction: &'static str,
        gas: u64,
        limit: u64,
    },
    /// The key whose fee the transactions take cannot pay them all.
    SignerFunds {
        key: String,
        needed: String,
        balance: String,
    },
}

/// The checks of the plan on `steps`, each with its estimate: no step asks for more gas than the
/// block's limit, and `payer` can pay the fees of all of them. `None` when both hold.
pub(crate) async fn check_costs(
    chain: &ChainRead,
    payer: &Address,
    steps: &[(ManagerStep, &Estimate)],
) -> Result<Option<CostRefusal>, Failure> {
    let limit = chain.block_max_gas().await?;
    if let Some(limit) = limit
        && let Some((step, estimate)) = steps.iter().find(|(_, each)| each.gas_wanted() > limit)
    {
        return Ok(Some(CostRefusal::OverBlockGas {
            transaction: step.text(),
            gas: estimate.gas_wanted(),
            limit,
        }));
    }
    let denom = steps
        .first()
        .map(|(_, estimate)| estimate.fee().denom.clone())
        .unwrap_or_default();
    let needed: u128 = steps
        .iter()
        .map(|(_, estimate)| estimate.fee().amount.as_str().parse::<u128>().unwrap_or(0))
        .sum();
    let held = spendable_balance(chain, payer, &denom).await?;

    Ok((held < needed).then(|| CostRefusal::SignerFunds {
        key: payer.to_string(),
        needed: format!("{needed} {denom}"),
        balance: format!("{held} {denom}"),
    }))
}

/// Why a step is not signed after its simulation.
pub(crate) enum Unsigned {
    /// The simulation was refused, or its call failed: nothing was signed.
    Refused(ChainError),
    /// The simulation used more gas than the plan assumed: nothing was signed.
    OverExpected { gas: u64, expected: u64 },
}

/// The estimate a step signs (G2): `transaction` simulated now, with its gas as the simulation
/// times the network's adjustment, but not more than the `bound` the plan showed, and the fee of
/// that gas at the network's price. A simulation above the bound is [`Unsigned::OverExpected`]. The one place
/// a step is simulated before it is signed, for `rb`, `bucket update` and `mb`.
pub(crate) async fn estimate_to_sign(
    reading: &ChainRead,
    signers: &[KeyLabel],
    bound: u64,
    transaction: &TxMessage,
) -> Result<Estimate, Unsigned> {
    let simulated = reading
        .estimate(signers, std::slice::from_ref(transaction))
        .await
        .map_err(Unsigned::Refused)?;
    if simulated.gas_used() > bound {
        return Err(Unsigned::OverExpected {
            gas: simulated.gas_used(),
            expected: bound,
        });
    }

    reading
        .estimate_at_most(simulated, bound)
        .map_err(|failure| Unsigned::Refused(ChainError::from(failure)))
}

/// Why a step did not go through.
pub(crate) enum StepFailure {
    /// The simulation was refused, or its call failed: nothing was signed.
    NotSent(Failure),
    /// The simulation used more gas than the plan assumed: nothing was signed.
    OverExpected { gas: u64, expected: u64 },
    /// The node or the block refused the transaction: it changed nothing.
    Refused(Failure),
    /// The transaction was sent and its outcome is unknown. With `included` a block took it with
    /// code 0, so its messages ran and only the node's answer for it could not be read; without,
    /// nothing proves a block took it, and it may still be in one. `hash` is the transaction's.
    Unknown {
        failure: Failure,
        included: bool,
        hash: String,
    },
}

/// Sends the steps of a command: each simulated first, so gas above what the plan assumed means
/// the fee it showed does not cover it and the key signs nothing more, and signed with the gas of
/// that simulation ([`estimate_to_sign`]).
pub(crate) struct Sender<'a> {
    pub ports: &'a S3Ports,
    pub reading: &'a ChainRead,
    pub signers: &'a [KeyLabel],
}

impl Sender<'_> {
    pub async fn send(&self, bound: u64, transaction: TxMessage) -> Result<Submitted, StepFailure> {
        let to_sign = match estimate_to_sign(self.reading, self.signers, bound, &transaction).await
        {
            Ok(estimate) => estimate,
            Err(Unsigned::Refused(error)) => {
                return Err(StepFailure::NotSent(Failure::from(error)));
            }
            Err(Unsigned::OverExpected { gas, expected }) => {
                return Err(StepFailure::OverExpected { gas, expected });
            }
        };

        self.ports
            .chain
            .submit(self.signers, vec![transaction], &to_sign)
            .await
            .map_err(|error| match error {
                ChainError::OutcomeUnknown {
                    included, ref hash, ..
                } => StepFailure::Unknown {
                    included,
                    hash: hash.clone(),
                    failure: crate::made::unknown_with_its_hash(error),
                },
                error => StepFailure::Refused(Failure::from(error)),
            })
    }
}

/// What the estimates of the steps of a replica's pipeline are taken from: the paths of the steps,
/// the number of replicas, the market's `OrderMaxBids`, the estimate of the create, and what the
/// chain holds and what is left to do, place by place.
pub(crate) struct Assumed<'a> {
    pub hosted: Path,
    pub updated: Path,
    pub replicas: u64,
    pub order_max_bids: u64,
    pub create: Estimate,
    pub held: &'a Held,
    pub to_do: &'a ToDo,
}

/// The estimates of the create and of the transactions of the replicas, which the command
/// simulates and refuses above the assumed gas (`create_gas_over_expected`,
/// `replicas_gas_over_expected`): the create, one batch of deployments, and for each replica a
/// lease and, if it gets no bid, a close, each of the same gas.
pub(crate) struct ReplicaEstimates {
    pub create: Estimate,
    pub create_deployments: Estimate,
    pub lease: Estimate,
    /// The dearest of the closes of the paused deployments this call sends, which the check of
    /// the block's gas takes; each place's own is in `closes_of_paused`.
    pub dearest_close_of_paused: Estimate,
    /// The dearest of the closes this call may send in place of a lease, which the check of the
    /// block's gas and the text of the fee ("each <fee>") take; the check of the fees sums each
    /// place's own, in `closes_without_bid`.
    pub dearest_close_without_bid: Estimate,
    /// The close of the paused deployment of each place, bound by the entries of its escrow.
    pub closes_of_paused: Vec<Estimate>,
    /// The close of the deployment of each place that gets no bid, bound by the entries of its
    /// escrow when the deployment exists already (a repeat), and by the owner's one entry when
    /// this call makes it.
    pub closes_without_bid: Vec<Estimate>,
    pub declare: Estimate,
    pub update: Estimate,
    pub replicas: u64,
    /// How many deployments the batch makes, and how many replicas the declarations declare.
    pub deploying: u64,
    pub declaring: u64,
    pub order_max_bids: u64,
    /// The path of every `MsgHostingExec`: the create, the deployments, the leases, the closes and
    /// the declarations.
    pub hosted: Path,
    /// The path of the `MsgUpdateBucket`.
    pub updated: Path,
}

impl ReplicaEstimates {
    /// The estimates of the steps of `assumed`, each at the gas the plan assumes for it (G2): a
    /// close is bound by the entries of the escrow it returns, those the chain holds for a
    /// deployment that exists and the owner's one for a deployment this call makes.
    pub fn of(chain: &ChainRead, assumed: Assumed<'_>) -> Result<Self, Failure> {
        let Assumed {
            hosted,
            updated,
            replicas,
            order_max_bids,
            create,
            held,
            to_do,
        } = assumed;
        let deploying = u64::try_from(to_do.deploy.len()).unwrap_or(u64::MAX);
        let declaring = u64::try_from(to_do.declare.len()).unwrap_or(u64::MAX);
        let assumed = |step: Step, path: Path| {
            let count = match step {
                Step::CreateDeployments => deploying,
                Step::DeclareReplicas => declaring,
                _ => replicas,
            };

            chain.estimate_of_gas_wanted(step.expected_gas(path, count, order_max_bids))
        };
        // A close is bound by the entries of the escrow it returns: those the chain holds for a
        // deployment that exists, and the owner's one for a deployment this call makes.
        let close_over = |step: Step, entries: Entries| {
            chain.estimate_of_gas_wanted(step.expected_gas_over(
                hosted,
                replicas,
                order_max_bids,
                &entries,
            ))
        };
        let entries_of = |place: &HeldPlace| {
            place
                .escrow
                .as_ref()
                .map_or(Entries::plain(1), |escrow| escrow.entries)
        };
        let closes_of_paused = held
            .places
            .iter()
            .map(|place| close_over(Step::ClosePausedDeployment, entries_of(place)))
            .collect::<Result<Vec<_>, _>>()?;
        let closes_without_bid = held
            .places
            .iter()
            .enumerate()
            .map(|(index, place)| {
                close_over(
                    Step::CloseDeployment,
                    if to_do.deploy.contains(&index) {
                        Entries::plain(1)
                    } else {
                        entries_of(place)
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Only the closes this call can send count: the escrow of a place that closes nothing, which a
        // stranger may have dusted, raises no check. Without any, the check of the step is not made.
        let dearest_of = |places: &[usize], estimates: &[Estimate], step: Step| {
            places
                .iter()
                .map(|place| &estimates[*place])
                .max_by_key(|estimate| estimate.gas_wanted())
                .cloned()
                .map_or_else(|| assumed(step, hosted), Ok)
        };
        let dearest_close_of_paused =
            dearest_of(&to_do.close, &closes_of_paused, Step::ClosePausedDeployment)?;
        let dearest_close_without_bid =
            dearest_of(&to_do.bid, &closes_without_bid, Step::CloseDeployment)?;
        Ok(Self {
            create,
            create_deployments: assumed(Step::CreateDeployments, hosted)?,
            lease: assumed(Step::CreateLease, hosted)?,
            dearest_close_of_paused,
            dearest_close_without_bid,
            closes_of_paused,
            closes_without_bid,
            declare: assumed(Step::DeclareReplicas, hosted)?,
            update: assumed(Step::UpdateBucket, updated)?,
            replicas,
            deploying,
            declaring,
            order_max_bids,
            hosted,
            updated,
        })
    }

    /// The path of `step`.
    pub fn path(&self, step: Step) -> Path {
        match step {
            Step::UpdateBucket => self.updated,
            _ => self.hosted,
        }
    }

    /// The gas the plan assumed for the close of the paused deployment of `place`.
    pub fn close_of_paused_bound(&self, place: usize) -> u64 {
        self.closes_of_paused[place].gas_wanted()
    }

    /// The gas the plan assumed for the close of the deployment of `place` that gets no bid.
    pub fn close_without_bid_bound(&self, place: usize) -> u64 {
        self.closes_without_bid[place].gas_wanted()
    }

    /// The gas the plan assumed for `step`, which a simulation must not exceed.
    pub fn bound(&self, step: Step) -> u64 {
        step.expected_gas(self.path(step), self.count(step), self.order_max_bids)
    }

    /// The replicas the gas of `step` follows: those it makes or declares, or all of them.
    fn count(&self, step: Step) -> u64 {
        match step {
            Step::CreateDeployments => self.deploying,
            Step::DeclareReplicas => self.declaring,
            _ => self.replicas,
        }
    }
}
