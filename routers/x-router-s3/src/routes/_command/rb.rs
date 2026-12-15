use korea_core::neutral::{
    CompletedBy, OperationError, OperationRequest, PlanDigest, Refused, Unfinished, UnfinishedCode,
    operation,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};
use x_ports::chain::xs3::bucket;
use x_ports::chain::{ChainRead, TxMessage};

use crate::bucket::BucketState;
use crate::gas::ManagerStep;
use crate::managed::Reason;
use crate::ports::S3Ports;
use crate::routes::_command::mb::MadeFailure;
use crate::routes::_query::rb::{Planned, planned};
use crate::steps::{Sender, StepFailure, Unsigned, estimate_to_sign};

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3RbRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The acting key is the active key of no identity.
    #[refusal(
        not_found,
        code = "key_without_identity",
        message = "the acting key {key} is the active key of no identity: act with --key as the active key of one"
    )]
    KeyWithoutIdentity { key: String },

    /// The bucket is of another organization than the acting key's.
    #[refusal(
        bad_request,
        code = "bucket_organization_mismatch",
        message = "{reason}"
    )]
    BucketOrganizationMismatch { reason: String },

    /// The bucket belongs to the seller of its organization after a takeover (XS-57).
    #[refusal(
        conflict,
        code = "bucket_stale",
        message = "the bucket {address} belongs to the seller of its organization after a takeover (XS-57), and no message acts on it"
    )]
    BucketStale { address: String },

    /// The identity of the bucket or the acting key's is disabled.
    #[refusal(
        conflict,
        code = "identity_disabled",
        message = "the identity {identity} is disabled or deleted: the chain takes no message of it; nothing was signed"
    )]
    IdentityDisabled { identity: String },

    /// The acting key may not send the message of the bucket's manager: the keeper takes its signer
    /// as the active key of the bucket's identity (XS-41), and inside a `MsgExec` that is the
    /// granter.
    #[refusal(
        forbidden,
        code = "bucket_manager_not_allowed",
        message = "a bucket of the identity {identity} is deleted by a message that its active key {manager} signs, and the acting key {key} {reason}; nothing was signed"
    )]
    BucketManagerNotAllowed {
        identity: String,
        manager: String,
        key: String,
        reason: String,
    },

    /// No grant of `MsgHostingExec` from the organization's active key lets the acting key close
    /// the deployments of the replicas (aura-spec ID-74, ID-80): x refuses it before it deletes the
    /// bucket, so no bucket is left deleted with its deployments open.
    #[refusal(
        forbidden,
        code = "hosting_grant_missing",
        message = "the active key {signer} of the organization must grant the acting key {key} MsgHostingExec for {lacking} (aura-spec ID-80); nothing was signed"
    )]
    HostingGrantMissing {
        signer: String,
        key: String,
        lacking: String,
    },

    /// A grant the command needs ends before the command's longest run.
    #[refusal(
        forbidden,
        code = "grant_expires_too_soon",
        message = "the grant of {grant} expires at {expires}, and the command may run until {until} ({run} s from the chain's last block): renew the grant for a later time; nothing was signed"
    )]
    GrantExpiresTooSoon {
        grant: String,
        expires: String,
        until: String,
        run: u64,
    },

    /// The key whose fees the transactions take cannot pay them.
    #[refusal(
        bad_request,
        code = "signer_funds_insufficient",
        message = "the key {key} pays the fees of the transactions of this command, {needed}, and can spend {balance}: fund it first; nothing was signed"
    )]
    SignerFundsInsufficient {
        key: String,
        needed: String,
        balance: String,
    },

    /// A transaction asks for more gas than a block of the chain takes.
    #[refusal(
        conflict,
        code = "transaction_over_block_gas",
        message = "{transaction} would ask {gas} gas, and a block of the chain takes {limit} (the block's max_gas); nothing was signed"
    )]
    TransactionOverBlockGas {
        transaction: String,
        gas: u64,
        limit: u64,
    },

    /// The simulation of the delete or of a close uses more gas than the plan assumed.
    #[refusal(
        conflict,
        code = "gas_over_expected",
        message = "{step} for the bucket {address} would use {gas} gas, more than the {expected} the plan assumed, so the key signed nothing; a new plan shows the gas now"
    )]
    GasOverExpected {
        step: String,
        address: String,
        gas: u64,
        expected: u64,
    },
}

impl From<Reason> for Refused<Error> {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::KeyWithoutIdentity { key } => Error::KeyWithoutIdentity { key }.into(),
            Reason::OrganizationMismatch { reason } => {
                Error::BucketOrganizationMismatch { reason }.into()
            }
            Reason::Stale { address } => Error::BucketStale { address }.into(),
            Reason::IdentityDisabled { identity } => Error::IdentityDisabled { identity }.into(),
            Reason::NotAllowed {
                identity,
                manager,
                key,
                reason,
            } => Error::BucketManagerNotAllowed {
                identity,
                manager,
                key,
                reason,
            }
            .into(),
            Reason::Failed(failure) => failure.into(),
        }
    }
}

/// The bucket is deleted, or may be, and the deployments of its replicas are, or may be, still
/// open.
const DEPLOYMENTS_STILL_OPEN: UnfinishedCode = UnfinishedCode {
    code: "deployments_still_open",
    description: "The bucket is deleted on the chain, or its deletion has an outcome x could not read, and the close of the deployments of its replicas failed or was not made (the cause is in `failure`): the leases of the deployments in `still_open` run and their deposits stay in escrow, and the deployments in `may_still_be_open` are in a transaction whose outcome is unknown, so they may be closed already. Repeating the command reads the chain again, closes the deployments that are open and deletes nothing that is deleted already; a bucket the delete destroyed has no name any more, so repeat it with `xs3://<bucket_ref>`.",
};

/// A replica's deployment the command closed or left open.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbDeploymentOutcome)]
pub struct Deployment {
    pub dseq: x_core::DecimalString,
    /// The provider of the lease of its replica; `null` for a deployment no replica holds a lease
    /// of.
    pub provider: Option<String>,
}

/// What the deletion and the closes came to.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3RbResponse)]
pub struct Response {
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The ref of the bucket (XS-68): it names a bucket the delete destroyed, whose name is free,
    /// when the command is repeated.
    pub bucket_ref: String,
    /// The bucket's state as the chain holds it after the deletion: `deleted` while the grace
    /// period of its replicas runs, `destroyed` at once for a bucket that had no leader; `null`
    /// when the state is unknown, because the outcome of the delete or the read of the chain's
    /// record failed (`failure` says why), and `x` claims no state it did not read.
    pub state: Option<BucketState>,
    /// The `MsgDeleteBucket` transaction, signed by the active key of the bucket's identity.
    /// `null` when the bucket was deleted already and the command only closed deployments, and
    /// when the delete is on the chain but its answer could not be read (`failure` names its hash).
    pub transaction: Option<Transaction>,
    /// The transactions that closed the deployments of the replicas, a `MsgHostingExec` of at most
    /// 16 deployments each, in order; empty when no deployment was open or the first close failed.
    pub close_transactions: Vec<Transaction>,
    /// The deployments the closes ended.
    pub closed: Vec<Deployment>,
    /// The deployments still open after a close that failed, and those the command did not try
    /// to close because an earlier step failed.
    pub still_open: Vec<Deployment>,
    /// The deployments of a close whose outcome is unknown: the transaction was sent and no
    /// block was seen to take it, so they may be closed already.
    pub may_still_be_open: Vec<Deployment>,
    /// Why the answer is not whole, once the bucket is deleted: the failed close, or a read.
    pub failure: Option<MadeFailure>,
    /// Set while the deployments of the replicas are still open; `null` when the command finished.
    pub unfinished: Option<Unfinished>,
}

/// What a read of the bucket after a delete of an unknown outcome says.
enum Landed {
    /// The bucket is deleted or destroyed: the delete is on the chain.
    Yes,
    /// The bucket is whole: the delete did not land.
    No,
    /// The read failed.
    Unknown(Failure),
}

/// Whether the delete of the bucket `bucket_id` is on the chain: one read. A read that failed
/// transiently is tried again by the network port, so the router writes no retry loop.
async fn landed(reading: &ChainRead, bucket_id: u64) -> Landed {
    match bucket(reading, bucket_id).await {
        Ok(Some(record)) if record.bucket.deleted || record.bucket.destroyed => Landed::Yes,
        Ok(_) => Landed::No,
        Err(error) => Landed::Unknown(Failure::from(error)),
    }
}

/// Deletes a bucket (`MsgDeleteBucket`, signed by the active key of the bucket's identity or
/// through its grant) and then closes the deployment of each of its replicas, at most 16 in a
/// `MsgHostingExec` (ID-74): the plan is the plan query's, and a plan that changed since the
/// person saw it is `plan_changed` before anything is signed. The delete comes first: it and the
/// close reach a replica through the same `leave()`, and the other order would leave the bucket
/// whole when the key cannot delete it. Every refusal comes before the delete, every batch of
/// closes simulated against the state before it included. Once the delete is in a block, or may
/// be, whatever stops the close is an answer, not an error (D1): a delete whose outcome is
/// unknown is read back once, and goes on when the bucket is deleted.
#[operation(
    summary = "Delete a bucket of XS3 and close its replicas",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &S3Ports,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let reading = ports.chain.reading();
    let Planned {
        bucket_id: plan_bucket_id,
        bucket_ref,
        plan,
        delete,
        closing,
    } = planned(context, &reading, &request).await?;
    refuse_a_changed_plan(&plan, request.plan_digest.as_ref())?;

    let signers = [context.required_acting_key()?.label.clone()];
    let sender = Sender {
        ports,
        reading: &reading,
        signers: &signers,
    };
    let listed: Vec<Deployment> = plan
        .deployments
        .iter()
        .map(|deployment| Deployment {
            dseq: deployment.dseq.clone(),
            provider: deployment.provider.clone(),
        })
        .collect();
    let mut failure = None;
    // The deletion first, unless the bucket is deleted already (a repeat completing an `rb` that
    // stopped after it).
    let transaction = match (&delete, &plan.delete_signer) {
        (Some(deletion), Some(signer)) => {
            // The close of every batch is simulated against the state before the delete, which
            // each is valid against: a refusal of one (the delegated key's scope, a close the
            // chain refuses, gas above the plan's) comes before the delete, which cannot be
            // undone, so the bucket is never left deleted with a close that was bound to fail.
            for each in &closing {
                let batch = plan.hosting.exec(&each.messages);
                match estimate_to_sign(&reading, &signers, each.bound, &batch).await {
                    Ok(_) => {}
                    Err(Unsigned::Refused(error)) => return Err(Failure::from(error).into()),
                    Err(Unsigned::OverExpected { gas, expected }) => {
                        return Err(Error::GasOverExpected {
                            step: ManagerStep::CloseDeployments.text().to_owned(),
                            address: plan.address.clone(),
                            gas,
                            expected,
                        }
                        .into());
                    }
                }
            }
            let sent = sender
                .send(
                    deletion.bound,
                    signer.message(TxMessage::of(&deletion.message)),
                )
                .await;
            match sent {
                // The delete is on the chain: a number of its answer over 2^53 is part of the
                // answer, which names the transaction, and the closes go on.
                Ok(submitted) => match submitted.transaction() {
                    Ok(transaction) => Some(transaction),
                    Err(unreadable) => {
                        failure = Some(MadeFailure::of_landed_unreadable(
                            "the deletion of the bucket",
                            &submitted.hash,
                            unreadable,
                        ));
                        None
                    }
                },
                Err(StepFailure::NotSent(failure) | StepFailure::Refused(failure)) => {
                    return Err(failure.into());
                }
                Err(StepFailure::OverExpected { gas, expected }) => {
                    return Err(Error::GasOverExpected {
                        step: ManagerStep::DeleteBucket.text().to_owned(),
                        address: plan.address.clone(),
                        gas,
                        expected,
                    }
                    .into());
                }
                Err(StepFailure::Unknown {
                    failure: unknown,
                    included,
                    ..
                }) => {
                    // The delete may be on the chain, and the closes are the reason to know: a
                    // block that took it with code 0 says so, otherwise one read of the bucket.
                    let read_back = if included {
                        Landed::Yes
                    } else {
                        landed(&reading, plan_bucket_id).await
                    };
                    match read_back {
                        Landed::Yes => {
                            failure = Some(MadeFailure::of_failure(unknown));
                            None
                        }
                        Landed::No => return Err(unknown.into()),
                        // Nothing is open that the delete could have left, or nothing is known of
                        // the bucket: closing the deployments of a bucket that may be whole would
                        // leave it with replicas that have no lease.
                        Landed::Unknown(_) if closing.is_empty() => return Err(unknown.into()),
                        Landed::Unknown(read) => {
                            let found = MadeFailure::of_failure(unknown);

                            return Ok(Response {
                                address: plan.address,
                                bucket_ref,
                                state: None,
                                transaction: None,
                                close_transactions: Vec::new(),
                                closed: Vec::new(),
                                still_open: listed,
                                may_still_be_open: Vec::new(),
                                failure: Some(MadeFailure {
                                    message: format!(
                                        "{}; the read of the bucket that would say whether the \
                                         delete is on the chain failed too: {}",
                                        found.message, read.message
                                    ),
                                    ..found
                                }),
                                unfinished: Some(
                                    DEPLOYMENTS_STILL_OPEN
                                        .unfinished(CompletedBy::RepeatingTheCommand),
                                ),
                            });
                        }
                    }
                }
            }
        }
        _ => None,
    };

    // The bucket is deleted: whatever fails from here on is part of the answer. The batches go one
    // after the other, and the first that fails leaves its deployments and those of the batches
    // after it open; one whose outcome is unknown may be closed already.
    let mut close_transactions = Vec::new();
    let (mut closed_count, mut unknown_count) = (0, 0);
    for batch in &closing {
        let sent = sender
            .send(batch.bound, plan.hosting.exec(&batch.messages))
            .await;
        let failed = match sent {
            Ok(submitted) => {
                closed_count += batch.messages.len();
                match submitted.transaction() {
                    Ok(transaction) => {
                        close_transactions.push(transaction);
                        None
                    }
                    Err(unreadable) => Some(MadeFailure::of_landed_unreadable(
                        "the close of the deployments",
                        &submitted.hash,
                        unreadable,
                    )),
                }
            }
            // A block took it with code 0: the closes ran, and only its answer is unreadable.
            Err(StepFailure::Unknown {
                failure,
                included: true,
                ..
            }) => {
                closed_count += batch.messages.len();
                Some(MadeFailure::of_failure(failure))
            }
            Err(StepFailure::Unknown {
                failure,
                included: false,
                ..
            }) => {
                unknown_count = batch.messages.len();
                Some(MadeFailure::of_failure(failure))
            }
            Err(StepFailure::NotSent(failure) | StepFailure::Refused(failure)) => {
                Some(MadeFailure::of_failure(failure))
            }
            Err(StepFailure::OverExpected { gas, expected }) => Some(MadeFailure {
                code: "gas_over_expected".to_owned(),
                message: format!(
                    "{} for the bucket {} would use {gas} gas, more than the {expected} the plan \
                     assumed, so the key signed nothing more",
                    ManagerStep::CloseDeployments.text(),
                    plan.address
                ),
            }),
        };
        if let Some(found) = failed {
            // The failure of a delete that landed with an answer x lost comes first, and the
            // close's does not hide it: the answer keeps the delete's transaction named.
            failure = Some(match failure.take() {
                Some(delete) => delete.then(found),
                None => found,
            });
            break;
        }
    }
    let mut closed = listed;
    let mut after = closed.split_off(closed_count.min(closed.len()));
    let still_open = after.split_off(unknown_count.min(after.len()));
    let may_still_be_open = after;
    // `state` is null when the bucket cannot be read, and the failure says why: the read's own
    // words follow the failure that came first, which keeps its code.
    let mut unread = |read: Failure| {
        let read = MadeFailure::of_failure(read);
        failure = Some(match failure.take() {
            Some(first) => MadeFailure {
                message: format!(
                    "{}; the read of the bucket for its state failed too: {}",
                    first.message, read.message
                ),
                ..first
            },
            None => read,
        });
    };
    let state = match bucket(&reading, plan_bucket_id).await {
        Ok(Some(record)) => match BucketState::of(&record.bucket) {
            Ok(state) => Some(state),
            Err(read) => {
                unread(read);
                None
            }
        },
        Ok(None) => {
            unread(
                x_ports::chain::failures::NODE_ANSWER_UNREADABLE
                    .failure("the chain has no bucket of the identifier it deleted"),
            );
            None
        }
        Err(error) => {
            unread(Failure::from(error));
            None
        }
    };
    let unfinished = (!still_open.is_empty() || !may_still_be_open.is_empty())
        .then(|| DEPLOYMENTS_STILL_OPEN.unfinished(CompletedBy::RepeatingTheCommand));

    Ok(Response {
        address: plan.address,
        bucket_ref,
        state,
        transaction,
        close_transactions,
        closed,
        still_open,
        may_still_be_open,
        failure,
        unfinished,
    })
}
