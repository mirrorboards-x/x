use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Transaction};
use x_ports::chain::TxMessage;

use crate::gas::ManagerStep;
use crate::managed::{ReadReason, Reason};
use crate::ports::S3Ports;
use crate::routes::_command::mb::MadeFailure;
use crate::routes::bucket::_command::update::{NotSent, Sent, read_back, send};
use crate::routes::bucket::_query::primary::{Planned, planned};
use crate::routes::bucket::_query::update::{Settings, Unaffordable};
use crate::steps::CostRefusal;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketPrimaryRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
    /// The provider of the replica that becomes the primary, `aura1…` as in `mb --primary`: the
    /// bucket must have a replica of it in the mode `sync` that is learning or voting.
    pub provider: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The provider is no account address.
    #[refusal(bad_request, code = "provider_invalid", message = "{reason}")]
    ProviderInvalid { reason: String },

    /// The bucket has no replica the chain takes as a primary at that provider
    /// (`ErrReplicaNotFound`, `ErrReplicaState`, `ErrReplicaMode`).
    #[refusal(
        conflict,
        code = "primary_unusable",
        message = "the bucket {address} cannot take the replica of the provider {provider} as its primary: {why}; the chain takes as primary only a replica in the mode sync that is learning or voting; nothing was signed"
    )]
    PrimaryUnusable {
        address: String,
        provider: String,
        why: String,
    },

    /// The replica of the provider is the primary already.
    #[refusal(
        conflict,
        code = "already_primary",
        message = "the replica of the provider {provider} is the primary of the bucket {address} already, and the update would change nothing; nothing was signed"
    )]
    AlreadyPrimary { address: String, provider: String },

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

    /// The identity of the bucket or the acting key's is disabled.
    #[refusal(
        conflict,
        code = "identity_disabled",
        message = "the identity {identity} is disabled or deleted: the chain takes no message of it; nothing was signed"
    )]
    IdentityDisabled { identity: String },

    /// The acting key may not send the message of the bucket's manager (XS-41).
    #[refusal(
        forbidden,
        code = "bucket_manager_not_allowed",
        message = "the primary of a bucket of the identity {identity} is set by a message that its active key {manager} signs, and the acting key {key} {reason}; nothing was signed"
    )]
    BucketManagerNotAllowed {
        identity: String,
        manager: String,
        key: String,
        reason: String,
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

    /// The key whose fee the transaction takes cannot pay it.
    #[refusal(
        bad_request,
        code = "signer_funds_insufficient",
        message = "the key {key} pays the fee of the transaction of this command, {needed}, and can spend {balance}: fund it first; nothing was signed"
    )]
    SignerFundsInsufficient {
        key: String,
        needed: String,
        balance: String,
    },

    /// The transaction asks for more gas than a block of the chain takes.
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

    /// The simulation of the transaction uses more gas than the plan assumed.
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

impl Error {
    /// The refusal of a plan whose costs cannot be met.
    pub(crate) fn from_costs(unaffordable: Unaffordable) -> Refused<Self> {
        match unaffordable {
            Unaffordable::Costs(CostRefusal::OverBlockGas {
                transaction,
                gas,
                limit,
            }) => Self::TransactionOverBlockGas {
                transaction: transaction.to_owned(),
                gas,
                limit,
            }
            .into(),
            Unaffordable::Costs(CostRefusal::SignerFunds {
                key,
                needed,
                balance,
            }) => Self::SignerFundsInsufficient {
                key,
                needed,
                balance,
            }
            .into(),
            Unaffordable::GrantExpiresTooSoon {
                grant,
                expires,
                until,
                run,
            } => Self::GrantExpiresTooSoon {
                grant,
                expires,
                until,
                run,
            }
            .into(),
            Unaffordable::Failed(failure) => failure.into(),
        }
    }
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

impl From<ReadReason> for Refused<Error> {
    fn from(reason: ReadReason) -> Self {
        match reason {
            ReadReason::Destroyed { address } => Error::BucketDestroyed { address }.into(),
            ReadReason::Refused(reason) => reason.into(),
        }
    }
}

/// The primary and the settings of the bucket after the transaction.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketPrimaryResponse)]
pub struct Response {
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The settings as the chain holds them after the transaction, the new primary among them; as
    /// `x` sent them when the read of the chain's record failed (`failure` says so).
    pub settings: Settings,
    /// The transaction that set the primary, signed by the acting key; `null` when a block took it
    /// with code 0 but the node's answer for it could not be read (`failure` names its hash).
    pub transaction: Option<Transaction>,
    /// Why the answer is not whole, when the transaction is in a block: the node's answer for it
    /// could not be read, or the read of the bucket after it failed; `null` otherwise.
    pub failure: Option<MadeFailure>,
}

/// Sets the primary of a bucket to the replica of a provider with one `MsgUpdateBucket`
/// (`bucket update`'s message, signed the same way): the chain's settings go unchanged and only the
/// primary is replaced. The message has no compare-and-set, so a manager's update that lands
/// between the read of the bucket and the send of the transaction is overwritten by it. A plan that
/// changed since the person saw it is `plan_changed` before anything is signed.
#[operation(
    summary = "Set the primary replica of a bucket of XS3",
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
        message,
        bound,
    } = planned(context, &reading, &request).await?;
    refuse_a_changed_plan(&plan, request.plan_digest.as_ref())?;

    let Sent {
        transaction,
        mut failure,
    } = send(
        context,
        ports,
        &reading,
        &plan.signer,
        TxMessage::of(&message),
        bound,
        "the change of the primary",
    )
    .await
    .map_err(|not_sent| match not_sent {
        NotSent::Failure(failure) => Refused::from(failure),
        NotSent::OverExpected { gas, expected } => Error::GasOverExpected {
            step: ManagerStep::UpdateSettings.text().to_owned(),
            address: plan.address.clone(),
            gas,
            expected,
        }
        .into(),
    })?;
    let settings = read_back(&reading, message.bucket_id, plan.after, &mut failure).await;

    Ok(Response {
        address: plan.address,
        settings,
        transaction,
        failure,
    })
}
