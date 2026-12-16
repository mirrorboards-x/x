use aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket;
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};
use x_ports::chain::xs3::bucket;
use x_ports::chain::{ChainRead, TxMessage};

use crate::gas::ManagerStep;
use crate::managed::{ReadReason, Reason};
use crate::manager::Manager;
use crate::ports::S3Ports;
use crate::routes::_command::mb::MadeFailure;
use crate::routes::bucket::_query::update::{Planned, Settings, Unaffordable, planned};
use crate::steps::{CostRefusal, Sender, StepFailure};

/// The command and its plan take this request. A field not given keeps the chain's value; a list
/// given replaces the whole list, since the chain replaces the whole set of settings at once.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketUpdateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
    /// How many versions of a key the bucket keeps besides the current one, 0 for no limit
    /// (XS-36), at most 10000.
    pub noncurrent_versions: Option<u32>,
    /// How many days a version that is not the current one is kept, 0 for no limit (XS-36), at
    /// most 3650.
    pub noncurrent_days: Option<u32>,
    /// `1` or `2`: the copies a committed write lies on at least (XS-75). Raising it from 1 to 2
    /// makes the full guarantee cover only the writes confirmed after 30 seconds.
    pub min_copies: Option<u32>,
    /// A prefix of keys that only grow (XS-81), once for each, at most 16; they replace the
    /// bucket's list. A prefix has 1 to 1024 bytes, ends with `/`, has no `.` or `..` segment, has
    /// no control character and is given once.
    #[serde(default)]
    pub append_only_prefix: Vec<String>,
    /// An expiry rule `<prefix>:<days>` (XS-79), e.g. `runs/:8`, once for each; they replace the
    /// bucket's list, at most 16. The prefix has 1 to 1024 bytes, ends with `/`, has no `.` or
    /// `..` segment, has no control character and is given once, whatever its days; the days are
    /// from 1 to 3650; the rule of the prefix `runs/` has at least 8 days (XJ-48).
    #[serde(default)]
    pub expiry: Vec<String>,
    /// A prefix of keys whose changes the bucket notifies (XS-84), once for each, at most 16; they
    /// replace the bucket's list. A prefix has 1 to 1013 bytes, ends with `/`, has no `.` or `..`
    /// segment, has no control character and is given once.
    #[serde(default)]
    pub notification_prefix: Vec<String>,
    /// Empties the list of append-only prefixes; refused together with `--append-only-prefix`.
    #[serde(default)]
    pub clear_append_only_prefixes: bool,
    /// Empties the list of expiry rules; refused together with `--expiry`.
    #[serde(default)]
    pub clear_expiry: bool,
    /// Empties the list of notification prefixes; refused together with `--notification-prefix`.
    #[serde(default)]
    pub clear_notification_prefixes: bool,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The request changes nothing: no setting is given, or the settings given are the bucket's
    /// own already.
    #[refusal(
        bad_request,
        code = "nothing_to_update",
        message = "the request changes nothing: no setting is given, or the settings given are the bucket's own already; name at least one that differs, of --noncurrent-versions, --noncurrent-days, --min-copies, --append-only-prefix, --expiry, --notification-prefix and the --clear-… flags; nothing was signed"
    )]
    NothingToUpdate,

    /// A list is given and cleared in one request.
    #[refusal(
        bad_request,
        code = "list_given_and_cleared",
        message = "{list} is given and cleared in one request: give its values to replace the list, or clear it, not both; nothing was signed"
    )]
    ListGivenAndCleared { list: String },

    /// The bucket's primary is no replica the chain takes as one (`ErrReplicaNotFound`,
    /// `ErrReplicaState`, `ErrReplicaMode`): `MsgUpdateBucket` sends it again.
    #[refusal(
        conflict,
        code = "primary_unusable",
        message = "the primary of the bucket {address}, {primary}, is {why}, and MsgUpdateBucket sends the primary again, so the chain would refuse every update until it is set again; nothing was signed"
    )]
    PrimaryUnusable {
        address: String,
        primary: String,
        why: String,
    },

    /// An expiry rule is no `<prefix>:<days>`.
    #[refusal(bad_request, code = "expiry_invalid", message = "{reason}")]
    ExpiryInvalid { reason: String },

    /// A rule whose prefix starts with `runs/` has less than 8 days: a run of XJobs lasts up to 7
    /// days, and the rule would remove its catalogue while it runs (XS-79, XJ-48).
    #[refusal(
        bad_request,
        code = "expiry_too_short",
        message = "the expiry rule of the prefix {prefix} is under runs/ and has {days} days, and a run of XJobs lasts up to 7 days, so the rule would remove the catalogue of a run that is still going: give it at least 8 days (XS-79, XJ-48); nothing was signed"
    )]
    ExpiryTooShort { prefix: String, days: u32 },

    /// The settings are none the chain takes (`ErrInvalidBucket`).
    #[refusal(
        bad_request,
        code = "settings_invalid",
        message = "the chain would refuse these settings: {reason}; nothing was signed"
    )]
    SettingsInvalid { reason: String },

    /// The change of `min_copies` would leave the bucket without a leading replica
    /// (`ErrNoLeadingReplica`, XS-11).
    #[refusal(
        conflict,
        code = "bucket_would_be_read_only",
        message = "{reason}; nothing was signed"
    )]
    BucketWouldBeReadOnly { reason: String },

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

    /// The acting key may not send the message of the bucket's manager: the keeper takes its signer
    /// as the active key of the bucket's identity (XS-41), and inside a `MsgExec` that is the
    /// granter.
    #[refusal(
        forbidden,
        code = "bucket_manager_not_allowed",
        message = "the settings of a bucket of the identity {identity} are changed by a message that its active key {manager} signs, and the acting key {key} {reason}; nothing was signed"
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

/// The settings of the bucket after the update.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketUpdateResponse)]
pub struct Response {
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The settings as the chain holds them after the transaction; as `x` sent them when the read
    /// of the chain's record failed (`failure` says so).
    pub settings: Settings,
    /// The transaction that replaced them, signed by the acting key; `null` when a block took it
    /// with code 0 but the node's answer for it could not be read (`failure` names its hash).
    pub transaction: Option<Transaction>,
    /// Why the answer is not whole, when the transaction is in a block: the node's answer for it
    /// could not be read, or the read of the bucket after it failed, and then the settings shown
    /// are what `x` sent and not what the chain holds; `null` otherwise.
    pub failure: Option<MadeFailure>,
}

/// Why the update was not sent.
pub(crate) enum NotSent {
    /// Nothing was signed, or the transaction changed nothing.
    Failure(Failure),
    /// The simulation used more gas than the plan assumed.
    OverExpected { gas: u64, expected: u64 },
}

/// What a sent `MsgUpdateBucket` left: the transaction, or why its answer cannot be shown while a
/// block took it.
pub(crate) struct Sent {
    pub transaction: Option<Transaction>,
    pub failure: Option<MadeFailure>,
}

/// Sends the update through `signer`, simulated first and signed by G2. `what` names it in the
/// failure of a transaction a block took whose answer cannot be shown.
pub(crate) async fn send(
    context: &CallContext,
    ports: &S3Ports,
    reading: &ChainRead,
    signer: &Manager,
    message: &MsgUpdateBucket,
    bound: u64,
    what: &str,
) -> Result<Sent, NotSent> {
    let sender = Sender {
        ports,
        reading,
        signers: &[context
            .required_acting_key()
            .map_err(NotSent::Failure)?
            .label
            .clone()],
    };
    let transaction = signer.message(TxMessage::of(message));
    match sender.send(bound, transaction).await {
        // The settings are replaced: a number of its answer over 2^53 is part of the answer,
        // which names the transaction.
        Ok(submitted) => Ok(match submitted.transaction() {
            Ok(transaction) => Sent {
                transaction: Some(transaction),
                failure: None,
            },
            Err(unreadable) => Sent {
                transaction: None,
                failure: Some(MadeFailure::of_landed_unreadable(
                    what,
                    &submitted.hash,
                    unreadable,
                )),
            },
        }),
        Err(
            StepFailure::NotSent(failure)
            | StepFailure::Refused(failure)
            | StepFailure::Unknown {
                failure,
                included: false,
                ..
            },
        ) => Err(NotSent::Failure(failure)),
        Err(StepFailure::OverExpected { gas, expected }) => {
            Err(NotSent::OverExpected { gas, expected })
        }
        // A block took it with code 0: the settings are replaced, and only the node's answer for
        // the transaction is unreadable (D1).
        Err(StepFailure::Unknown {
            failure,
            included: true,
            ..
        }) => Ok(Sent {
            transaction: None,
            failure: Some(MadeFailure::of_failure(failure)),
        }),
    }
}

/// The settings of the bucket as the chain holds them after the transaction, which is in a block:
/// whatever fails now is part of the answer, and then the settings are `fallback`, what `x` sent.
pub(crate) async fn read_back(
    reading: &ChainRead,
    bucket_id: u64,
    fallback: Settings,
    failure: &mut Option<MadeFailure>,
) -> Settings {
    match bucket(reading, bucket_id).await {
        Ok(Some(record)) => match Settings::of_chain(&record.bucket) {
            Ok(settings) => settings,
            Err(unreadable) => {
                failure.get_or_insert(MadeFailure::of_failure(unreadable));
                fallback
            }
        },
        Ok(None) => {
            failure.get_or_insert(MadeFailure::of_failure(
                x_ports::chain::failures::NODE_ANSWER_UNREADABLE
                    .failure("the chain has no bucket of the identifier it updated"),
            ));
            fallback
        }
        Err(error) => {
            failure.get_or_insert(MadeFailure::of_failure(error.into()));
            fallback
        }
    }
}

/// Replaces the settings of a bucket with the chain's own, changed by the fields the request
/// gives (`MsgUpdateBucket`, XS-6): the command reads the bucket, sends the whole set and the
/// primary as the chain holds them, and answers with what the chain holds after. The message has
/// no compare-and-set, so a manager's update that lands between the read of the bucket and the send
/// of the transaction is overwritten by it. The plan is the plan query's, and a plan that changed
/// since the person saw it is `plan_changed` before anything is signed.
#[operation(
    summary = "Update the settings of a bucket of XS3",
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

    let sent = send(
        context,
        ports,
        &reading,
        &plan.signer,
        &message,
        bound,
        "the update of the settings",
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
    let Sent {
        transaction,
        mut failure,
    } = sent;
    let settings = read_back(&reading, message.bucket_id, plan.after, &mut failure).await;

    Ok(Response {
        address: plan.address,
        settings,
        transaction,
        failure,
    })
}
