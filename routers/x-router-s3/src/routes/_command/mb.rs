use aura_chain_sdk::aura::bme::v1::MsgMintAct;
use aura_chain_sdk::aura::xs3::v1::MsgCreateBucketResponse;
use korea_core::neutral::{
    CompletedBy, OperationError, OperationRequest, PlanDigest, Refused, Unfinished, UnfinishedCode,
    operation,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{Address, CallContext, Coin, Failure, Transaction};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::bme::Settlement;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::xs3::{BUCKET_NAME_TAKEN, ERRORS, bucket};
use x_ports::chain::{ChainError, TxMessage};

use crate::bucket::{Bucket, Custody, coin_of, identity_of};
use crate::hosting::GrantState;
use crate::ports::S3Ports;
use crate::routes::_query::mb::{CREATE_GAS_EXPECTED, Planned, akt_coin, planned, quote};
use crate::swap::ACT;

/// `--require-tee true|false`: written out in the request, true when it is absent, and always
/// sent to the chain (XS-30, XS-39).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[schema(as = S3RequireTee)]
pub enum RequireTee {
    #[serde(rename = "true")]
    True,
    #[serde(rename = "false")]
    False,
}

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3MbRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket to create as `xs3://<name>.<organization>`, e.g. `xs3://docs.acme` (XS-5): a
    /// ref names a bucket that exists, so it is refused.
    #[word]
    pub bucket: String,
    /// The capacity of each replica: a whole number and `B`, `KiB`, `MiB`, `GiB` or `TiB`, e.g.
    /// `10GiB`, up to 32 TiB. It is paid for, so it has no default (XS-12).
    pub quota: String,
    /// Who creates the epoch key: `platform` or `owner` (XS-30); `platform` without it. The
    /// chain gets it always, written out.
    pub custody: Option<Custody>,
    /// Whether only service instances in a TEE get the epoch key: `true` or `false` (XS-30);
    /// `true` without it. The chain gets it always, written out.
    pub require_tee: Option<RequireTee>,
    /// The identity the bucket belongs to, e.g. `acme/xyz`; without it the identity whose active
    /// key is the acting key. Its organization is the one of the address.
    pub identity: Option<String>,
    /// The provider of the primary replica, `aura1…` (XS-75). Without it and without `--near`:
    /// the provider of the lease of the identity's single service.
    pub primary: Option<String>,
    /// A service address `<identity>:<name>`: the primary is the provider that runs it (XS-16).
    pub near: Option<String>,
    /// A backup, `<provider>:sync` or `<provider>:async`, once for each (XS-75). Without any and
    /// without `--no-backups`: one `sync` backup, at the provider of the cheapest bid.
    #[serde(default)]
    pub backup: Vec<String>,
    /// `1` or `2` (XS-75); without it 1.
    pub min_copies: Option<u32>,
    /// The explicit choice of a bucket with only the primary, with a warning (XS-75).
    #[serde(default)]
    pub no_backups: bool,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The target is a ref: a new bucket has a name, and a ref names a bucket that exists.
    #[refusal(bad_request, code = "bucket_name_required", message = "{reason}")]
    BucketNameRequired { reason: String },

    /// The quota is no whole number with a unit, is 0, or is over 32 TiB (XS-37).
    #[refusal(bad_request, code = "quota_invalid", message = "{reason}")]
    QuotaInvalid { reason: String },

    /// `--min-copies` is neither 1 nor 2.
    #[refusal(
        bad_request,
        code = "min_copies_invalid",
        message = "--min-copies is 1 or 2, not {value}"
    )]
    MinCopiesInvalid { value: u32 },

    /// Two copies and no backup: the bucket would not confirm a single write (XS-75, W-12).
    #[refusal(
        bad_request,
        code = "min_copies_without_backup",
        message = "--min-copies 2 needs a backup: with only the primary no write would ever lie on two copies; drop --no-backups, or write --min-copies 1"
    )]
    MinCopiesWithoutBackup,

    /// `--no-backups` and `--backup` together.
    #[refusal(
        bad_request,
        code = "backups_and_no_backups",
        message = "--no-backups means a bucket with only the primary, and --backup names a backup: give one of them"
    )]
    BackupsAndNoBackups,

    /// `--primary` and `--near` together: both choose the primary.
    #[refusal(
        bad_request,
        code = "primary_and_near",
        message = "--primary and --near both choose the primary: give one of them"
    )]
    PrimaryAndNear,

    /// A provider is no account address, or a backup is no `<provider>:sync|async`.
    #[refusal(bad_request, code = "provider_invalid", message = "{reason}")]
    ProviderInvalid { reason: String },

    /// One provider holds two replicas: the chain keeps the replicas of a bucket at different
    /// providers (XS-9).
    #[refusal(
        bad_request,
        code = "provider_repeated",
        message = "the provider {provider} would hold two replicas of the bucket: the replicas of a bucket lie at different providers"
    )]
    ProviderRepeated { provider: String },

    /// The acting key is the active key of no identity.
    #[refusal(
        not_found,
        code = "key_without_identity",
        message = "the acting key {key} is the active key of no identity: act with --key as the active key of one"
    )]
    KeyWithoutIdentity { key: String },

    /// No identity has the name given with `--identity`.
    #[refusal(
        not_found,
        code = "identity_not_found",
        message = "no identity is named {identity}"
    )]
    IdentityNotFound { identity: String },

    /// The address, the identity of the bucket and the acting key are not of one organization
    /// (XS-5): the address is computed from the identity's organization.
    #[refusal(
        bad_request,
        code = "bucket_organization_mismatch",
        message = "{reason}"
    )]
    BucketOrganizationMismatch { reason: String },

    /// A bucket that is no tombstone has the name (XS-5).
    #[refusal(
        conflict,
        code = "bucket_name_taken",
        message = "the bucket {address} exists: a name is free again when its bucket is destroyed, after its grace"
    )]
    BucketNameTaken { address: String },

    /// No service has the address of `--near`.
    #[refusal(
        not_found,
        code = "service_not_found",
        message = "no service has the address {address}"
    )]
    ServiceNotFound { address: String },

    /// The primary is not named and no service tells where it runs (XS-16, XS-75).
    #[refusal(
        bad_request,
        code = "near_unknown",
        message = "{reason}; name the primary with --primary <provider>, or the service it runs near with --near <identity>:<name>"
    )]
    NearUnknown { reason: String },

    /// The hosting account lacks AKT: for the deposit of the bucket when the module names it in
    /// AKT, and for the most the swap that makes up the ACT it lacks may burn. The same code and
    /// shape as the refusal of `service create` (aura-spec SV-9), with the amount and what it is
    /// for.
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

    /// The oracle's price of AKT cannot be used (the feed is not healthy, or no swap of AKT gives
    /// the ACT the account lacks), so the swap cannot be sized.
    #[refusal(conflict, code = "swap_price_unavailable", message = "{reason}")]
    SwapPriceUnavailable { reason: String },

    /// No grant of `MsgHostingExec` from the organization's active key lets the acting key send
    /// what `mb` runs (aura-spec ID-74, ID-80). x refuses it before it signs anything, so no swap
    /// is left behind; the chain would refuse the same transaction.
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

    /// The chain cancelled the swap and gave the coins back: nothing else was done.
    #[refusal(
        conflict,
        code = "swap_cancelled",
        message = "the chain cancelled the swap of {amount} for ACT: {reason}; the coins went back to the hosting account, and no bucket was made"
    )]
    SwapCancelled { amount: String, reason: String },

    /// The identity of the bucket or the acting key's is disabled (`ErrIdentityDisabled`).
    #[refusal(
        conflict,
        code = "identity_disabled",
        message = "the identity {identity} is disabled: the chain takes no bucket of it; nothing was signed"
    )]
    IdentityDisabled { identity: String },

    /// A swap is needed and the signer is not the organization's active key signing directly:
    /// the chain reverts a swap through a grant or a delegated key (BU-30).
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

    /// The key whose fee the transactions take cannot pay both.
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

    /// The simulation of the create, after the swap, uses more gas than the plan assumed.
    #[refusal(
        conflict,
        code = "create_gas_over_expected",
        message = "the swap settled and the creation of the bucket {address} would use {gas} gas, more than the {expected} the plan assumed, so the key signed nothing more; the ACT of the swap stays on the hosting account, and a new `x s3 mb` shows a plan with the gas now"
    )]
    CreateGasOverExpected {
        address: String,
        gas: u64,
        expected: u64,
    },

    /// The chain refused the creation of the bucket after the swap settled: the swap stays.
    #[refusal(
        conflict,
        code = "create_refused_after_swap",
        message = "the chain refused the creation of the bucket {address} after the swap of {burned} had settled: {reason}; the ACT of the swap stays on the hosting account, and a new `x s3 mb` uses it without a swap"
    )]
    CreateRefusedAfterSwap {
        address: String,
        burned: String,
        reason: String,
    },

    /// The oracle's price fell below what the plan binds: the swap would burn more AKT than its
    /// ceiling.
    #[refusal(
        conflict,
        code = "swap_price_moved",
        message = "the oracle's price of AKT moved: the swap would burn {burn} uakt, more than the {ceiling} uakt the plan allows; nothing was signed, show the plan again"
    )]
    SwapPriceMoved { burn: String, ceiling: String },

    /// The swap settled and the account still holds less ACT than the steps take (the price fell
    /// before the epoch block).
    #[refusal(
        conflict,
        code = "swap_fell_short",
        message = "the swap settled and the hosting account holds {held} ACT, short of the {needed} the bucket's deposit takes (the price fell before the epoch block); no bucket was made and the ACT stays on the account: a new `x s3 mb` swaps the rest"
    )]
    SwapFellShort { held: String, needed: String },
}

/// The command made the bucket and not its replicas: those are built by the steps after this one,
/// and no repetition of this command makes them, for the name is taken.
const BUCKET_WITHOUT_REPLICAS: UnfinishedCode = UnfinishedCode {
    code: "bucket_without_replicas",
    description: "The bucket exists on the chain, and its replicas, their deployments and leases and its primary are not made yet.",
};

/// What the swap of AKT for ACT came to.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbSwapDone)]
pub struct SwapDone {
    /// What was burned, e.g. `20050125 uakt`: the least that gave the shortfall at the price of
    /// the moment.
    pub amount: Coin,
    pub transaction: Transaction,
}

/// The bucket the chain made.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbResponse)]
pub struct Response {
    /// The bucket as the chain holds it after the transaction: address, ref, custody,
    /// `require_tee` and state.
    pub bucket: Bucket,
    /// The copies a committed write lies on at least (XS-75), as the chain holds it.
    pub min_copies: u32,
    /// The swap that came first, when the plan had one: the hosting account lacked ACT.
    pub swap: Option<SwapDone>,
    /// The transaction that created the bucket.
    pub transaction: Transaction,
    /// Set while the command has made the bucket and not its replicas.
    pub unfinished: Option<Unfinished>,
}

/// The chain's refusal of the transaction that creates the bucket, as the router's own codes: a
/// name that is taken is `bucket_name_taken`; any other stays `chain_refused`.
pub(crate) fn refusal_of(error: ChainError, address: &str) -> Refused<Error> {
    match error
        .refusal()
        .and_then(|refusal| refusal.registered_in(ERRORS))
    {
        Some(&BUCKET_NAME_TAKEN) => Error::BucketNameTaken {
            address: address.to_owned(),
        }
        .into(),
        _ => Failure::from(error).into(),
    }
}

/// The chain's refusal of a transaction that follows a swap: the swap is what the person must be
/// told stays, so it is `create_refused_after_swap` with the chain's own words; without a swap it
/// is [`refusal_of`].
fn refusal_after(error: ChainError, address: &str, swapped: Option<&SwapDone>) -> Refused<Error> {
    match (error.refusal(), swapped) {
        (Some(refusal), Some(swap)) => Error::CreateRefusedAfterSwap {
            address: address.to_owned(),
            burned: format!("{} {}", swap.amount.amount, swap.amount.denom),
            reason: format!("{} {}: {}", refusal.codespace, refusal.code, refusal.log),
        }
        .into(),
        _ => refusal_of(error, address),
    }
}

/// Makes a bucket: the plan is the plan query's, and a plan that changed since the person saw it
/// is `plan_changed` before anything is signed. The hosting account of the organization pays
/// (XS-59): `MsgCreateBucket` runs through `MsgHostingExec` (ID-74), and the acting key signs it
/// through the call's signer; it is simulated first when no swap precedes it, so a refusal of the
/// chain leaves nothing behind, and after the swap otherwise, the plan's checks standing before it.
/// A swap of `uakt` for `uact` goes first when the plan has one, sent directly by the
/// organization's active key (BU-30), and is waited for until the module settles it: at an epoch
/// block, possibly many blocks later; a swap no check of the plan refused can still fall short,
/// which is `swap_fell_short`. A swap the module cancels, a mint below its
/// minimum for one, is `swap_cancelled`, and the coins are back. The command ends once the
/// bucket exists, and says it has no replicas yet in `unfinished`.
#[operation(summary = "Create a bucket of XS3", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &S3Ports,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let reading = ports.chain.reading();
    let planned = planned(context, &reading, &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;
    let Planned {
        plan,
        message,
        swap,
        swap_estimate,
        create_estimate,
        create_assumed,
    } = planned;
    if plan.hosting.grant == GrantState::Missing {
        return Err(Error::HostingGrantMissing {
            signer: plan.hosting.signer.clone(),
            key: context.required_acting_key()?.address().to_string(),
            lacking: plan.hosting.lacking.join(", "),
        }
        .into());
    }

    let signers = [context.required_acting_key()?.label.clone()];
    let create = plan.hosting.exec(&[TxMessage::of(&message)]);

    let mut swapped = None;
    if let (Some(_), Some(swap_estimate), Some(swap_plan)) =
        (&swap, &swap_estimate, &plan.funding.swap)
    {
        // The burn at the price of this moment, which the plan allows up to its ceiling.
        let unreadable = |what: &str, text: &str| {
            NODE_ANSWER_UNREADABLE.failure(format!("{what} {text:?} is no amount"))
        };
        let shortfall = plan
            .funding
            .act_shortfall
            .as_str()
            .parse::<u128>()
            .map_err(|_| unreadable("the shortfall", plan.funding.act_shortfall.as_str()))?;
        let ceiling = swap_plan
            .burn_ceiling
            .amount
            .as_str()
            .parse::<u128>()
            .map_err(|_| unreadable("the ceiling", swap_plan.burn_ceiling.amount.as_str()))?;
        let now = quote(&reading, shortfall).await?;
        if now.burn.amount > ceiling {
            return Err(Error::SwapPriceMoved {
                burn: now.burn.amount.to_string(),
                ceiling: ceiling.to_string(),
            }
            .into());
        }
        let mint = MsgMintAct {
            coins_to_burn: Some(akt_coin(now.burn.amount)),
            ..swap.clone().unwrap_or_default()
        };
        let amount = coin_of(mint.coins_to_burn.clone())?;
        // A swap goes directly, never through a grant (BU-30); the plan refused anyone else.
        let swap_message = plan.hosting.direct(&[TxMessage::of(&mint)]);
        let submitted = ports
            .chain
            .submit(&signers, vec![swap_message], swap_estimate)
            .await
            .map_err(Failure::from)?;
        let results = plan.hosting.results(&submitted, 0)?;
        let minted: aura_chain_sdk::aura::bme::v1::MsgMintActResponse = decode(&results, 0)?;
        let id = minted.id.ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a swap without its identifier")
        })?;

        match reading.wait_for_settlement(&id).await? {
            Settlement::Executed => {}
            Settlement::Canceled(reason) => {
                return Err(Error::SwapCancelled {
                    amount: format!("{} {}", amount.amount, amount.denom),
                    reason: reason.describe(),
                }
                .into());
            }
            Settlement::Pending => {
                return Err(NODE_ANSWER_UNREADABLE
                    .failure("the wait for a swap ended on a swap that is pending")
                    .into());
            }
        }
        // What arrived against what the steps take: the price may have fallen before the epoch
        // block, and a create that the account cannot pay would be refused after the swap.
        let needed = plan
            .funding
            .act_needed
            .as_str()
            .parse::<u128>()
            .map_err(|_| unreadable("the ACT needed", plan.funding.act_needed.as_str()))?;
        let account = Address::parse(&plan.hosting.account).map_err(|problem| {
            NODE_ANSWER_UNREADABLE.failure(format!("the hosting account: {problem}"))
        })?;
        let held = spendable_balance(&reading, &account, ACT).await?;
        if held < needed {
            return Err(Error::SwapFellShort {
                held: held.to_string(),
                needed: needed.to_string(),
            }
            .into());
        }
        swapped = Some(SwapDone {
            amount,
            transaction: submitted.transaction()?,
        });
    }

    // A create the plan could not simulate is simulated now, after the swap: gas above what the
    // plan assumed means the fee it showed does not cover it, and the key signs nothing more.
    if create_assumed {
        let simulated = reading
            .estimate(&signers, std::slice::from_ref(&create))
            .await
            .map_err(|error| refusal_after(error, &plan.address, swapped.as_ref()))?;
        if simulated.gas_used() > CREATE_GAS_EXPECTED {
            return Err(Error::CreateGasOverExpected {
                address: plan.address.clone(),
                gas: simulated.gas_used(),
                expected: CREATE_GAS_EXPECTED,
            }
            .into());
        }
    }
    let submitted = ports
        .chain
        .submit(&signers, vec![create], &create_estimate)
        .await
        .map_err(|error| refusal_after(error, &plan.address, swapped.as_ref()))?;
    let results = plan.hosting.results(&submitted, 0)?;
    let created: MsgCreateBucketResponse = decode(&results, 0)?;
    let record = bucket(&reading, created.bucket_id)
        .await
        .map_err(Failure::from)?
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain has no bucket of the identifier it just gave")
        })?;
    let owner = identity_of(&reading, record.bucket.identity_id).await?;

    Ok(Response {
        bucket: Bucket::of_chain(&record, &owner)?,
        min_copies: record.bucket.min_copies,
        swap: swapped,
        transaction: submitted.transaction()?,
        unfinished: Some(BUCKET_WITHOUT_REPLICAS.unfinished(CompletedBy::Nothing)),
    })
}

/// The response `index` of the inner messages of a hosting exec, as `M`.
fn decode<M: prost::Message + Default>(results: &[Vec<u8>], index: usize) -> Result<M, Failure> {
    let bytes = results.get(index).ok_or_else(|| {
        x_ports::chain::failures::NODE_ANSWER_UNREADABLE
            .failure(format!("the hosting exec answered no result {index}"))
    })?;

    M::decode(bytes.as_slice()).map_err(|error| {
        x_ports::chain::failures::NODE_ANSWER_UNREADABLE.failure(format!(
            "the result {index} of the hosting exec is unreadable: {error}"
        ))
    })
}
