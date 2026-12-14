use aura_chain_sdk::aura::xs3::v1::{
    MsgDeleteBucket, Replica as ChainReplica, ReplicaState as ChainReplicaState,
};
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, DecimalString, Failure, SafeInteger};
use x_ports::chain::deployment::active_deployments;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{hosting_account, organization_id};
use x_ports::chain::xs3::{params, replicas};
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::UnixTime;

use crate::bucket::{BucketState, Lease, ReplicaState, coin_of, identity_of, retained_until};
use crate::closing;
use crate::escrow::Entries;
use crate::gas::{MAX_HOSTING_MESSAGES, ManagerStep, Path};
use crate::hosting::{GrantState, Hosting};
use crate::managed;
use crate::manager::Manager;
use crate::replica::deployment_hash;
use crate::steps::{CostRefusal, PlannedStep, check_costs};
use crate::swap::{ACT, AKT};

pub use crate::routes::_command::rb::{Error, Request};

/// What becomes of the reserve of a replica (XS-15, XS-59, XS-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3RbReserveFate)]
#[serde(rename_all = "snake_case")]
pub enum ReserveFate {
    /// The bucket has no leader (`term` 0), so the replica disappears at once and its reserve
    /// returns to the hosting account.
    ReturnsAtOnce,
    /// The bucket has a leader, so the replica keeps its data until the end of the grace period
    /// and then its reserve goes to the provider of its lease and does not come back.
    ToProviderAfterGrace,
}

/// A replica of the bucket and what the deletion does to it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbReplica)]
pub struct PlannedReplica {
    pub lease: Lease,
    pub replica_state: ReplicaState,
    pub reserve: Coin,
    pub reserve_fate: ReserveFate,
    /// When a replica that is RETAINED already deletes its data and its reserve is paid: the end
    /// of its retention, as the chain stores it; `null` for any other replica.
    pub retained_until: Option<String>,
    /// How long after the block of the deletion an active replica that the deletion retains
    /// deletes its data and its reserve is paid: the grace period of the module, in seconds. The
    /// plan does not hold the time of any block, since the one the deletion lands in is not
    /// known; `null` for any other replica.
    pub grace_from_delete_seconds: Option<SafeInteger>,
}

/// An open deployment of the hosting account that carries the bucket's hash (XS-8): the command
/// closes it, and its deposit returns to the hosting account.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbDeployment)]
pub struct OpenDeployment {
    pub dseq: DecimalString,
    /// The provider of the lease of its replica; `null` for a deployment no replica holds a lease
    /// of.
    pub provider: Option<String>,
    /// What the entries of the hosting account in its escrow hold in `uact`, as the chain's last
    /// settlement of it left it (the escrow settles when something touches it, not in every
    /// block, so it moves with that and not with the time of a block): what the close returns
    /// to the hosting account, less what the lease owes its provider until the close.
    pub deposit: Coin,
    /// What the entries of the hosting account in its escrow hold in `uakt` (the owner may deposit
    /// in either denomination the deployment params name): the close returns it to the hosting
    /// account whole, since only `uact` pays a lease.
    pub deposit_akt: Coin,
    /// How many entries the close pays back to someone else than the hosting account: the other
    /// depositors' and the grants' (each goes to its depositor, and the plan reads no amount of
    /// them), and any entry of the hosting account in a denomination other than `uact` and `uakt`,
    /// which no chain takes from an owner today.
    pub entries_of_others: SafeInteger,
}

/// When something returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3RbReturnsAt)]
#[serde(rename_all = "snake_case")]
pub enum ReturnsAt {
    /// In the block of the deletion.
    AtOnce,
    /// When the grace period ends and the last replica has left (`grace_from_delete_seconds`,
    /// `retained_until`).
    AfterGrace,
    /// It returned already: the bucket is destroyed, and the delete that destroyed it paid the
    /// deposit back and freed the name.
    AlreadyReturned,
}

/// The money of the command, in `uact` and in `uakt`, the denomination of the bucket's deposit.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbMoney)]
pub struct Money {
    /// The deposits of the open deployments in `uact` that return to the hosting account when they
    /// close.
    pub deployment_deposits_back: Coin,
    /// The deposits of the open deployments in `uakt` that return to the hosting account when they
    /// close.
    pub deployment_deposits_akt_back: Coin,
    /// The reserves that return to the hosting account at once.
    pub reserves_back: Coin,
    /// The reserves that go to the providers after the grace period and do not come back
    /// (XS-59, XS-7).
    pub reserves_to_providers: Coin,
    /// The deposit of the bucket, which returns to the hosting account; 0 for a bucket that is
    /// destroyed, whose deposit returned already.
    pub bucket_deposit: Coin,
    pub bucket_deposit_returns: ReturnsAt,
}

/// What deleting the bucket and closing its replicas does and costs. Nothing in it depends on the
/// time of a block, so the plan does not change while the person reads it: the grace period of an
/// active replica is a duration counted from the block of the delete, and the end of the retention
/// of a replica that is RETAINED already is the time the chain stored.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbPlan)]
pub struct Response {
    /// Deleting a bucket cannot be undone and moves money, so it asks the person first.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    pub identity: String,
    /// The bucket's number on the chain.
    pub bucket_id: DecimalString,
    pub state: BucketState,
    /// The state the bucket has after the deletion: `destroyed` for a bucket that had no leader or
    /// no replica, `deleted` otherwise.
    pub state_after: BucketState,
    /// The term of the leader; 0 until the bucket had one.
    pub term: DecimalString,
    /// Who signs the `MsgDeleteBucket`, and how it is sent (XS-41).
    /// `null` when nothing is left to delete: the bucket is deleted or destroyed already and the
    /// command only closes the deployments that are still open.
    pub delete_signer: Option<Manager>,
    /// The hosting account that gets the returns, and the grant that opens it to the acting key
    /// for the close of the deployments.
    pub hosting: Hosting,
    pub replicas: Vec<PlannedReplica>,
    /// The open deployments of the replicas, which the command closes.
    pub deployments: Vec<OpenDeployment>,
    pub money: Money,
    /// When the name of the bucket is free again (XS-5): at once for a bucket without a leader,
    /// and already for a bucket that is destroyed.
    pub name_returns: ReturnsAt,
    /// How long after the block of the deletion the grace period of the active replicas that the
    /// deletion retains ends (`PlannedReplica::grace_from_delete_seconds`); `null` when none is.
    pub grace_from_delete_seconds: Option<SafeInteger>,
    /// The latest end of the retention of the replicas that are RETAINED already; `null` when
    /// none is.
    pub retained_until: Option<String>,
    /// The transactions in order: the deletion and the close of the deployments.
    pub transactions: Vec<PlannedStep>,
}

/// The close of a batch of the deployments of the replicas, in one `MsgHostingExec` of at most
/// [`MAX_HOSTING_MESSAGES`] messages. `bound` is the gas a simulation of it must not exceed.
pub(crate) struct Closing {
    pub messages: Vec<TxMessage>,
    pub bound: u64,
}

/// The deletion. `bound` is the gas a simulation of it must not exceed.
pub(crate) struct Deletion {
    pub message: MsgDeleteBucket,
    pub bound: u64,
}

pub(crate) struct Planned {
    pub bucket_id: u64,
    /// The ref of the bucket (XS-68), which names it once its name is free.
    pub bucket_ref: String,
    pub plan: Response,
    /// The deletion, with its estimate and bound; `None` for a bucket deleted already.
    pub delete: Option<Deletion>,
    /// The batches of closes in order, none when no deployment is open.
    pub closing: Vec<Closing>,
}

/// The whole units of a `DecCoin` the chain writes as its atoms (18 places).
fn whole_units(atoms: &str) -> Result<u128, Failure> {
    let atoms = atoms
        .parse::<u128>()
        .map_err(|_| NODE_ANSWER_UNREADABLE.failure(format!("{atoms:?} is no amount of a coin")))?;

    Ok(atoms / 1_000_000_000_000_000_000)
}

fn coin_in(denom: &str, amount: u128) -> Result<Coin, Failure> {
    coin_of(Some(aura_chain_sdk::cosmos::base::v1beta1::Coin {
        denom: denom.to_owned(),
        amount: amount.to_string(),
    }))
}

/// `held` and the whole units of `atoms`, checked.
fn plus_units(held: u128, atoms: &str) -> Result<u128, Failure> {
    held.checked_add(whole_units(atoms)?)
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("deposits that add to more than a u128"))
}

fn plus_seconds(time: UnixTime, seconds: i64) -> UnixTime {
    UnixTime {
        seconds: time.seconds.saturating_add(seconds),
        nanoseconds: time.nanoseconds,
    }
}

fn later(held: Option<UnixTime>, time: UnixTime) -> UnixTime {
    held.filter(|held| (held.seconds, held.nanoseconds) >= (time.seconds, time.nanoseconds))
        .unwrap_or(time)
}

/// Whether a replica is LEARNING or VOTING: the chain's `leave` acts on those, and the bucket's
/// limit of `n` counts them.
fn is_active(replica: &ChainReplica) -> bool {
    replica.state == ChainReplicaState::Learning as i32
        || replica.state == ChainReplicaState::Voting as i32
}

/// The plan of `s3 rb`: the bucket, its replicas and the open deployments that carry its hash as
/// the chain holds them, what the deletion does to each by the keeper's own rules
/// (`DeleteBucket`, `leave`, `bucketHasData`, `destroyBucket`), and who signs. A bucket that is
/// deleted or destroyed already has no deletion left: the plan is the closes of the deployments
/// that are still open, which completes an `rb` that was interrupted after the deletion.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let identified = managed::identify(context, chain, &request.bucket).await?;
    let held = &identified.record.bucket;
    let deleting = !held.deleted && !held.destroyed;
    let delete_signer = if deleting {
        Some(managed::signer_for(context, chain, &identified, MsgDeleteBucket::type_url()).await?)
    } else {
        None
    };
    let key = context.required_acting_key()?;
    let on_chain: Vec<ChainReplica> = replicas(chain, held.id).await.map_err(Failure::from)?;
    let chain_params = params(chain).await.map_err(Failure::from)?;
    let grace_seconds = SafeInteger::try_from(
        chain_params
            .grace_period
            .as_ref()
            .map_or(0, |period| u64::try_from(period.seconds).unwrap_or(0)),
    )?;
    let now = chain.last_block_time().await?;

    // `bucketHasData`: a bucket that had a leader and has a replica keeps its data through the
    // grace period; any other is destroyed by the deletion itself (`destroyBucket`).
    let has_data = held.term > 0 && !on_chain.is_empty();
    let mut planned_replicas = Vec::new();
    let (mut back, mut to_providers) = (0_u128, 0_u128);
    let mut retained_latest: Option<UnixTime> = None;
    let mut retained_by_the_delete = false;
    for replica in &on_chain {
        let lease = Lease::of_chain(replica.lease.as_ref()).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a replica without a lease")
        })?;
        let state = ReplicaState::of_chain(replica.state).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the replica state {}, which XS3 has not",
                replica.state
            ))
        })?;
        let reserve = coin_of(replica.reserve.clone())?;
        let reserve_amount = reserve
            .amount
            .as_str()
            .parse::<u128>()
            .map_err(|_| NODE_ANSWER_UNREADABLE.failure("a reserve that is no whole amount"))?;
        let active = is_active(replica);
        // `leave`: an active replica of a bucket without a leader disappears and its reserve
        // returns; of one with a leader it is retained for the grace period from the block of the
        // delete, as one that is retained already is until the time the chain stored.
        let (fate, retained_text, from_delete) = if active && held.term == 0 {
            (ReserveFate::ReturnsAtOnce, None, None)
        } else if active {
            retained_by_the_delete = true;
            (ReserveFate::ToProviderAfterGrace, None, Some(grace_seconds))
        } else {
            let until = retained_until(replica)?;
            if let Some(until) = until {
                retained_latest = Some(later(retained_latest, until));
            }
            (
                ReserveFate::ToProviderAfterGrace,
                until.map(|until| until.to_string()),
                None,
            )
        };
        match fate {
            ReserveFate::ReturnsAtOnce => back += reserve_amount,
            ReserveFate::ToProviderAfterGrace => to_providers += reserve_amount,
        }
        planned_replicas.push(PlannedReplica {
            lease,
            replica_state: state,
            reserve,
            reserve_fate: fate,
            retained_until: retained_text,
            grace_from_delete_seconds: from_delete,
        });
    }
    let grace_from_delete_seconds = retained_by_the_delete.then_some(grace_seconds);

    // The deployments to close: the open ones of the hosting account that carry the bucket's hash
    // (XS-8), whether or not a replica was declared at their lease, and whether or not the bucket
    // has its replicas still.
    let organization = match organization_id(&identified.acting) {
        id if id == identified.acting.id => identified.acting.clone(),
        id => identity_of(chain, id).await?,
    };
    let hosting_address = hosting_account(organization.id);
    let hash = deployment_hash(held.id);
    let mut deployments = Vec::new();
    let mut closes: Vec<(TxMessage, Entries)> = Vec::new();
    let (mut deposits, mut deposits_akt) = (0_u128, 0_u128);
    let mut others_total = 0_u64;
    for entry in active_deployments(chain, &hosting_address)
        .await
        .map_err(Failure::from)?
    {
        let Some(deployment) = &entry.deployment else {
            continue;
        };
        if deployment.hash.as_ref() != hash.as_slice() {
            continue;
        }
        let id = deployment.id.clone().unwrap_or_default();
        let account = entry
            .escrow_account
            .as_ref()
            .and_then(|account| account.state.as_ref())
            .ok_or_else(|| {
                NODE_ANSWER_UNREADABLE.failure("the chain answered no escrow of an open deployment")
            })?;
        let entries = Entries::of(account);
        // What the hosting account paid returns to it, in each denomination it paid in; each other
        // entry returns to its depositor, and its amount is never read.
        let hosting_text = hosting_address.to_string();
        let (mut deposit, mut deposit_akt) = (0_u128, 0_u128);
        let mut entries_of_others = 0_u32;
        for depositor in &account.deposits {
            match depositor.balance.as_ref() {
                Some(balance) if depositor.owner == hosting_text && balance.denom == ACT => {
                    deposit = plus_units(deposit, &balance.amount)?;
                }
                Some(balance) if depositor.owner == hosting_text && balance.denom == AKT => {
                    deposit_akt = plus_units(deposit_akt, &balance.amount)?;
                }
                _ => entries_of_others = entries_of_others.saturating_add(1),
            }
        }
        others_total += u64::from(entries_of_others);
        deposits = deposits.checked_add(deposit).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("deposits that add to more than a u128")
        })?;
        deposits_akt = deposits_akt.checked_add(deposit_akt).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("deposits that add to more than a u128")
        })?;
        let provider = planned_replicas
            .iter()
            .find(|replica| {
                replica.lease.owner == id.owner
                    && replica.lease.dseq.as_str() == id.dseq.to_string()
            })
            .map(|replica| replica.lease.provider.clone());
        closes.push((closing::message(&id.owner, id.dseq), entries));
        deployments.push(OpenDeployment {
            dseq: DecimalString::from(id.dseq),
            provider,
            deposit: coin_in(ACT, deposit)?,
            deposit_akt: coin_in(AKT, deposit_akt)?,
            entries_of_others: SafeInteger::from(entries_of_others),
        });
    }

    let hosting = Hosting::read(
        chain,
        &organization,
        &key.address(),
        key.delegated.is_some(),
        closing::inner_types(),
    )
    .await?;
    if hosting.grant == GrantState::Missing && !closes.is_empty() {
        return Err(Error::HostingGrantMissing {
            signer: hosting.signer.clone(),
            key: key.address().to_string(),
            lacking: hosting.lacking.join(", "),
        }
        .into());
    }

    // The gas of every step is the plan's assumption, from the chain's limits. The deletion's
    // follows the replicas that leave, the LEARNING and VOTING ones, which are the chain's `n`;
    // the RETAINED ones leave nothing.
    let leaving = u64::try_from(on_chain.iter().filter(|replica| is_active(replica)).count())
        .unwrap_or(u64::MAX);
    let delete_step = match &delete_signer {
        Some(signer) => {
            let bound = ManagerStep::DeleteBucket.expected_gas(signer.path(), leaving);

            Some((bound, chain.estimate_of_gas_wanted(bound)?))
        }
        None => None,
    };
    // The deployments are closed in batches of at most `MaxHostingMsgs`, each its own transaction.
    // A batch holds at most `MaxHostingMsgs` closes and, when the block has a gas limit, no more
    // than the limit takes by the entries of its escrows: an escrow a stranger dusted may need a
    // transaction of its own (a lone escrow over the limit is refused by the check below).
    let block_limit = chain.block_max_gas().await?;
    let path = hosting.path();
    let mut closing_steps = Vec::new();
    let mut batch: Vec<(TxMessage, Entries)> = Vec::new();
    let mut pending = closes.iter().peekable();
    while let Some(each) = pending.next() {
        batch.push(each.clone());
        let fits_next = pending.peek().is_some_and(|next| {
            let mut with = batch
                .iter()
                .map(|(_, entries)| *entries)
                .collect::<Vec<_>>();
            with.push(next.1);
            // A step asks for its bound (G2), so the bound is what the block must take.
            let wanted = ManagerStep::CloseDeployments.expected_gas_over(path, &with);

            batch.len() < MAX_HOSTING_MESSAGES && block_limit.is_none_or(|limit| wanted <= limit)
        });
        if !fits_next {
            let entries: Vec<Entries> = batch.iter().map(|(_, entries)| *entries).collect();
            let bound = ManagerStep::CloseDeployments.expected_gas_over(path, &entries);
            let messages: Vec<TxMessage> = batch.drain(..).map(|(message, _)| message).collect();

            closing_steps.push((bound, chain.estimate_of_gas_wanted(bound)?, messages));
        }
    }
    let mut costed: Vec<(ManagerStep, &Estimate)> = Vec::new();
    if let Some((_, estimate)) = &delete_step {
        costed.push((ManagerStep::DeleteBucket, estimate));
    }
    for (_, estimate, _) in &closing_steps {
        costed.push((ManagerStep::CloseDeployments, estimate));
    }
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
    // The grants the command goes through must outlast it: a transaction and its block each.
    let run = chain.limits().block_wait * u32::try_from(costed.len()).unwrap_or(u32::MAX);
    let until = plus_seconds(now, i64::try_from(run.as_secs()).unwrap_or(i64::MAX));
    let grants = [
        (
            delete_signer
                .as_ref()
                .is_some_and(|signer| signer.path() == Path::Exec),
            MsgDeleteBucket::type_url(),
            delete_signer
                .as_ref()
                .map(|signer| signer.signer.clone())
                .unwrap_or_default(),
            delete_signer.as_ref().and_then(Manager::grant_expires),
        ),
        (
            !closes.is_empty() && hosting.grant == GrantState::Present,
            x_ports::chain::grants::hosting_exec_type_url(),
            hosting.signer.clone(),
            hosting.grant_expires(),
        ),
    ];
    for (needed, url, granter, expires) in grants {
        if let Some(expires) = expires.filter(|_| needed)
            && expires <= until
        {
            return Err(Error::GrantExpiresTooSoon {
                grant: format!("{url} from {granter} to {}", key.address()),
                expires: expires.to_string(),
                until: until.to_string(),
                run: run.as_secs(),
            }
            .into());
        }
    }

    // A destroyed bucket's deposit and name returned in the delete that destroyed it, so a
    // repeat that only closes what is left open shows neither as coming back again.
    let bucket_deposit = if held.destroyed {
        let paid = coin_of(held.deposit.clone())?;

        Coin {
            denom: paid.denom,
            amount: DecimalString::from(0_u64),
        }
    } else {
        coin_of(held.deposit.clone())?
    };
    let state_now = BucketState::of(held)?;
    let state_after = match (deleting, has_data) {
        (false, _) => state_now,
        (true, true) => BucketState::Deleted,
        (true, false) => BucketState::Destroyed,
    };
    let returns = if held.destroyed {
        ReturnsAt::AlreadyReturned
    } else if deleting && !has_data {
        ReturnsAt::AtOnce
    } else {
        ReturnsAt::AfterGrace
    };
    let retained_until_latest = retained_latest.map(|until| until.to_string());
    let after_grace = match (&grace_from_delete_seconds, &retained_until_latest) {
        (Some(seconds), Some(until)) => format!(
            ", {seconds} s after the block of the deletion for the replicas it retains and at \
             the earliest {until} for those retained already"
        ),
        (Some(seconds), None) => format!(", {seconds} s after the block of the deletion"),
        (None, Some(until)) => format!(", at the earliest {until}"),
        (None, None) => String::new(),
    };

    let signer_text = format!(
        "the acting key `{}` ({}) signs it through the call's signer",
        key.label,
        key.address()
    );
    let mut steps = Vec::new();
    if let (Some(signer), Some((_, estimate))) = (&delete_signer, &delete_step) {
        steps.push(format!(
            "delete the bucket {} of the identity {} with MsgDeleteBucket, a plain transaction, not \
             of the hosting account (XS-41): its signer is the active key {} of the identity, {}; \
             {signer_text}, asking at most {} gas (the step's bound, the chain's measurement times 1.5: the \
             command simulates the transaction right before it signs, and signs the gas of that \
             simulation times the network's adjustment, not more than the bound) for a fee of \
             at most {} {}",
            identified.address,
            identified.identity.name,
            signer.signer,
            signer.describe(),
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom,
        ));
    } else {
        steps.push(format!(
            "the bucket {} is {} already, so nothing is deleted: the command only closes the \
             deployments of its replicas that are still open",
            identified.address,
            if held.destroyed {
                "destroyed"
            } else {
                "deleted"
            },
        ));
    }
    if closing_steps.is_empty() {
        steps
            .push("no deployment of the bucket's replicas is open, so no close is sent".to_owned());
    }
    let batches = closing_steps.len();
    for (index, (_, estimate, batch)) in closing_steps.iter().enumerate() {
        steps.push(format!(
            "then close {} of the {} open deployments that carry the bucket's hash (XS-8) with {}, \
             all in one MsgHostingExec of the hosting account {} (ID-74), batch {} of {batches} (a \
             MsgHostingExec carries {MAX_HOSTING_MESSAGES} messages at most); {signer_text}, asking \
             at most {} gas (the step's bound, the chain's measurement times 1.5 plus what each \
             entry of the escrows beyond the measured ones adds, capped as above: simulated right \
             before the command signs it) for a fee of at most {} {}: the deployments' deposits \
             of the hosting account, {deposits} {ACT} at most and {deposits_akt} {AKT} in all, \
             return to the hosting account, and the {others} entries of other depositors in the \
             escrows return to their depositors",
            batch.len(),
            closes.len(),
            closing::WHAT_IT_DOES,
            hosting.account,
            index + 1,
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom,
            others = others_total,
        ));
    }
    if deleting && held.term == 0 {
        steps.push(format!(
            "the bucket has no leader (term 0), so its replicas disappear at once with their \
             reserves, {back} {ACT}, paid back to the hosting account, and the bucket is destroyed \
             in the same block: its deposit comes back and its name is free at once (XS-5, XS-7)"
        ));
    } else if deleting && has_data {
        steps.push(format!(
            "the bucket has a leader (term {}), so each replica keeps the data until the grace \
             period ends, and then its reserve goes to the provider of its lease and does not \
             come back: {to_providers} {ACT} in all (XS-59, XS-7); the bucket's deposit and its \
             name return only after the grace period, when the last replica has left{after_grace} \
             (XS-5)",
            held.term,
        ));
    } else if deleting {
        steps.push(
            "the bucket has no replica, so it is destroyed by the deletion itself: its deposit \
             comes back and its name is free at once (XS-5)"
                .to_owned(),
        );
    } else if !held.destroyed {
        steps.push(format!(
            "the replicas still in the grace keep their data, and their reserves, {to_providers} \
             {ACT}, go to their providers at the end of it and do not come back; the bucket's \
             deposit and its name return after it{after_grace} (XS-59, XS-5)"
        ));
    } else {
        steps.push(
            "the bucket's deposit and its name returned already, when the delete destroyed it, so \
             nothing of the bucket comes back again; what is left to return is the deployments' \
             deposits"
                .to_owned(),
        );
    }
    let mut transactions = Vec::new();
    if let Some((_, estimate)) = &delete_step {
        transactions.push(PlannedStep::of(ManagerStep::DeleteBucket, estimate)?);
    }
    for (_, estimate, _) in &closing_steps {
        transactions.push(PlannedStep::of(ManagerStep::CloseDeployments, estimate)?);
    }

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: identified.address.clone(),
        identity: identified.identity.name.clone(),
        bucket_id: DecimalString::from(held.id),
        state: state_now,
        state_after,
        term: DecimalString::from(held.term),
        delete_signer,
        hosting,
        replicas: planned_replicas,
        deployments,
        money: Money {
            deployment_deposits_back: coin_in(ACT, deposits)?,
            deployment_deposits_akt_back: coin_in(AKT, deposits_akt)?,
            reserves_back: coin_in(ACT, back)?,
            reserves_to_providers: coin_in(ACT, to_providers)?,
            bucket_deposit,
            bucket_deposit_returns: returns,
        },
        name_returns: returns,
        grace_from_delete_seconds,
        retained_until: retained_until_latest,
        transactions,
    };
    let delete = delete_step.map(|(bound, _)| Deletion {
        message: MsgDeleteBucket {
            signer: plan
                .delete_signer
                .as_ref()
                .map(|signer| signer.signer.clone())
                .unwrap_or_default(),
            bucket_id: held.id,
        },
        bound,
    });
    let closing = closing_steps
        .into_iter()
        .map(|(bound, _, messages)| Closing { messages, bound })
        .collect();

    Ok(Planned {
        bucket_id: held.id,
        bucket_ref: held.r#ref.clone(),
        plan,
        delete,
        closing,
    })
}

/// The plan of `s3 rb`: what the command would do and what returns, from the chain's reads; the
/// person confirms it, and the command refuses a plan that changed (`plan_changed`).
#[operation(
    summary = "Plan the deletion of a bucket of XS3",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &crate::ports::S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
