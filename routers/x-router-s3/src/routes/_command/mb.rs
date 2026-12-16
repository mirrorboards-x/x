use std::collections::BTreeMap;

use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment;
use aura_chain_sdk::aura::identity::v1::Identity;
use aura_chain_sdk::aura::market::v1beta5::{Bid, MsgCreateLease};
use aura_chain_sdk::aura::xs3::v1::{LeaseId, MsgCreateBucketResponse, MsgUpdateBucket};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{
    CompletedBy, OperationError, OperationRequest, PlanDigest, Refused, Unfinished, UnfinishedCode,
    operation,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{Address, CallContext, Coin, DecimalString, Failure, KeyLabel, Transaction};
use x_ports::chain::deployment::DEPLOYMENT_EXISTS;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::provider::{attributes, is_xs3};
use x_ports::chain::xs3::{BUCKET_NAME_TAKEN, BucketRecord, ERRORS, bucket};
use x_ports::chain::{ChainError, ChainRead, Estimate, Submitted, TxMessage};

use crate::bucket::{Bucket, BucketState, Custody, ReplicaState, identity_of};
use crate::continuation::{Held, ToDo};
use crate::gas::{ManagerStep, Step};
use crate::hosting::GrantState;
use crate::ports::S3Ports;
use crate::price::MaxPrice;
use crate::replica::{Wanted, candidates, creation, declaration, dseq, lease_of};
use crate::routes::_query::mb::{Planned, ReplicaEstimates, Response as Plan, TopUpBatch, planned};
use crate::steps::{Sender, StepFailure as SentFailure, Unsigned, estimate_to_sign};
use crate::swapping::{Failed, Stop, SwapDone, Swapping, wait_for_pending_swaps};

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
    /// `10GiB`, from 5 MiB, the least volume the chain takes, up to 32 TiB. It is paid for, so it
    /// has no default (XS-12).
    pub quota: String,
    /// The most a replica's group may cost a block, in `uact`, as the chain writes a decimal: e.g.
    /// `10uact` or `0.5uact`, above 0, since the chain takes no bid of zero. No bid may exceed it,
    /// and the plan counts the reserve of each replica at it. It is money, so it has no default.
    pub max_price: String,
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
    /// How long the escrow of each replica's deployment is paid for in advance (the owner's
    /// decision E1): whole days or hours, `30d` or `12h`; 30 days without it. The deposit is
    /// `--max-price` times the blocks of the period, at least the chain's minimum. There is no
    /// longest period: the plan shows the amount and asks for consent.
    pub prepay: Option<String>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The target is a ref: a new bucket has a name, and a ref names a bucket that exists.
    #[refusal(bad_request, code = "bucket_name_required", message = "{reason}")]
    BucketNameRequired { reason: String },

    /// The quota is no whole number with a unit, is under 5 MiB, the least volume the chain takes,
    /// or is over 32 TiB (XS-37).
    #[refusal(bad_request, code = "quota_invalid", message = "{reason}")]
    QuotaInvalid { reason: String },

    /// `--max-price` is no price in `uact` the chain takes, or is zero: no bid of zero is taken.
    #[refusal(bad_request, code = "max_price_invalid", message = "{reason}")]
    MaxPriceInvalid { reason: String },

    /// A period flag is no whole number of days or hours, or its amount does not fit: `--prepay`
    /// of `mb` and `--for` of `bucket fund` are refused with this one code, and the message names
    /// the flag.
    #[refusal(bad_request, code = "period_invalid", message = "{flag}: {reason}")]
    PeriodInvalid { flag: String, reason: String },

    /// The bucket would have more replicas than XS-9's `MaxActiveReplicas`.
    #[refusal(
        bad_request,
        code = "replicas_too_many",
        message = "the bucket would have {count} replicas, the primary and {backups} backups, and a bucket has at most {most} (XS-9, MaxActiveReplicas): name fewer backups"
    )]
    ReplicasTooMany {
        count: usize,
        backups: usize,
        most: usize,
    },

    /// A backup is not `sync`: the chain takes only `sync` replicas in stage 1a.
    #[refusal(
        bad_request,
        code = "backup_mode_unsupported",
        message = "the backup at {provider} is {mode}, and in stage 1a of XS3 the chain takes only sync replicas (MsgDeclareReplica refuses any other mode, XS-75): write `{provider}:sync`"
    )]
    BackupModeUnsupported { provider: String, mode: String },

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

    /// A provider the plan names, by a flag or by a service, is none the market would match a
    /// replica's group to, so it can never bid on its order: it lacks the attribute of XS3 or the
    /// persistent volume of class `xs3` (`CreateBid` checks both).
    #[refusal(
        bad_request,
        code = "provider_not_xs3",
        message = "the provider {provider} ({how}) {why}, so it could never bid on a replica of XS3, whose group requires the attribute capabilities/aura/xs3=true and a persistent volume of class xs3 (XS-12, XS-13): name a provider of XS3; nothing was signed"
    )]
    ProviderNotXs3 {
        provider: String,
        how: String,
        why: String,
    },

    /// The market's params allow no reclamation window of 7 days, the one a replica's deployment
    /// asks (XS-9, XS-12): the chain would refuse the deployments after the swap and the bucket.
    #[refusal(
        conflict,
        code = "reclamation_window_not_allowed",
        message = "the deployments of the replicas ask a reclamation window of 7 days ({asked} s), and the market's params allow {min} to {max} seconds, so the chain would refuse them (XS-9, XS-12); nothing was signed: governance sets these bounds"
    )]
    ReclamationWindowNotAllowed { asked: u64, min: u64, max: u64 },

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

    /// The bucket of the name is of the organization and was made with other identity, custody,
    /// `require_tee` or `min_copies` than the request asks, or its deployments are of another
    /// volume (`--quota`) or price (`--max-price`): a repeat continues the bucket of the same
    /// request only.
    #[refusal(
        conflict,
        code = "bucket_settings_differ",
        message = "the bucket {address} exists with other settings than the request's: {differs}; repeating `mb` continues only the bucket the same request made, so repeat it as it was, or name another bucket; nothing was signed"
    )]
    BucketSettingsDiffer { address: String, differs: String },

    /// The chain holds a lease or a replica at a place the request does not put it, or a replica
    /// that is retained: a repeat continues a bucket only at the places of the same request.
    #[refusal(
        conflict,
        code = "bucket_placement_differs",
        message = "the bucket {address} has {found} at the place {place}, and the request {asked}: repeating `mb` continues a bucket only at the places of the request that made it, and the order of --backup names the places (the primary, then backup-1, backup-2, ... as the --backup flags come); nothing was signed"
    )]
    BucketPlacementDiffers {
        address: String,
        place: String,
        found: String,
        asked: String,
    },

    /// The lease of a place is `reclaiming`, or `insufficient_funds` (closed by the market when the
    /// escrow ran out): a replica is neither made nor kept at such a lease, and a repeat would not
    /// make it good.
    #[refusal(
        conflict,
        code = "replica_lease_unusable",
        message = "the lease of the place {place} of the bucket {address} is {state}, so a replica cannot be made or kept at it, and repeating `mb` would not mend it: replace the replica with `x s3 bucket replace`; nothing was signed"
    )]
    ReplicaLeaseUnusable {
        address: String,
        place: String,
        state: String,
    },

    /// The escrow of a replica's deployment is stored by the chain as overdrawn or closed: a
    /// deposit into an overdrawn one pays its debt and closes it (`AccountDeposit`, `x/escrow`),
    /// and a closed one takes none, so the repeat cannot top it up.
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

    /// A grant the command needs ends before the command's longest run: the chain would refuse a
    /// step the command signs after it (lead G1).
    #[refusal(
        forbidden,
        code = "grant_expires_too_soon",
        message = "the grant of {grant} expires at {expires}, and the command may run until {until} ({run} s from the chain's last block, the sum of the host's waits for the steps still to do): renew the grant for a later time; nothing was signed"
    )]
    GrantExpiresTooSoon {
        /// The message and the two keys: `<type URL> from <granter> to <grantee>`.
        grant: String,
        expires: String,
        until: String,
        run: u64,
    },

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

    /// The hosting account lacks AKT: for the deposit of the bucket, which the module takes in AKT
    /// alone (C-3), and for the most the swap that makes up the ACT it lacks may burn. The same
    /// code and shape as the refusal of `service create` (aura-spec SV-9), with the amount and what
    /// it is for.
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

    /// The acting key may not send the `MsgUpdateBucket` that sets the primary: the keeper takes
    /// its signer as the active key of the bucket's identity (XS-41), and inside a `MsgExec` that
    /// is the granter. x refuses it before it signs anything, so no swap, bucket or deployment is
    /// left behind.
    #[refusal(
        forbidden,
        code = "bucket_update_not_allowed",
        message = "the primary of a bucket of the identity {identity} is set by a MsgUpdateBucket that its active key {manager} signs, and the acting key {key} {reason}; nothing was signed"
    )]
    BucketUpdateNotAllowed {
        identity: String,
        manager: String,
        key: String,
        reason: String,
    },

    /// The simulation of the swap uses more gas than its bound, the chain's limit of
    /// `MsgHostingExec{MsgMintACT}`: the key signs nothing (G2).
    #[refusal(
        conflict,
        code = "swap_gas_over_expected",
        message = "the swap of AKT for ACT would use {gas} gas, more than the {expected} the plan assumed, so the key signed nothing; a new plan shows the gas now"
    )]
    SwapGasOverExpected { gas: u64, expected: u64 },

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
        message = "the chain cancelled the swap of {amount} for ACT: {reason}; the coins went back to the hosting account, and no step after the swap was done"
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

    /// A deployment of the hosting account took the sequence x chose, and no block above the one
    /// that collided came within the block wait: the same batch would collide again, so it is not
    /// simulated again.
    #[refusal(
        conflict,
        code = "replica_block_missing",
        message = "the deployments of the replicas collided with another deployment of the hosting account at the sequence of height {height}: no block above height {height} within the block wait of {seconds} s, so the same batch would collide again; nothing was signed"
    )]
    ReplicaBlockMissing { height: u64, seconds: u64 },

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

    /// The simulation of a transaction of the replicas uses more gas than the plan assumed: the key
    /// signs nothing more, and what was made before it stays.
    #[refusal(
        conflict,
        code = "replicas_gas_over_expected",
        message = "{step} for the bucket {address} would use {gas} gas, more than the {expected} the plan assumed, so the key signed nothing more; the bucket and what was made before this step stay on the chain, and the deposit of a deployment waits in its escrow"
    )]
    ReplicasGasOverExpected {
        step: String,
        address: String,
        gas: u64,
        expected: u64,
    },

    /// A transaction of the replicas asks for more gas than a block of the chain takes.
    #[refusal(
        conflict,
        code = "transaction_over_block_gas",
        message = "{transaction} would ask {gas} gas, and a block of the chain takes {limit} (the block's max_gas); nothing was signed: a lower OrderMaxBids of the market or fewer replicas lower it"
    )]
    TransactionOverBlockGas {
        transaction: String,
        gas: u64,
        limit: u64,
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
        message = "the swap settled and the hosting account holds {held} ACT, short of the {needed} the steps of the command take (the price fell before the epoch block); no step after the swap was done and the ACT stays on the account: a new `x s3 mb` swaps the rest"
    )]
    SwapFellShort { held: String, needed: String },
}

/// A replica got no usable bid in time, and its deployment was closed.
const REPLICA_BID_MISSING: UnfinishedCode = UnfinishedCode {
    code: "replica_bid_missing",
    description: "The bucket exists on the chain, and a replica got no usable bid in time: its deployment was closed and its deposit returned, and the replicas not declared yet stay so, and so does the primary while it is not set, until that replica has its lease; repeating the command makes that deployment again and does the steps after it.",
};

/// A step of the replicas failed after the bucket was made, or the result of the create could not
/// be read, so no step began: what the chain holds stays.
const REPLICA_STEPS_INTERRUPTED: UnfinishedCode = UnfinishedCode {
    code: "replica_steps_interrupted",
    description: "The bucket exists on the chain, and a step of its replicas failed or never began (the cause is in `failure`): what the chain holds stays, a deployment whose lease is missing waits with its deposit in escrow, and the steps after the one that failed are not done; repeating the command reads the chain and does only the steps that are left.",
};

/// The replicas are declared and the primary is set, and a provider's server has not confirmed one
/// within the wait.
const REPLICAS_NOT_VOTING: UnfinishedCode = UnfinishedCode {
    code: "replicas_not_voting",
    description: "The replicas are declared on the chain and the primary is set, and at least one replica has not voted within the wait (`replicas` names those still learning); repeating the command sends nothing and waits for the votes again.",
};

/// The replicas of a bucket of custody `owner` are made, and the bucket has no epoch key yet: the
/// vault's first rotation, which wraps the first key for the recipients, is a later step (XS-56).
const BUCKET_KEY_MISSING: UnfinishedCode = UnfinishedCode {
    code: "bucket_key_missing",
    description: "The bucket, its replicas and its primary are made, and the bucket has no first epoch key from the vault yet, so it refuses writes (XS-56): the first rotation from the vault, a step `x` does not make yet, gives it.",
};

/// A replica that got no bid, and why: its deployment is closed and its deposit is back.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbMissingBid)]
pub struct MissingBid {
    /// The provider that was named and did not bid; `null` for the default backup.
    pub provider: Option<String>,
    pub reason: String,
}

/// What `x` knows of a replica's deployment on the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbDeploymentState)]
#[serde(rename_all = "snake_case")]
pub enum DeploymentState {
    /// The deployment is open, with its deposit in escrow.
    Open,
    /// The deployment was closed and its deposit returned.
    Closed,
    /// The transaction that made or changed it ended with an outcome `x` does not know.
    Unknown,
}

/// What `x` knows of the replica declared at a lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbReplicaState)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredState {
    /// The chain holds the replica, learning the bucket.
    Learning,
    /// The chain holds the replica, and it votes.
    Voting,
    /// The chain holds the replica, and it left the bucket.
    Retained,
    /// The transaction that declared the replica, or the one that set the primary, ended with an
    /// outcome `x` does not know, so what the chain holds of the replica is not known: it may be
    /// declared, and its state is not read.
    Unknown,
}

impl From<ReplicaState> for DeclaredState {
    fn from(state: ReplicaState) -> Self {
        match state {
            ReplicaState::Learning => Self::Learning,
            ReplicaState::Voting => Self::Voting,
            ReplicaState::Retained => Self::Retained,
        }
    }
}

/// The deployment of a replica, and the lease that took a bid for it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbReplica)]
pub struct MadeReplica {
    /// The sequence of its deployment, owned by the hosting account.
    pub dseq: DecimalString,
    pub state: DeploymentState,
    /// The provider whose bid it leased; `null` when no lease was made.
    pub provider: Option<String>,
    /// What the chain holds of the replica declared at the lease: `learning` until the provider's
    /// server confirms it, then `voting`; `unknown` when the transaction that declared it, or the
    /// one that set the primary, has an outcome `x` does not know; `null` when it is not declared.
    pub replica_state: Option<DeclaredState>,
    /// Whether the bucket's primary is the lease of this replica: set right after the
    /// declarations, before the replicas vote.
    pub primary: bool,
}

/// Why the answer is not whole once the bucket exists.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbFailure)]
pub struct MadeFailure {
    /// The code of the error the failure would have been: `chain_refused`,
    /// `replicas_gas_over_expected`, `replica_block_missing`, `cancelled`, `node_answer_unreadable`, or the code of a failed
    /// read.
    pub code: String,
    /// What failed. For a transaction whose outcome is unknown it names the transaction's hash.
    pub message: String,
}

impl MadeFailure {
    pub(crate) fn of_failure(failure: Failure) -> Self {
        Self::of(failure)
    }

    /// The failure of a transaction a block took whose answer `x` cannot show (a number over
    /// 2^53): the message names the transaction, which is on the chain.
    pub(crate) fn of_landed_unreadable(what: &str, hash: &str, failure: Failure) -> Self {
        let found = Self::of(failure);

        Self {
            message: format!(
                "{what} is on the chain in the transaction {hash}, and its answer cannot be \
                 shown: {}",
                found.message
            ),
            ..found
        }
    }

    /// This failure, which came first, and the `later` one that followed it: the code and the
    /// message of the later, and the message of this one after it, so that neither is lost.
    pub(crate) fn then(self, later: Self) -> Self {
        Self {
            message: format!("{}; earlier: {}", later.message, self.message),
            ..later
        }
    }

    fn of(refused: impl Into<Refused<Error>>) -> Self {
        let error = refused.into().into_call_error();

        Self {
            code: error.code,
            message: error.message,
        }
    }
}

/// The transaction a block took as an answer shows it. A number of its answer over 2^53 is no
/// failure of the step: the transaction is on the chain, so the failure names it as what `what`
/// did.
pub(crate) fn shown(submitted: &Submitted, what: &str) -> Result<Transaction, Failure> {
    submitted.transaction().map_err(|unreadable| Failure {
        message: MadeFailure::of_landed_unreadable(what, &submitted.hash, unreadable.clone())
            .message,
        ..unreadable
    })
}

/// What a deposit of a repeat put into the escrow of a replica.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3MbToppedUp)]
pub struct ToppedUp {
    pub place: String,
    pub dseq: DecimalString,
    pub amount: Coin,
}

/// The bucket the command made. It is the bucket as the chain holds it after the transaction;
/// when the chain's record could not be read back it is what `x` sent, with the identifier of the
/// create's result, which carries no ref (`MsgCreateBucketResponse` has only the identifier), and
/// with the id `null` too when that result could not be read or carries no identifier.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbBucket)]
pub struct MadeBucket {
    /// The bucket's number on the chain; `null` when the result of the create could not be read or
    /// carries no identifier (the chain's identifiers begin at 1).
    pub id: Option<DecimalString>,
    /// The bucket's permanent identifier (XS-68), the letter `b` and 24 characters; `null` when
    /// the bucket could not be read back from the chain.
    pub r#ref: Option<String>,
    /// `<name>.<organization>` (XS-5), the name the bucket carries.
    pub address: String,
    /// The identity the bucket belongs to, e.g. `acme` or `acme/agent`.
    pub identity: String,
    pub custody: Custody,
    /// Whether the replicas must run in a TEE (XS-30).
    pub require_tee: bool,
    /// `new` for a bucket that could not be read back: the transaction just made it, and it has
    /// had no leader yet.
    pub state: BucketState,
    /// Whether the bucket belongs to the seller of its organization after a takeover (XS-57);
    /// `false` for a bucket that could not be read back, which the command has just made.
    pub stale: bool,
}

impl MadeBucket {
    fn of_chain(bucket: Bucket) -> Self {
        Self {
            id: Some(bucket.id),
            r#ref: Some(bucket.r#ref),
            address: bucket.address,
            identity: bucket.identity,
            custody: bucket.custody,
            require_tee: bucket.require_tee,
            state: bucket.state,
            stale: bucket.stale,
        }
    }

    /// The bucket as the command sent it to the chain, with the identifier the create gave, if
    /// it gave one.
    fn as_sent(plan: &Plan, id: Option<u64>) -> Self {
        Self {
            id: id.map(DecimalString::from),
            r#ref: None,
            address: plan.address.clone(),
            identity: plan.identity.clone(),
            custody: plan.custody,
            require_tee: plan.require_tee,
            state: BucketState::New,
            stale: false,
        }
    }
}

/// The bucket the chain made.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbResponse)]
pub struct Response {
    /// The bucket as the chain holds it after the transaction: address, ref, custody,
    /// `require_tee` and state; as `x` sent it when the read of the chain's record failed.
    pub bucket: MadeBucket,
    /// The copies a committed write lies on at least (XS-75), as the chain holds it; as `x` sent
    /// it when the read of the chain's record failed.
    pub min_copies: u32,
    /// The swap that came first, when the plan had one: the hosting account lacked ACT; `null` on a
    /// repeat that did not swap, and on one whose swap did not execute: the module cancelled it,
    /// or it did not settle within the wait, or its outcome is not known. A swap that executed and
    /// gave less than the steps take is shown.
    pub swap: Option<SwapDone>,
    /// The transaction that created the bucket; `null` on a repeat that did not create it, when a
    /// block took it but what the node answered for it cannot be read, or when its numbers cannot be
    /// shown; `failure` then says which.
    pub transaction: Option<Transaction>,
    /// The deposits a repeat made into the escrows of the replicas it holds, in order: the target
    /// of `--prepay` less the funds each stored (decision E1); empty when none was needed.
    pub topped_up: Vec<ToppedUp>,
    /// The replicas' deployments that are on the chain, the primary first, each with its state,
    /// the provider of its lease, the state of its replica and whether it is the bucket's primary.
    pub replicas: Vec<MadeReplica>,
    /// The replicas that got no usable bid in time and whose deployments `x` closed, each listed
    /// once its close went through. A replica whose close failed or is unknown is not listed: its
    /// deployment is in `replicas`, `open` or `unknown`, with no lease, and `failure` says why.
    pub missing_bids: Vec<MissingBid>,
    /// The transactions of the replicas, in order: the deployments, the closes, the leases, the
    /// declarations and the update with the primary.
    pub replica_transactions: Vec<Transaction>,
    /// Why the answer is not whole, when the bucket exists and something failed after it. Only
    /// the first of these that failed is given: the swap of a repeat, which stopped after it was
    /// sent (`swap_cancelled`, `swap_fell_short`, `swap_not_settled`, or a transaction whose
    /// outcome is not known), so that no step began; a step of the replicas; the answer for the
    /// create when it cannot be read (what the node answered for the transaction: its data,
    /// height or gas; or a result with no bucket identifier), so that no step began; the read of
    /// the bucket; the transaction's numbers that cannot be shown. `null` otherwise. What the
    /// chain holds is in the fields above.
    pub failure: Option<MadeFailure>,
    /// Set while the replicas are not all declared and voting and the primary is not set;
    /// `null` when the command finished.
    pub unfinished: Option<Unfinished>,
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
        _ => unknown_with_its_hash(error).into(),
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

/// Makes a bucket, or completes the one an earlier call of the same request left unfinished: the
/// plan is the plan query's, and a plan that changed since the person saw it is `plan_changed`
/// before anything is signed. The plan reads the chain's state, so the command does only the steps
/// the chain does not hold yet, and a repeat of a finished `mb` sends nothing. The hosting account of the organization pays
/// (XS-59): `MsgCreateBucket` runs through `MsgHostingExec` (ID-74), and the acting key signs it
/// through the call's signer; it is simulated first when no swap precedes it, so a refusal of the
/// chain leaves nothing behind, and after the swap otherwise, the plan's checks standing before it.
/// A swap of `uakt` for `uact` goes first when the plan has one, sent directly by the
/// organization's active key (BU-30), and is waited for until the module settles it: at an epoch
/// block, possibly many blocks later; a swap no check of the plan refused can still fall short,
/// which is `swap_fell_short`. A swap the module cancels, a mint below its
/// minimum for one, is `swap_cancelled`, and the coins are back. A swap an earlier call sent and
/// the module has not settled is waited for first, and its ACT counts as held: the command never
/// swaps a second time for ACT a swap that waits will give. After the waits it reads the balance
/// again and swaps what the account then lacks of what the steps take, at most the ceiling the
/// plan bound, or nothing when it lacks nothing.
///
/// Once the bucket exists the command makes its replicas, and whatever stops it is an answer, not
/// an error: for each replica a deployment of the fixed group, named after its place; the bids,
/// waited for at most `bid_wait`; a lease for each bid taken, and a close for a deployment that got
/// none; then, when every replica has its lease, the declarations of all of them in one
/// `MsgHostingExec`; the primary, set by a `MsgUpdateBucket` that the active key of the bucket's
/// identity signs, itself or through its `authz` grant, since the keeper takes no other signer
/// (it has no compare-and-set, so a manager's update that lands between the read of the bucket's
/// settings and its send is overwritten); and the wait for the votes of the replicas, at most
/// `vote_wait`. The answer's `unfinished` says what is left: a step that failed, a replica that
/// got no bid, a replica that has not voted, and for custody `owner` the first epoch key from the
/// vault, which a later step makes. Repeating the command completes all but the last.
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
        create_simulated,
        quota_bytes,
        max_price,
        replica_deposit,
        replica_estimates,
        top_up_batches,
        held,
        to_do,
        pending,
    } = planned;
    // The grant is needed by the steps of the hosting account that are left, and by no other.
    if plan.hosting.grant == GrantState::Missing && to_do.hosted() {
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
    // A swap that fails after it was broadcast, on a repeat: the bucket exists, so the answer says
    // what the chain holds and why the steps stopped.
    let mut stopped = None;
    // The swaps an earlier call left pending are waited for first: the ACT they give is counted
    // by the plan, so no swap is made again for it.
    if !pending.is_empty() {
        match wait_for_pending_swaps(
            &reading,
            &plan.funding,
            &plan.hosting,
            &pending,
            swap.is_some(),
        )
        .await
        {
            Ok(()) => {}
            Err(stop) if stop.after_broadcast && held.bucket.is_some() => {
                stopped = Some(MadeFailure::of(swap_refusal(stop.failed)));
            }
            Err(stop) => return Err(swap_refusal(stop.failed)),
        }
    }
    if let (Some(swap), Some(swap_plan), None) = (&swap, &plan.funding.swap, &stopped) {
        let attempt = Swapping {
            ports,
            reading: &reading,
            funding: &plan.funding,
            hosting: &plan.hosting,
            signers: &signers,
            swap: swap.clone(),
            ceiling: &swap_plan.burn_ceiling,
            after_pending: !pending.is_empty(),
        }
        .run()
        .await;
        match attempt {
            Ok(done) => swapped = done,
            Err(Stop {
                failed,
                after_broadcast: true,
                settled,
                unshown,
            }) if held.bucket.is_some() => {
                swapped = settled.map(|settled| *settled);
                let refusal = MadeFailure::of(swap_refusal(failed));
                // A swap on the chain whose answer cannot be shown is named beside why it
                // stopped, with the code of the stop.
                stopped = Some(match unshown {
                    Some(unreadable) => MadeFailure::of_failure(*unreadable).then(refusal),
                    None => refusal,
                });
            }
            Err(stop) => return Err(swap_refusal(stop.failed)),
        }
    }

    // The bucket of a repeat is on the chain already: no create is simulated or sent.
    let (transaction, created): (
        Result<Option<Transaction>, MadeFailure>,
        Result<u64, Failure>,
    ) = match &held.bucket {
        Some(record) => (Ok(None), Ok(record.bucket.id)),
        None => {
            make_bucket(&MakeBucket {
                ports,
                reading: &reading,
                plan: &plan,
                signers: &signers,
                create,
                simulated: create_simulated.as_ref(),
                estimates: &replica_estimates,
                swapped: swapped.as_ref(),
            })
            .await?
        }
    };
    let bucket_id = created.as_ref().ok().copied();
    // The steps of the replicas need nothing but the identifier; with none, none begins, and
    // after a swap that stopped on a repeat none begins either.
    let replicas = match (created, stopped) {
        (Ok(_), Some(refused)) => Progress::of(&held).finish(Some(refused)),
        (Ok(bucket_id), None) => {
            Sending {
                ports,
                reading: &reading,
                plan: &plan,
                signers: &signers,
                estimates: &replica_estimates,
                bucket_id,
                quota_bytes,
                max_price,
                deposit: &replica_deposit,
                top_ups: &top_up_batches,
                to_do: &to_do,
                held: &held,
            }
            .make()
            .await
        }
        (Err(failure), _) => Replicas {
            made: Vec::new(),
            missing: Vec::new(),
            transactions: Vec::new(),
            topped_up: Vec::new(),
            failure: Some(MadeFailure::of(failure)),
            votes_missing: false,
        },
    };
    // The bucket is read last, so that nothing it fails at can cost the replicas.
    let read = match bucket_id {
        Some(id) => Some(read_back(&reading, id).await),
        None => None,
    };
    let (bucket, min_copies, unread) = match read {
        Some(Ok((bucket, min_copies))) => (bucket, min_copies, None),
        Some(Err(failure)) => (
            MadeBucket::as_sent(&plan, bucket_id),
            plan.min_copies,
            Some(MadeFailure::of(failure)),
        ),
        None => (MadeBucket::as_sent(&plan, None), plan.min_copies, None),
    };
    let (transaction, unshown) = match transaction {
        Ok(transaction) => (transaction, None),
        Err(failure) => (None, Some(failure)),
    };
    // What is unfinished comes in the order the steps do: a step that failed, a bid that is
    // missing, a replica that does not vote, and last the key an owner's bucket has not got
    // from the vault yet (XS-56).
    let steps_failed = replicas.failure.is_some();
    let key_missing = plan.custody == Custody::Owner;
    let unfinished = match (
        steps_failed,
        replicas.missing.is_empty(),
        replicas.votes_missing,
        key_missing,
    ) {
        (true, _, _, _) => Some((REPLICA_STEPS_INTERRUPTED, CompletedBy::RepeatingTheCommand)),
        (false, false, _, _) => Some((REPLICA_BID_MISSING, CompletedBy::RepeatingTheCommand)),
        (false, true, true, _) => Some((REPLICAS_NOT_VOTING, CompletedBy::RepeatingTheCommand)),
        // The step of the first rotation is not built, so nothing completes it yet.
        (false, true, false, true) => Some((BUCKET_KEY_MISSING, CompletedBy::Nothing)),
        (false, true, false, false) => None,
    };

    // The create is the earliest failure; a later step's or the read-back's does not hide the
    // transaction it names: the answer keeps both, as rb's does for its delete.
    let failure = match (unshown, replicas.failure.or(unread)) {
        (Some(create), Some(later)) => Some(create.then(later)),
        (create, later) => create.or(later),
    };

    Ok(Response {
        bucket,
        min_copies,
        swap: swapped,
        transaction,
        unfinished: unfinished.map(|(code, by)| code.unfinished(by)),
        topped_up: replicas.topped_up,
        replicas: replicas.made,
        missing_bids: replicas.missing,
        replica_transactions: replicas.transactions,
        failure,
    })
}

/// What the creation of the bucket needs.
struct MakeBucket<'a> {
    ports: &'a S3Ports,
    reading: &'a ChainRead,
    plan: &'a Plan,
    signers: &'a [KeyLabel],
    create: TxMessage,
    simulated: Option<&'a Estimate>,
    estimates: &'a ReplicaEstimates,
    swapped: Option<&'a SwapDone>,
}

/// The creation of the bucket: simulated first when the plan could not, then sent. What fails after
/// a create that a block took is part of the answer, not an error: the bucket exists. That holds
/// when the transaction answered (`Ok`) and for a create a block took with code 0 whose answer
/// cannot be read (D1), which has no identifier to make replicas of and no numbers to show. Any
/// other failure is an error: nothing proves a block took the create.
async fn make_bucket(
    make: &MakeBucket<'_>,
) -> Result<
    (
        Result<Option<Transaction>, MadeFailure>,
        Result<u64, Failure>,
    ),
    Refused<Error>,
> {
    let MakeBucket {
        ports,
        reading,
        plan,
        signers,
        create,
        simulated,
        estimates,
        swapped,
    } = make;
    // The create is simulated right before it is signed, and signs the gas of that simulation
    // times the adjustment, not more than the plan's bound (G2, `steps::estimate_to_sign`): gas
    // above the bound means the fee the plan showed does not cover it, and the key signs nothing.
    let bound = estimates.bound(Step::CreateBucket);
    let signed = match simulated {
        Some(simulated) => reading
            .estimate_at_most(Estimate::clone(simulated), bound)
            .map_err(|failure| Unsigned::Refused(ChainError::from(failure))),
        None => estimate_to_sign(reading, signers, bound, create).await,
    };
    let to_sign = match signed {
        Ok(estimate) => estimate,
        Err(Unsigned::Refused(error)) => {
            return Err(refusal_after(error, &plan.address, *swapped));
        }
        Err(Unsigned::OverExpected { gas, expected }) => {
            return Err(Error::CreateGasOverExpected {
                address: plan.address.clone(),
                gas,
                expected,
            }
            .into());
        }
    };
    let submitted = ports
        .chain
        .submit(signers, vec![create.clone()], &to_sign)
        .await;

    Ok(match submitted {
        Ok(submitted) => (
            // The bucket exists from here; a number of its answer over 2^53 is part of the answer,
            // which names the transaction.
            submitted.transaction().map(Some).map_err(|unreadable| {
                MadeFailure::of_landed_unreadable(
                    "the creation of the bucket",
                    &submitted.hash,
                    unreadable,
                )
            }),
            plan.hosting
                .results(&submitted, 0)
                .and_then(|results| decode::<MsgCreateBucketResponse>(&results, 0))
                .and_then(refuse_no_identifier)
                .map(|created| created.bucket_id),
        ),
        Err(ChainError::OutcomeUnknown {
            hash,
            failure,
            included: true,
        }) => {
            // The bucket exists from here, though the node's answer for it cannot be read.
            let failure = Failure {
                message: format!("{} (the transaction {hash} is in a block)", failure.message),
                ..failure
            };

            (Err(MadeFailure::of_failure(failure.clone())), Err(failure))
        }
        Err(error) => return Err(refusal_after(error, &plan.address, *swapped)),
    })
}

/// The bucket the chain holds under `bucket_id` after the create, and its `min_copies`: one read.
/// A read that failed transiently is tried again by the network port, so the router writes no
/// retry loop; a read that still fails is the answer's `failure`.
async fn read_back(reading: &ChainRead, bucket_id: u64) -> Result<(MadeBucket, u32), Failure> {
    let (record, owner) = read_once(reading, bucket_id).await?;

    Ok((
        MadeBucket::of_chain(Bucket::of_chain(&record, &owner)?),
        record.bucket.min_copies,
    ))
}

async fn read_once(
    reading: &ChainRead,
    bucket_id: u64,
) -> Result<(BucketRecord, Identity), Failure> {
    let record = bucket(reading, bucket_id)
        .await
        .map_err(Failure::from)?
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain has no bucket of the identifier it just gave")
        })?;
    let owner = identity_of(reading, record.bucket.identity_id).await?;

    Ok((record, owner))
}

/// The result of a create that carries an identifier: the chain's identifiers begin at 1
/// (`FirstBucketID`), so 0 is what an empty result decodes to, and no identifier.
fn refuse_no_identifier(
    created: MsgCreateBucketResponse,
) -> Result<MsgCreateBucketResponse, Failure> {
    if created.bucket_id < 1 {
        return Err(NODE_ANSWER_UNREADABLE
            .failure("the result of the create carries no bucket identifier (it is 0)"));
    }

    Ok(created)
}

/// The response `index` of the inner messages of a hosting exec, as `M`.
pub(crate) fn decode<M: prost::Message + Default>(
    results: &[Vec<u8>],
    index: usize,
) -> Result<M, Failure> {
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

/// What the command needs to make the replicas of the bucket it made.
struct Sending<'a> {
    ports: &'a S3Ports,
    reading: &'a ChainRead,
    plan: &'a Plan,
    signers: &'a [KeyLabel],
    estimates: &'a ReplicaEstimates,
    bucket_id: u64,
    quota_bytes: u64,
    max_price: MaxPrice,
    deposit: &'a ChainCoin,
    /// The deposits into the escrows of the replicas the chain holds, which a repeat makes first.
    top_ups: &'a [TopUpBatch],
    /// What is left to do, and what the chain held when the plan was made.
    to_do: &'a ToDo,
    held: &'a Held,
}

/// What came of the replicas: a deployment each, the provider each leased, the ones that got no
/// bid, and the failure that stopped the steps, if one did.
struct Replicas {
    made: Vec<MadeReplica>,
    missing: Vec<MissingBid>,
    transactions: Vec<Transaction>,
    /// The deposits into the escrows that were made, in order.
    topped_up: Vec<ToppedUp>,
    failure: Option<MadeFailure>,
    /// A declared replica had not voted when the wait ended.
    votes_missing: bool,
}

/// What the steps have made so far: the command answers with it whatever stops them. It starts
/// from what the chain held, place by place.
#[derive(Default)]
struct Progress {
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
    fn of(held: &Held) -> Self {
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

    fn finish(self, failure: Option<MadeFailure>) -> Replicas {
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
    refused: Box<Refused<Error>>,
    /// The transaction was broadcast and its outcome is unknown.
    outcome_unknown: bool,
    /// The simulation of the transaction was refused because a deployment of that sequence
    /// exists already: nothing was signed.
    deployment_exists: bool,
}

impl<E: Into<Refused<Error>>> From<E> for StepFailure {
    fn from(error: E) -> Self {
        Self {
            refused: Box::new(error.into()),
            outcome_unknown: false,
            deployment_exists: false,
        }
    }
}

/// The failure of a transaction, and for one whose outcome is unknown the hash of the transaction
/// that may be in a block, which a person needs to look it up: some failures carry it in their
/// message already.
pub(crate) fn unknown_with_its_hash(error: ChainError) -> Failure {
    match error {
        ChainError::OutcomeUnknown { hash, failure, .. } if !failure.message.contains(&hash) => {
            Failure {
                message: format!(
                    "{} (the transaction {hash} may be on the chain)",
                    failure.message
                ),
                ..failure
            }
        }
        error => Failure::from(error),
    }
}

impl Sending<'_> {
    /// One `MsgHostingExec` of `inner`.
    async fn send_hosted(&self, step: Step, inner: &[TxMessage]) -> Result<Submitted, StepFailure> {
        self.send(step, self.plan.hosting.exec(inner)).await
    }

    /// One `MsgHostingExec` of the close of a deployment, bound by what the plan assumed for it:
    /// `expected`, which follows the entries of its escrow.
    async fn send_close(
        &self,
        step: Step,
        expected: u64,
        inner: &[TxMessage],
    ) -> Result<Submitted, StepFailure> {
        self.send_bounded(step, expected, self.plan.hosting.exec(inner))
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
                    return Err(Error::ReplicasGasOverExpected {
                        step: step.text().to_owned(),
                        address: self.plan.address.clone(),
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
    async fn make(&self) -> Replicas {
        let mut progress = Progress::of(self.held);
        let failure = match self.run(&mut progress).await {
            Ok(()) => None,
            Err(refused) => Some(MadeFailure::of(refused)),
        };

        progress.finish(failure)
    }

    /// The provider each place wants a bid from.
    fn wanted(&self) -> Vec<Wanted> {
        let except = self.plan.primary.provider.clone().unwrap_or_default();

        std::iter::once(Wanted::Named(except.clone()))
            .chain(
                self.plan
                    .backups
                    .iter()
                    .map(|backup| match &backup.provider {
                        Some(named) => Wanted::Named(named.clone()),
                        None => Wanted::Cheapest {
                            except: except.clone(),
                        },
                    }),
            )
            .collect()
    }

    async fn run(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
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
    async fn top_up(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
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
                .send(batch.bound, self.plan.hosting.exec(&batch.messages))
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
                    return Err(Error::ReplicasGasOverExpected {
                        step: ManagerStep::DepositEscrows.text().to_owned(),
                        address: self.plan.address.clone(),
                        gas,
                        expected,
                    }
                    .into());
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
    async fn close_paused(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
        let owner = self.plan.hosting.account.as_str();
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
    async fn deploy(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
        if self.to_do.deploy.is_empty() {
            return Ok(());
        }
        let owner = self.plan.hosting.account.as_str();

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
                        return Err(Error::ReplicaBlockMissing {
                            height,
                            seconds: self.reading.limits().block_wait.as_secs(),
                        }
                        .into());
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
    ) -> Result<(Vec<(usize, u64, Bid)>, Vec<(usize, u64, MissingBid)>), Refused<Error>> {
        if self.to_do.bid.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let owner_address = Address::parse(&self.plan.hosting.account).map_err(|problem| {
            NODE_ANSWER_UNREADABLE.failure(format!("the hosting account: {problem}"))
        })?;
        let wanted = self.wanted();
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
    ) -> Result<(), Refused<Error>> {
        let owner = self.plan.hosting.account.as_str();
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
    async fn declare_and_set_primary(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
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
                        &self.plan.hosting.account,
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
    async fn set_primary(&self, progress: &mut Progress) -> Result<(), Refused<Error>> {
        let held = bucket(self.reading, self.bucket_id)
            .await
            .map_err(Failure::from)?
            .ok_or_else(|| {
                NODE_ANSWER_UNREADABLE.failure("the chain has no bucket of the identifier it gave")
            })?
            .bucket;
        let signer = self.plan.bucket_update.as_ref().ok_or_else(|| {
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
