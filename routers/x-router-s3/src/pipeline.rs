//! The steps that make the replicas of a bucket (XS-8, XS-12, XS-13, XS-15, X-48), each place
//! by the same pipeline whatever command asks for it: the top-ups of the escrows a repeat holds,
//! the close of a deployment whose group the provider paused, the deployments of the places that
//! have none, the wait for the bids and the bid each takes, the close of a deployment that got none
//! and the lease of each bid taken, then the declarations, the primary and the wait for the votes.
//!
//! The pipeline reads what is left to do from [`ToDo`] and what the chain held from [`Held`], and
//! sends only that, each transaction simulated first and bound by the plan's estimates (G2,
//! [`ReplicaEstimates`]). Whatever stops it is [`Stopped`], and the command makes of it the
//! `failure` of its answer, because once the bucket exists no stop is an error.

use std::collections::BTreeMap;

use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment;
use aura_chain_sdk::aura::market::v1beta5::{Bid, MsgCreateLease};
use aura_chain_sdk::aura::xs3::v1::{LeaseId, MsgUpdateBucket};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{OperationError, Refused};
use x_core::{Address, DecimalString, Failure, KeyLabel, Transaction};
use x_ports::chain::deployment::DEPLOYMENT_EXISTS;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::provider::{attributes, is_xs3};
use x_ports::chain::xs3::bucket;
use x_ports::chain::{ChainError, ChainRead, Submitted, TxMessage};

use crate::bucket::ReplicaState;
use crate::continuation::{Held, ToDo};
use crate::funding::TopUpBatch;
use crate::gas::{ManagerStep, Step};
use crate::hosting::Hosting;
use crate::made::{
    DeclaredState, DeploymentState, MadeFailure, MadeReplica, MissingBid, ToppedUp, shown,
    unknown_with_its_hash,
};
use crate::manager::Manager;
use crate::ports::S3Ports;
use crate::price::MaxPrice;
use crate::replica::{Wanted, candidates, creation, declaration, dseq, lease_of};
use crate::steps::{
    ReplicaEstimates, Sender, StepFailure as SentFailure, Unsigned, estimate_to_sign,
};

/// Why the steps stopped, before the answer says it as a failure: the gas of a step above what the
/// plan assumed, no block above the height the deployments collided at, or a failure of a read or
/// a transaction.
#[derive(Debug)]
pub(crate) enum Stopped {
    /// The simulation of a step used more gas than the plan assumed, so the key signed nothing more.
    GasOverExpected {
        step: String,
        address: String,
        gas: u64,
        expected: u64,
    },
    /// The deployments collided with another deployment of the hosting account, and no block above
    /// their height came within the block wait.
    BlockMissing { height: u64, seconds: u64 },
    /// A read or a transaction failed.
    Failed(Failure),
}

impl From<Failure> for Stopped {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<ChainError> for Stopped {
    fn from(error: ChainError) -> Self {
        Self::Failed(Failure::from(error))
    }
}

/// What the pipeline needs to make the replicas of a bucket that exists: the chain, the key, the
/// hosting account that pays and signs the steps, the bucket and what each place is, and what the
/// plan assumed and found.
pub(crate) struct Pipeline<'a> {
    pub ports: &'a S3Ports,
    pub reading: &'a ChainRead,
    pub signers: &'a [KeyLabel],
    /// The organization's hosting account: it owns the deployments and `exec` sends the steps.
    pub hosting: &'a Hosting,
    /// The address of the bucket `<name>.<organization>`, which a gas refusal names.
    pub address: &'a str,
    /// Who signs the `MsgUpdateBucket` that sets the primary, when it is to be set.
    pub bucket_update: Option<&'a Manager>,
    pub estimates: &'a ReplicaEstimates,
    pub bucket_id: u64,
    pub quota_bytes: u64,
    pub max_price: MaxPrice,
    pub deposit: &'a ChainCoin,
    /// The provider each place wants a bid from, the primary first.
    pub wanted: Vec<Wanted>,
    /// The deposits into the escrows of the replicas the chain holds, which a repeat makes first.
    pub top_ups: &'a [TopUpBatch],
    /// What is left to do, and what the chain held when the plan was made.
    pub to_do: &'a ToDo,
    pub held: &'a Held,
}

/// What came of the replicas: a deployment each, the provider each leased, the ones that got no
/// bid, and the failure that stopped the steps, if one did.
pub(crate) struct Replicas {
    pub made: Vec<MadeReplica>,
    pub missing: Vec<MissingBid>,
    pub transactions: Vec<Transaction>,
    /// The deposits into the escrows that were made, in order.
    pub topped_up: Vec<ToppedUp>,
    pub failure: Option<MadeFailure>,
    /// A declared replica had not voted when the wait ended.
    pub votes_missing: bool,
}

/// What the steps have made so far: the command answers with it whatever stops them. It starts
/// from what the chain held, place by place.
#[derive(Default)]
pub(crate) struct Progress {
    /// The sequence of the deployment of each place, the primary first.
    dseqs: Vec<Option<u64>>,
    /// What is known of each deployment that may be on the chain.
    states: BTreeMap<u64, DeploymentState>,
    /// The provider of the lease of each deployment.
    leases: BTreeMap<u64, String>,
    /// The lease of each place.
    lease_ids: Vec<Option<LeaseId>>,
    /// The replicas whose deployments were closed, for want of a usable bid.
    missing: Vec<MissingBid>,
    transactions: Vec<Transaction>,
    /// The deposits into the escrows that were made, in order.
    topped_up: Vec<ToppedUp>,
    /// The state of the replica declared at each deployment's lease.
    replica_states: BTreeMap<u64, DeclaredState>,
    /// The place whose lease is the bucket's primary, once it is set.
    primary_at: Option<usize>,
    /// A declared replica had not voted when the wait ended.
    votes_missing: bool,
}

impl Progress {
    /// What the chain held of each place before this call.
    pub fn of(held: &Held) -> Self {
        let mut progress = Self {
            dseqs: held.places.iter().map(|place| place.dseq).collect(),
            lease_ids: held
                .places
                .iter()
                .map(|place| place.lease.clone())
                .collect(),
            primary_at: held.primary_place,
            ..Self::default()
        };
        for place in &held.places {
            let Some(dseq) = place.dseq else { continue };
            progress.states.insert(dseq, DeploymentState::Open);
            if let Some(lease) = &place.lease {
                progress.leases.insert(dseq, lease.provider.clone());
            }
            if let Some(state) = place.replica {
                progress.replica_states.insert(dseq, state.into());
            }
        }

        progress
    }

    /// The sequence of the deployment of `place`, which every step after the deployments has.
    fn dseq_of(&self, place: usize) -> Result<u64, Failure> {
        self.dseqs.get(place).copied().flatten().ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!("no deployment of place {place}"))
        })
    }

    /// Marks the deployments of the places `of` as `state`.
    fn set(&mut self, of: &[usize], state: DeploymentState) {
        for place in of {
            if let Some(Some(dseq)) = self.dseqs.get(*place) {
                self.states.insert(*dseq, state);
            }
        }
    }

    pub fn finish(self, failure: Option<MadeFailure>) -> Replicas {
        let made = self
            .dseqs
            .iter()
            .enumerate()
            .filter_map(|(place, dseq)| {
                let dseq = (*dseq)?;
                Some(MadeReplica {
                    dseq: DecimalString::from(dseq),
                    state: *self.states.get(&dseq)?,
                    provider: self.leases.get(&dseq).cloned(),
                    replica_state: self.replica_states.get(&dseq).copied(),
                    primary: self.primary_at == Some(place),
                })
            })
            .collect();

        Replicas {
            made,
            missing: self.missing,
            transactions: self.transactions,
            topped_up: self.topped_up,
            failure,
            votes_missing: self.votes_missing,
        }
    }
}

/// Why a step did not go through, and whether `x` knows that nothing of it is on the chain.
struct StepFailure {
    refused: Box<Stopped>,
    /// The transaction was broadcast and its outcome is unknown.
    outcome_unknown: bool,
    /// The simulation of the transaction was refused because a deployment of that sequence
    /// exists already: nothing was signed.
    deployment_exists: bool,
}

impl<E: Into<Stopped>> From<E> for StepFailure {
    fn from(error: E) -> Self {
        Self {
            refused: Box::new(error.into()),
            outcome_unknown: false,
            deployment_exists: false,
        }
    }
}

impl Pipeline<'_> {
    /// One `MsgHostingExec` of `inner`.
    async fn send_hosted(&self, step: Step, inner: &[TxMessage]) -> Result<Submitted, StepFailure> {
        self.send(step, self.hosting.exec(inner)).await
    }

    /// One `MsgHostingExec` of the close of a deployment, bound by what the plan assumed for it:
    /// `expected`, which follows the entries of its escrow.
    async fn send_close(
        &self,
        step: Step,
        expected: u64,
        inner: &[TxMessage],
    ) -> Result<Submitted, StepFailure> {
        self.send_bounded(step, expected, self.hosting.exec(inner))
            .await
    }

    /// One transaction of one message, simulated first: gas above what the plan assumed for the
    /// step means the fee it showed does not cover it, and the key signs nothing more.
    async fn send(&self, step: Step, transaction: TxMessage) -> Result<Submitted, StepFailure> {
        self.send_bounded(step, self.estimates.bound(step), transaction)
            .await
    }

    /// [`Self::send`] with the gas `expected` instead of the step's bound.
    async fn send_bounded(
        &self,
        step: Step,
        expected: u64,
        transaction: TxMessage,
    ) -> Result<Submitted, StepFailure> {
        let to_sign =
            match estimate_to_sign(self.reading, self.signers, expected, &transaction).await {
                Ok(estimate) => estimate,
                Err(Unsigned::Refused(error)) => {
                    return Err(StepFailure {
                        deployment_exists: error.refusal().is_some_and(|refusal| {
                            refusal.registered_in(&[DEPLOYMENT_EXISTS]).is_some()
                        }),
                        outcome_unknown: false,
                        refused: Box::new(Failure::from(error).into()),
                    });
                }
                Err(Unsigned::OverExpected { gas, expected }) => {
                    return Err(Stopped::GasOverExpected {
                        step: step.text().to_owned(),
                        address: self.address.to_owned(),
                        gas,
                        expected,
                    }
                    .into());
                }
            };

        self.ports
            .chain
            .submit(self.signers, vec![transaction], &to_sign)
            .await
            .map_err(|error| StepFailure {
                outcome_unknown: matches!(error, ChainError::OutcomeUnknown { .. }),
                deployment_exists: false,
                refused: Box::new(unknown_with_its_hash(error).into()),
            })
    }

    /// The deployments of the places that have none, the bids waited for, the close of the
    /// deployment of each replica that got none, and the lease of each bid taken; then the
    /// declarations, the primary and the votes that are left. The bucket exists, so whatever
    /// stops the steps is not an error: the answer is what was made, and why it stopped.
    pub async fn make<E: OperationError>(&self) -> Replicas
    where
        Refused<E>: From<Stopped>,
    {
        let mut progress = Progress::of(self.held);
        let failure = match self.run(&mut progress).await {
            Ok(()) => None,
            Err(stopped) => Some(MadeFailure::of(Refused::<E>::from(stopped))),
        };

        progress.finish(failure)
    }

    async fn run(&self, progress: &mut Progress) -> Result<(), Stopped> {
        self.top_up(progress).await?;
        self.close_paused(progress).await?;
        self.deploy(progress).await?;
        let (taken, missing) = self.bid(progress).await?;
        self.close_and_lease(progress, taken, missing).await?;
        // The replicas are declared once every one has its lease; with a deployment closed for
        // want of a bid, a repetition of the command makes it a new one first.
        if progress.missing.is_empty() {
            self.declare_and_set_primary(progress).await?;
        }

        Ok(())
    }

    /// The deposits into the escrows of the replicas the chain holds, a `MsgHostingExec` for each
    /// batch (E1): each is simulated first, and the steps stop at the first that fails. A repeat
    /// reads the funds the escrows store, so a batch whose outcome is unknown is not paid twice.
    async fn top_up(&self, progress: &mut Progress) -> Result<(), Stopped> {
        let sender = Sender {
            ports: self.ports,
            reading: self.reading,
            signers: self.signers,
        };
        for batch in self.top_ups {
            let made = |batch: &TopUpBatch| -> Vec<ToppedUp> {
                batch
                    .deposits
                    .iter()
                    .map(|each| ToppedUp {
                        place: each.place.clone(),
                        dseq: each.dseq.clone(),
                        amount: each.top_up.clone(),
                    })
                    .collect()
            };
            match sender
                .send(batch.bound, self.hosting.exec(&batch.messages))
                .await
            {
                Ok(submitted) => {
                    progress.topped_up.extend(made(batch));
                    progress
                        .transactions
                        .push(shown(&submitted, "the top-up of the escrows")?);
                }
                // A block took it with code 0: the deposits are made, and only the node's answer
                // for the transaction is unreadable.
                Err(SentFailure::Unknown {
                    failure,
                    included: true,
                    ..
                }) => {
                    progress.topped_up.extend(made(batch));
                    return Err(failure.into());
                }
                Err(SentFailure::OverExpected { gas, expected }) => {
                    return Err(Stopped::GasOverExpected {
                        step: ManagerStep::DepositEscrows.text().to_owned(),
                        address: self.address.to_owned(),
                        gas,
                        expected,
                    });
                }
                Err(
                    SentFailure::NotSent(failure)
                    | SentFailure::Refused(failure)
                    | SentFailure::Unknown { failure, .. },
                ) => return Err(failure.into()),
            }
        }

        Ok(())
    }

    /// The close of the deployment of each place whose group the provider paused, a
    /// `MsgHostingExec` for each, which returns what its escrow still holds: no bid can come to
    /// the order its lease closed, so the place is deployed again after it.
    async fn close_paused(&self, progress: &mut Progress) -> Result<(), Stopped> {
        let owner = self.hosting.account.as_str();
        for place in &self.to_do.close {
            let dseq = progress.dseq_of(*place)?;
            let close = TxMessage::of(&MsgCloseDeployment {
                id: Some(DeploymentId {
                    owner: owner.to_owned(),
                    dseq,
                }),
            });
            let bound = self.estimates.close_of_paused_bound(*place);
            match self
                .send_close(Step::ClosePausedDeployment, bound, &[close])
                .await
            {
                Ok(submitted) => {
                    progress.states.insert(dseq, DeploymentState::Closed);
                    progress.transactions.push(shown(
                        &submitted,
                        "the close of the paused deployment of a place",
                    )?);
                }
                Err(failure) => {
                    if failure.outcome_unknown {
                        progress.states.insert(dseq, DeploymentState::Unknown);
                    }
                    return Err(*failure.refused);
                }
            }
        }

        Ok(())
    }

    /// The deployment of every place that has none, in one `MsgHostingExec`.
    async fn deploy(&self, progress: &mut Progress) -> Result<(), Stopped> {
        if self.to_do.deploy.is_empty() {
            return Ok(());
        }
        let owner = self.hosting.account.as_str();

        // The deployments' sequence is the latest height and the place. Another deployment of the
        // hosting account may have taken it: two `mb` of one organization that read the same
        // height make the same sequences, and then the chain refuses the whole batch when it is
        // simulated, with nothing signed. This is no retry of a failed call, which the ports do:
        // it is a new choice of sequence after a new block. The wait is the chain port's
        // `wait_for_height_above`, at most the host's block wait, and the batch that follows is
        // another one, of the higher height; when no higher block comes the steps end.
        let mut collisions = 0;
        let mut height = self.reading.status().await?.height;
        loop {
            let mut creations = Vec::new();
            let mut chosen = Vec::new();
            for place in &self.to_do.deploy {
                let dseq = dseq(height, *place)?;
                chosen.push((*place, dseq));
                creations.push(TxMessage::of(&creation(
                    owner,
                    dseq,
                    *place,
                    self.bucket_id,
                    self.quota_bytes,
                    self.max_price,
                    self.deposit,
                )));
            }
            // A place takes the sequence of its new deployment only once the batch may be on the
            // chain: until then it is the deployment it had, the paused one that was closed.
            match self.send_hosted(Step::CreateDeployments, &creations).await {
                Ok(submitted) => {
                    for (place, dseq) in chosen {
                        progress.dseqs[place] = Some(dseq);
                    }
                    progress.set(&self.to_do.deploy, DeploymentState::Open);
                    progress
                        .transactions
                        .push(shown(&submitted, "the creation of the deployments")?);

                    return Ok(());
                }
                Err(failure) if failure.deployment_exists && collisions == 0 => {
                    collisions += 1;
                    // Not a retry of the call that failed but a new choice of sequence: the
                    // port's wait for a higher block gives a height, and the router sends a
                    // different batch. With no higher block the batch would be the same.
                    let latest = self.reading.wait_for_height_above(height).await?;
                    if latest <= height {
                        return Err(Stopped::BlockMissing {
                            height,
                            seconds: self.reading.limits().block_wait.as_secs(),
                        });
                    }
                    height = latest;
                }
                Err(failure) => {
                    if failure.outcome_unknown {
                        for (place, dseq) in chosen {
                            progress.dseqs[place] = Some(dseq);
                        }
                        progress.set(&self.to_do.deploy, DeploymentState::Unknown);
                    }
                    return Err(*failure.refused);
                }
            }
        }
    }

    /// The wait for the bids on the orders of the places that have no lease, and the bid each
    /// takes: `(place, dseq, bid)` for a usable bid, and `(place, dseq, why)` for none.
    #[allow(clippy::type_complexity)]
    async fn bid(
        &self,
        progress: &mut Progress,
    ) -> Result<(Vec<(usize, u64, Bid)>, Vec<(usize, u64, MissingBid)>), Stopped> {
        if self.to_do.bid.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let owner_address = Address::parse(&self.hosting.account).map_err(|problem| {
            NODE_ANSWER_UNREADABLE.failure(format!("the hosting account: {problem}"))
        })?;
        let wanted = &self.wanted;
        let mut asked = Vec::new();
        for place in &self.to_do.bid {
            asked.push((*place, progress.dseq_of(*place)?));
        }
        let dseqs: Vec<u64> = asked.iter().map(|(_, dseq)| *dseq).collect();

        // The providers that were named have each one bid to wait for, and the wait ends once
        // they all have a usable one, or at the limit. The default backup takes the cheapest bid
        // of the whole window, so while there is one the wait lasts the full limit.
        let bid_wait = self.reading.limits().bid_wait;
        let cheapest_wanted = asked
            .iter()
            .any(|(place, _)| matches!(wanted[*place], Wanted::Cheapest { .. }));
        let seen = self
            .reading
            .wait_for_bids(&owner_address, &dseqs, |seen: &BTreeMap<u64, Vec<Bid>>| {
                !cheapest_wanted
                    && asked
                        .iter()
                        .all(|(place, dseq)| !candidates(&seen[dseq], &wanted[*place]).0.is_empty())
            })
            .await?;

        let mut taken = Vec::new();
        let mut without_bid = Vec::new();
        for (place, dseq) in asked {
            let wanted = &wanted[place];
            let (found, skipped) = candidates(&seen[&dseq], wanted);
            let mut chosen = None;
            for bid in found {
                let provider = bid.id.clone().unwrap_or_default().provider;
                // The default backup is a provider of XS3 by its registered attributes (XS-16).
                let fits = match wanted {
                    Wanted::Named(_) => true,
                    Wanted::Cheapest { .. } => match Address::parse(&provider) {
                        Ok(provider) => attributes(self.reading, &provider)
                            .await?
                            .is_some_and(|held| is_xs3(&held)),
                        Err(_) => false,
                    },
                };
                if fits {
                    chosen = Some(bid);
                    break;
                }
            }
            let skipped = match skipped {
                0 => String::new(),
                count => format!(
                    ", and skipped {count} of the bids a declaration would refuse (a reclamation window under 7 days, or a price not in uact)"
                ),
            };
            match (chosen, wanted) {
                (Some(bid), _) => taken.push((place, dseq, bid)),
                (None, Wanted::Named(provider)) => without_bid.push((
                    place,
                    dseq,
                    MissingBid {
                        provider: Some(provider.clone()),
                        reason: format!("the provider placed no usable bid within {} s{skipped}", bid_wait.as_secs()),
                    },
                )),
                (None, Wanted::Cheapest { except }) => without_bid.push((
                    place,
                    dseq,
                    MissingBid {
                        provider: None,
                        reason: format!("no provider of XS3 (capabilities/aura/xs3=true and a persistent volume of class xs3) other than the primary's {except} placed a usable bid within {} s{skipped}", bid_wait.as_secs()),
                    },
                )),
            }
        }

        Ok((taken, without_bid))
    }

    /// A close and a lease each close the other open bids of their order, so each is a
    /// transaction of its own. The closes come first: they return what their escrows hold.
    async fn close_and_lease(
        &self,
        progress: &mut Progress,
        taken: Vec<(usize, u64, Bid)>,
        without_bid: Vec<(usize, u64, MissingBid)>,
    ) -> Result<(), Stopped> {
        let owner = self.hosting.account.as_str();
        for (place, dseq, missing) in without_bid {
            let close = TxMessage::of(&MsgCloseDeployment {
                id: Some(DeploymentId {
                    owner: owner.to_owned(),
                    dseq,
                }),
            });
            let bound = self.estimates.close_without_bid_bound(place);
            match self
                .send_close(Step::CloseDeployment, bound, &[close])
                .await
            {
                Ok(submitted) => {
                    // Listed before the transaction's numbers are shown, which can fail: a close
                    // that shows `closed` is always in `missing_bids`.
                    progress.states.insert(dseq, DeploymentState::Closed);
                    progress.missing.push(missing);
                    progress.transactions.push(shown(
                        &submitted,
                        "the close of the deployment of a replica without a bid",
                    )?);
                }
                Err(failure) => {
                    if failure.outcome_unknown {
                        progress.states.insert(dseq, DeploymentState::Unknown);
                    }
                    return Err(*failure.refused);
                }
            }
        }
        for (place, dseq, bid) in &taken {
            let lease = TxMessage::of(&MsgCreateLease {
                bid_id: bid.id.clone(),
            });
            match self.send_hosted(Step::CreateLease, &[lease]).await {
                Ok(submitted) => {
                    if let Some(id) = &bid.id {
                        progress.leases.insert(*dseq, id.provider.clone());
                        progress.lease_ids[*place] = Some(lease_of(id));
                    }
                    progress
                        .transactions
                        .push(shown(&submitted, "the lease of a replica")?);
                }
                Err(failure) => {
                    if failure.outcome_unknown {
                        progress.states.insert(*dseq, DeploymentState::Unknown);
                    }
                    return Err(*failure.refused);
                }
            }
        }

        Ok(())
    }

    /// The declaration of every replica that is not declared, the primary, and the wait for their
    /// votes, each only when the one before it is done and there is something of it left (X-48).
    /// The primary comes right after the declarations, before the votes, so that the first leader
    /// is the primary; a replica that has not voted when the wait ends is no failure: the answer
    /// says which.
    async fn declare_and_set_primary(&self, progress: &mut Progress) -> Result<(), Stopped> {
        let mut declared = Vec::new();
        for place in &self.to_do.declare {
            if let Some(lease) = &progress.lease_ids[*place] {
                declared.push((progress.dseq_of(*place)?, lease.clone()));
            }
        }
        if !declared.is_empty() {
            let declarations: Vec<TxMessage> = declared
                .iter()
                .map(|(_, lease)| {
                    TxMessage::of(&declaration(
                        &self.hosting.account,
                        self.bucket_id,
                        lease.clone(),
                    ))
                })
                .collect();
            match self.send_hosted(Step::DeclareReplicas, &declarations).await {
                Ok(submitted) => {
                    for (dseq, _) in &declared {
                        progress
                            .replica_states
                            .insert(*dseq, DeclaredState::Learning);
                    }
                    progress
                        .transactions
                        .push(shown(&submitted, "the declaration of the replicas")?);
                }
                Err(failure) => {
                    // A batch whose outcome is unknown may have declared them all.
                    if failure.outcome_unknown {
                        for (dseq, _) in &declared {
                            progress
                                .replica_states
                                .insert(*dseq, DeclaredState::Unknown);
                        }
                    }
                    return Err(*failure.refused);
                }
            }
        }

        if self.to_do.primary {
            self.set_primary(progress).await?;
        }

        let leases: Vec<(u64, LeaseId)> = progress
            .lease_ids
            .iter()
            .enumerate()
            .filter_map(|(place, lease)| Some((progress.dseqs[place]?, lease.clone()?)))
            .collect();
        if !self.to_do.votes {
            return Ok(());
        }
        let wanted: Vec<LeaseId> = leases.iter().map(|(_, lease)| lease.clone()).collect();
        let seen = self.reading.wait_for_votes(self.bucket_id, &wanted).await?;
        for (dseq, lease) in &leases {
            let found = seen
                .iter()
                .find(|replica| replica.lease.as_ref() == Some(lease));
            if let Some(state) = found.and_then(|replica| ReplicaState::of_chain(replica.state)) {
                progress.replica_states.insert(*dseq, state.into());
            }
        }
        if progress
            .replica_states
            .values()
            .any(|state| *state != DeclaredState::Voting)
        {
            progress.votes_missing = true;
        }

        Ok(())
    }

    /// `MsgUpdateBucket` replaces every setting of the bucket, so it carries the ones the chain
    /// holds now, and the primary is the lease of the first place. It has no compare-and-set: a
    /// manager's update that lands between this read and the send is overwritten, which is
    /// accepted (X-48). The keeper takes the primary as a replica LEARNING or VOTING in the mode
    /// SYNC, so it need not wait for the votes.
    async fn set_primary(&self, progress: &mut Progress) -> Result<(), Stopped> {
        let held = bucket(self.reading, self.bucket_id)
            .await
            .map_err(Failure::from)?
            .ok_or_else(|| {
                NODE_ANSWER_UNREADABLE.failure("the chain has no bucket of the identifier it gave")
            })?
            .bucket;
        let signer = self.bucket_update.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the plan names no signer of the update of the primary")
        })?;
        let update = MsgUpdateBucket {
            signer: signer.signer.clone(),
            bucket_id: self.bucket_id,
            retention: held.retention,
            min_copies: held.min_copies,
            append_only_prefixes: held.append_only_prefixes,
            expiry: held.expiry,
            notification_prefixes: held.notification_prefixes,
            primary: progress.lease_ids.first().cloned().flatten(),
        };
        let message = signer.message(TxMessage::of(&update));
        match self.send(Step::UpdateBucket, message).await {
            Ok(submitted) => {
                progress.primary_at = Some(0);
                progress.transactions.push(shown(
                    &submitted,
                    "the setting of the primary of the bucket",
                )?);

                Ok(())
            }
            Err(failure) => {
                // The votes are not read after an update of unknown outcome: what the replicas
                // hold now is not known.
                if failure.outcome_unknown {
                    for place in 0..progress.dseqs.len() {
                        if let (Some(dseq), Some(_)) =
                            (progress.dseqs[place], &progress.lease_ids[place])
                        {
                            progress.replica_states.insert(dseq, DeclaredState::Unknown);
                        }
                    }
                }
                Err(*failure.refused)
            }
        }
    }
}
