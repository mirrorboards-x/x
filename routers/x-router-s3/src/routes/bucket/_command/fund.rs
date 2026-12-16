use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Coin, DecimalString, Transaction};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

use crate::gas::ManagerStep;
use crate::managed::Reason;
use crate::ports::S3Ports;
use crate::routes::_command::mb::MadeFailure;
use crate::routes::bucket::_query::fund::{Planned, planned};
use crate::steps::{Sender, StepFailure};
use crate::swapping::{Failed, Stop, SwapDone, Swapping, wait_for_pending_swaps};

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketFundRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
    /// How long the deposits pay the replicas' leases: whole days or hours, `30d` or `12h`, at the
    /// price of each lease and 6 s a block (the owner's decision E1). It is money, so it has no
    /// default, and no longest period: the plan shows the amount and asks for consent.
    #[serde(rename = "for")]
    pub period: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// A period flag is no whole number of days or hours, or its amount does not fit: `--prepay`
    /// of `mb` and `--for` of `bucket fund` are refused with this one code, and the message names
    /// the flag.
    #[refusal(bad_request, code = "period_invalid", message = "{flag}: {reason}")]
    PeriodInvalid { flag: String, reason: String },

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

    /// The bucket is a tombstone.
    #[refusal(
        conflict,
        code = "bucket_destroyed",
        message = "the bucket {address} is destroyed: only its name is left in the chain's history"
    )]
    BucketDestroyed { address: String },

    /// The bucket is deleted: its replicas keep their data through the grace period while the
    /// deployments they sit at close or are closed (`x s3 rb`), so no escrow is left to fund.
    #[refusal(
        conflict,
        code = "bucket_deleted",
        message = "the bucket {address} is deleted and its replicas are closing: there is nothing to fund; nothing was signed"
    )]
    BucketDeleted { address: String },

    /// The identity of the bucket or the acting key's is disabled.
    #[refusal(
        conflict,
        code = "identity_disabled",
        message = "the identity {identity} is disabled or deleted: the chain takes no message of it; nothing was signed"
    )]
    IdentityDisabled { identity: String },

    /// The escrow of a replica's deployment is stored by the chain as overdrawn or closed: a
    /// deposit into an overdrawn one pays its debt and closes it (`AccountDeposit`, `x/escrow`),
    /// and a closed one takes none, so it cannot be saved.
    #[refusal(
        conflict,
        code = "replica_escrow_unusable",
        message = "the escrow of the deployment {dseq} of the place {place} of the bucket {address} is stored by the chain as {state}: a deposit would pay its debt and close it, or be refused, and cannot save it; replace the replica with `x s3 bucket replace`; nothing was signed"
    )]
    ReplicaEscrowUnusable {
        address: String,
        place: String,
        dseq: String,
        state: String,
    },

    /// No grant of `MsgHostingExec` from the organization's active key lets the acting key send
    /// the deposits (aura-spec ID-74, ID-80).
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

    /// A swap is needed and the signer is not the organization's active key signing directly
    /// (BU-30).
    #[refusal(
        forbidden,
        code = "swap_needs_active_key",
        message = "the hosting account of {organization} lacks {shortfall} ACT, which only a swap of AKT gives, and the chain reverts a swap through a grant or a delegated key (BU-30): the active key {active_key}, not {key}, swaps, directly. `x account swap <amount>` is the command that tops up the account's ACT with it (decided, not built yet); nothing was signed"
    )]
    SwapNeedsActiveKey {
        key: String,
        active_key: String,
        organization: String,
        shortfall: String,
    },

    /// The hosting account lacks the AKT the swap may burn.
    #[refusal(
        bad_request,
        code = "hosting_account_funds_insufficient",
        message = "the hosting account {hosting_account} of the organization {organization} can spend {balance}, and {needed} is needed ({purpose}): the account must be funded first, as the signer's own balance does not pay it; nothing was signed"
    )]
    HostingAccountFundsInsufficient {
        organization: String,
        hosting_account: String,
        needed: String,
        purpose: String,
        balance: String,
    },

    /// The oracle's price of AKT cannot be used, so the swap cannot be sized.
    #[refusal(conflict, code = "swap_price_unavailable", message = "{reason}")]
    SwapPriceUnavailable { reason: String },

    /// The oracle's price fell below what the plan binds.
    #[refusal(
        conflict,
        code = "swap_price_moved",
        message = "the oracle's price of AKT moved: the swap would burn {burn} uakt, more than the {ceiling} uakt the plan allows; nothing was signed, show the plan again"
    )]
    SwapPriceMoved { burn: String, ceiling: String },

    /// The chain cancelled the swap and gave the coins back: nothing else was done.
    #[refusal(
        conflict,
        code = "swap_cancelled",
        message = "the chain cancelled the swap of {amount} for ACT: {reason}; the coins went back to the hosting account, and no deposit was made"
    )]
    SwapCancelled { amount: String, reason: String },

    /// The swap settled and the account still holds less ACT than the deposits take.
    #[refusal(
        conflict,
        code = "swap_fell_short",
        message = "the swap settled and the hosting account holds {held} ACT, short of the {needed} the deposits take (the price fell before the epoch block); no deposit was made and the ACT stays on the account: a new `x s3 bucket fund` swaps the rest"
    )]
    SwapFellShort { held: String, needed: String },

    /// The simulation of the swap uses more gas than its bound.
    #[refusal(
        conflict,
        code = "swap_gas_over_expected",
        message = "the swap of AKT for ACT would use {gas} gas, more than the {expected} the plan assumed, so the key signed nothing; a new plan shows the gas now"
    )]
    SwapGasOverExpected { gas: u64, expected: u64 },

    /// The key whose fee the transactions take cannot pay them.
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

    /// The simulation of a deposit uses more gas than the plan assumed.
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
            // The deposits need no manager of the bucket: nobody asks for one.
            Reason::NotAllowed { .. } => NODE_ANSWER_UNREADABLE
                .failure("a manager was asked of a command that needs none")
                .into(),
            Reason::Failed(failure) => failure.into(),
        }
    }
}

/// The refusal a swap that did not go through is.
pub(crate) fn swap_refusal(failed: Failed) -> Refused<Error> {
    match failed {
        Failed::PriceMoved { burn, ceiling } => Error::SwapPriceMoved {
            burn: burn.to_string(),
            ceiling: ceiling.to_string(),
        }
        .into(),
        Failed::Cancelled { amount, reason } => Error::SwapCancelled { amount, reason }.into(),
        Failed::FellShort { held, needed } => Error::SwapFellShort {
            held: held.to_string(),
            needed: needed.to_string(),
        }
        .into(),
        Failed::GasOverExpected { gas, expected } => {
            Error::SwapGasOverExpected { gas, expected }.into()
        }
        Failed::Unavailable { reason } => Error::SwapPriceUnavailable { reason }.into(),
        Failed::Other(failure) => failure.into(),
    }
}

/// What a deposit of the command put into the escrow of a replica.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketFundDeposit)]
pub struct Deposit {
    pub place: String,
    pub dseq: DecimalString,
    pub amount: Coin,
}

/// A batch of deposits whose transaction was sent and whose outcome is not known: a block may
/// have taken it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketFundUnknown)]
pub struct Unknown {
    /// The hash of the transaction that may be on the chain, to look it up.
    pub transaction: String,
    /// The deposits it carries.
    pub deposits: Vec<Deposit>,
}

/// What the command made.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketFundResponse)]
pub struct Response {
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The swap of AKT for ACT that came first; `null` when the hosting account held the ACT.
    pub swap: Option<SwapDone>,
    /// The deposits the transactions made, in order.
    pub funded: Vec<Deposit>,
    /// The deposits of a transaction that was sent and whose outcome is unknown, with its hash:
    /// they may be on the chain, so repeating the command may pay them twice. Look the
    /// transaction up first (`x s3 bucket show` gives each escrow's balance).
    pub outcome_unknown: Vec<Unknown>,
    /// The deposits no transaction was sent for, because one failed before them or with them:
    /// nothing of them is on the chain. Repeating the command would deposit into every escrow
    /// again, funded ones too, so it is no way to finish them.
    pub not_funded: Vec<Deposit>,
    /// The transactions that made the deposits, a `MsgHostingExec` of at most 16 each.
    pub transactions: Vec<Transaction>,
    /// Why the answer is not whole, once something is on the chain.
    pub failure: Option<MadeFailure>,
}

/// Deposits into the escrow of each replica's deployment the price of its lease times the blocks
/// of `--for` (`MsgAccountDeposit` inside `MsgHostingExec`, ID-74, at most 16 in each), after
/// the swap of AKT for ACT when the hosting account lacks the ACT, sent by the active key of the
/// organization directly (BU-30). The plan is the plan query's, and a plan that changed since the
/// person saw it is `plan_changed` before anything is signed. A replica with no lease is skipped,
/// and an escrow the chain stored as overdrawn or closed is refused. Once something is on the
/// chain, whatever stops the rest is an answer that lists what was deposited, what may have been
/// (a transaction whose outcome is unknown, with its hash) and what was not sent (D1).
#[operation(
    summary = "Fund the escrow of the replicas of a bucket of XS3",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &S3Ports,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let reading = ports.chain.reading();
    let Planned {
        plan,
        swap,
        pending,
        batches,
    } = planned(context, &reading, &request).await?;
    refuse_a_changed_plan(&plan, request.plan_digest.as_ref())?;
    if plan.hosting.grant == crate::hosting::GrantState::Missing && !batches.is_empty() {
        return Err(Error::HostingGrantMissing {
            signer: plan.hosting.signer.clone(),
            key: context.required_acting_key()?.address().to_string(),
            lacking: plan.hosting.lacking.join(", "),
        }
        .into());
    }

    let signers = [context.required_acting_key()?.label.clone()];
    if !pending.is_empty() {
        wait_for_pending_swaps(
            &reading,
            &plan.funding,
            &plan.hosting,
            &pending,
            swap.is_some(),
        )
        .await
        .map_err(|stop| swap_refusal(stop.failed))?;
    }
    let mut swapped = None;
    if let (Some(swap), Some(swap_plan)) = (swap, &plan.funding.swap) {
        swapped = Swapping {
            ports,
            reading: &reading,
            funding: &plan.funding,
            hosting: &plan.hosting,
            signers: &signers,
            swap,
            ceiling: &swap_plan.burn_ceiling,
            after_pending: !pending.is_empty(),
        }
        .run()
        .await
        .map_err(|Stop { failed, .. }| swap_refusal(failed))?;
    }

    let sender = Sender {
        ports,
        reading: &reading,
        signers: &signers,
    };
    let mut transactions = Vec::new();
    let mut funded = Vec::new();
    let mut not_funded = Vec::new();
    let mut outcome_unknown = Vec::new();
    let mut failure = None;
    for batch in batches {
        let deposits = |batch: &crate::routes::bucket::_query::fund::Batch| -> Vec<Deposit> {
            batch
                .deposits
                .iter()
                .map(|each| Deposit {
                    place: each.place.clone(),
                    dseq: each.dseq.clone(),
                    amount: each.deposit.clone(),
                })
                .collect()
        };
        if failure.is_some() {
            not_funded.extend(deposits(&batch));
            continue;
        }
        match sender
            .send(batch.bound, plan.hosting.exec(&batch.messages))
            .await
        {
            Ok(submitted) => {
                funded.extend(deposits(&batch));
                match submitted.transaction() {
                    Ok(transaction) => transactions.push(transaction),
                    Err(unreadable) => {
                        failure = Some(MadeFailure::of_landed_unreadable(
                            "the deposits into the escrows of the replicas",
                            &submitted.hash,
                            unreadable,
                        ));
                    }
                }
            }
            // A block took it with code 0: the deposits are made, and only the node's answer for
            // the transaction is unreadable.
            Err(StepFailure::Unknown {
                failure: unknown,
                included: true,
                ..
            }) => {
                funded.extend(deposits(&batch));
                failure = Some(MadeFailure::of_failure(unknown));
            }
            // Nothing proves a block took it, and it may be in one: its deposits are neither
            // funded nor not funded, and the answer holds its hash, never an error that hides it.
            Err(StepFailure::Unknown {
                failure: unknown,
                included: false,
                hash,
            }) => {
                outcome_unknown.push(Unknown {
                    transaction: hash,
                    deposits: deposits(&batch),
                });
                failure = Some(MadeFailure::of_failure(unknown));
            }
            Err(error) => {
                let found = match error {
                    StepFailure::NotSent(found)
                    | StepFailure::Refused(found)
                    | StepFailure::Unknown { failure: found, .. } => found,
                    StepFailure::OverExpected { gas, expected } => {
                        if swapped.is_none() && funded.is_empty() {
                            return Err(Error::GasOverExpected {
                                step: ManagerStep::DepositEscrows.text().to_owned(),
                                address: plan.address.clone(),
                                gas,
                                expected,
                            }
                            .into());
                        }
                        failure = Some(MadeFailure {
                            code: "gas_over_expected".to_owned(),
                            message: format!(
                                "{} for the bucket {} would use {gas} gas, more than the \
                                 {expected} the plan assumed, so the key signed nothing more",
                                ManagerStep::DepositEscrows.text(),
                                plan.address
                            ),
                        });
                        not_funded.extend(deposits(&batch));
                        continue;
                    }
                };
                if swapped.is_none() && funded.is_empty() {
                    return Err(found.into());
                }
                failure = Some(MadeFailure::of_failure(found));
                not_funded.extend(deposits(&batch));
            }
        }
    }

    Ok(Response {
        address: plan.address,
        swap: swapped,
        funded,
        outcome_unknown,
        not_funded,
        transactions,
        failure,
    })
}
