use aura_chain_sdk::aura::bme::v1::MsgMintAct;
use aura_chain_sdk::aura::identity::v1::{
    Custody as ChainCustody, Identity, IdentityStatus, QueryIdentityByNameRequest,
};
use aura_chain_sdk::aura::xs3::v1::{MsgCreateBucket, MsgUpdateBucket};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use std::time::Duration;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, DecimalString, Failure, SafeInteger};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::bme::PendingSwap;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::grants::hosting_exec_type_url;
use x_ports::chain::identity::{
    IDENTITY_BY_NAME, IDENTITY_NOT_FOUND, hosting_account, identity_acting_as, organization_id,
    valid_attestation_kinds,
};
use x_ports::chain::market::params as market_params;
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::params;
use x_ports::chain::{ChainError, ChainLimits, ChainRead, Estimate, TxMessage};
use x_ports::clock::UnixTime;
use xs3_format::{ADDRESS_MAX_LENGTH, BUCKET_NAME_MAX_LENGTH, BucketTarget};

use crate::bucket::{Custody, ReplicaMode, coin_of, identity_of};
use crate::continuation::{
    DeploymentStatus, Done, Held, Places, Request as BucketRequest, ToDo, bucket_of_request,
};
use crate::escrow::{self, Entries, Stored};
use crate::funding::{
    Payments, ReplicaDeposit, TopUp, TopUpBatch, refunds_of_paused, replica_costs,
    replica_escrow_deposit, reserve_ceiling_of, top_ups_of,
};
use crate::gas::{MINT_ACT_GAS, ManagerStep, Path, Step, batches};
use crate::hosting::{GrantState, Hosting};
use crate::manager::{Allowed, Manager};
use crate::period::Period;
use crate::placement::{
    ChosenBy, Placement, parse_backup, primary_of, refuse_a_provider_that_cannot_bid,
};
use crate::ports::S3PortsRead;
use crate::price::MaxPrice;
use crate::quota;
use crate::reference::bucket_target;
use crate::replica::{DeploymentPlan, MAX_REPLICAS, MIN_RECLAMATION_WINDOW};
pub use crate::routes::_command::mb::{Error, Request, RequireTee};
/// The plan shares the request and the errors of its command.
use crate::routes::_command::mb::{refusal_of, swap_refusal};
use crate::steps::{Assumed, G2_NOTE, ReplicaEstimates};
use crate::swap::{ACT, AKT, PRICE_THRESHOLD_BPS};
use crate::swapping::{
    Covered, Funding, PendingSwapPlan, SwapPlan, akt_coin, cover, decimal_of, quote,
};

/// What the providers of a bucket see (XS-29), printed by every plan.
const FILE_NAMES_NOTE: &str = "the storage providers of this bucket see file names, sizes and \
    times; contents and user metadata are encrypted.";

/// The risk of a bucket whose key also goes to instances without a TEE (XS-30).
const REQUIRE_TEE_FALSE_WARNING: &str = "require_tee false gives the bucket key also to service \
    instances without a TEE; the provider hosting such an instance can read its memory, and with \
    it the keys of this bucket and every file they open, past and future, until the bucket is \
    rotated and the instance's keys are replaced.";

/// The attestation of an identity whose vault the operator can take (ID-53, ID-54).
const ASSISTED_KIND: &str = "security.assisted";

/// The address and what the chain checks of its length (XS-5).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3AddressBoundary)]
pub struct AddressBoundary {
    /// The characters of the address, with its dot.
    pub characters: u32,
    /// The most S3 allows: 63.
    pub limit: u32,
    /// How many characters the organization leaves for the name, at most 32.
    pub room_for_name: u32,
}

/// The capacity of each replica.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Quota)]
pub struct Quota {
    pub bytes: DecimalString,
    /// The bytes in the largest unit that holds them whole, e.g. `10 GiB`.
    pub text: String,
}

/// A risk the person confirms by confirming the plan.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Warning)]
pub struct Warning {
    /// `require_tee_false` (XS-30), `assisted_identity` (XS-30), `no_backups` (XS-75) or
    /// `escrow_ran_dry`.
    pub code: String,
    pub text: String,
}

/// The prepay of the escrow of each replica's deployment (the owner's decision E1): its deposit
/// at `MsgCreateDeployment` is `--max-price` times the blocks of the period, at least the chain's
/// minimum.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbPrepay)]
pub struct Prepay {
    /// The period as written, e.g. `30d`.
    pub period: String,
    /// Its blocks at 6 s a block (14 400 a day).
    pub blocks: DecimalString,
    /// `--max-price` times the blocks, rounded up to a whole unit: what the escrow would hold if
    /// every block cost the ceiling.
    pub ceiling: Coin,
    /// The least deposit of a deployment, from the params of `x/deployment`.
    pub minimum: Coin,
    /// What each deployment's escrow is paid: the ceiling, or the minimum when that is more.
    pub deposit: Coin,
    pub raised_to_minimum: bool,
}

/// What a transaction of the command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3MbTransactionKind)]
#[serde(rename_all = "snake_case")]
pub enum TransactionKind {
    /// The swap of AKT for ACT.
    Swap,
    /// The creation of the bucket.
    Create,
    /// The deposits into the escrows of the replicas a repeat holds, in one `MsgHostingExec` of at
    /// most 16 (decision E1).
    DepositEscrows,
    /// The deployments of every replica, in one `MsgHostingExec`.
    CreateDeployments,
    /// The lease of one replica's bid, in a `MsgHostingExec` of its own.
    CreateLease,
    /// The close of the deployment of one replica that got no bid, in a `MsgHostingExec` of its
    /// own.
    CloseDeployment,
    /// The declarations of every replica, in one `MsgHostingExec`.
    DeclareReplicas,
    /// `MsgUpdateBucket` with the primary, a plain transaction that the active key of the bucket's
    /// identity signs, itself or through its grant; it comes right after the declarations.
    UpdateBucket,
}

/// A transaction the command signs: what it does, the gas it asks for and the fee it pays, which
/// the command signs as the plan shows (the one function of every plan).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbTransaction)]
pub struct PlannedTransaction {
    pub what: TransactionKind,
    /// The most gas the transaction asks for, an upper bound: the step's bound
    /// ([`Step::expected_gas`], the chain's measurement times 1.5). The command simulates the
    /// transaction right before it signs and signs the gas of that simulation times the network's
    /// adjustment, but not more than the bound (decision G2 of `lead`).
    pub gas: SafeInteger,
    /// The most the fee is, an upper bound: the fee of that gas. The command signs the fee of the
    /// gas it signs.
    pub fee: Coin,
    /// Whether the gas is the plan's assumption ([`Step::expected_gas`]), which is the most the
    /// transaction asks, and not a simulation: always, for the plan holds the bound and not the
    /// result of a simulation.
    pub gas_assumed: bool,
    /// Whether the transaction is sent only if a provider that was named does not bid, or the
    /// default backup finds no bid. Its fee counts in the worst case of the signer's check.
    pub conditional: bool,
    /// The replica a lease or a close is for, 0 for the primary; `null` for the others.
    pub replica: Option<u32>,
}

/// What creating the bucket does and costs, as far as the chain's reads say.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbPlan)]
pub struct Response {
    /// Creating a bucket takes a deposit and reserves, so it asks the person first.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` (XS-5), the name the bucket will carry.
    pub address: String,
    pub address_boundary: AddressBoundary,
    /// The identity the bucket belongs to, e.g. `acme/xyz`.
    pub identity: String,
    pub custody: Custody,
    pub require_tee: bool,
    pub quota: Quota,
    pub min_copies: u32,
    /// What the chain holds already, from the bucket's name: the bucket, and for each place its
    /// deployment, lease and replica. The transactions below are what is left; a bucket whose
    /// every place is whole has none.
    pub done: Done,
    /// What the hosting account pays in ACT and the swap that makes up what it lacks.
    pub funding: Funding,
    /// The prepay of each replica's escrow.
    pub prepay: Prepay,
    /// The top-up of the escrow of each replica the chain holds a lease for: empty while the
    /// bucket is to be made.
    pub top_ups: Vec<TopUp>,
    /// The transactions of the command, in order, with their gas and fee.
    pub transactions: Vec<PlannedTransaction>,
    /// What the hosting account pays for the bucket itself, in AKT (`uakt`), the only
    /// denomination of the module's deposit (C-3).
    pub deposit: Coin,
    /// The most each replica's group costs a block, `--max-price`.
    pub max_price: String,
    /// `OrderMaxBids` of the market, which the gas of a lease and of a close follows.
    pub order_max_bids: SafeInteger,
    /// The block's gas limit of the consensus params; `null` when there is none (-1).
    pub block_max_gas: Option<DecimalString>,
    /// The longest the command may run: the sum of the host's waits for the transactions, the
    /// swap, the bids and the votes that are left. A grant the command needs must outlast it.
    pub longest_run_seconds: SafeInteger,
    /// The primary replica, `sync` always (XS-75).
    pub primary: Placement,
    /// The backups; none for `--no-backups`.
    pub backups: Vec<Placement>,
    pub hosting: Hosting,
    /// Who signs the `MsgUpdateBucket` that sets the primary, and how it is sent: the active key of
    /// the bucket's identity signs it, itself or through its `authz` grant (XS-41); `null` when the
    /// bucket has its primary already, so that no update is left to send.
    pub bucket_update: Option<Manager>,
    /// What the providers see (XS-29).
    pub note: String,
    pub warnings: Vec<Warning>,
}

/// The identity of a name, or `identity_not_found`.
async fn identity_named(chain: &ChainRead, name: &str) -> Result<Identity, Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: name.to_owned(),
    };
    let found = match chain.query(IDENTITY_BY_NAME, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal))
            if refusal.is_not_found() || refusal.registered_in(&[IDENTITY_NOT_FOUND]).is_some() =>
        {
            return Err(Error::IdentityNotFound {
                identity: name.to_owned(),
            }
            .into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };

    Ok(found
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?)
}

/// The providers the person named, before the chain is asked: the primary and each backup.
struct Named {
    primary: Option<Address>,
    backups: Vec<(Address, ReplicaMode)>,
}

fn named(request: &Request) -> Result<Named, Refused<Error>> {
    let invalid = |reason: String| Error::ProviderInvalid { reason };
    let primary = request
        .primary
        .as_deref()
        .map(|text| {
            Address::parse(text).map_err(|problem| invalid(format!("--primary: {problem}")))
        })
        .transpose()?;
    let backups = request
        .backup
        .iter()
        .map(|text| parse_backup(text).map_err(invalid))
        .collect::<Result<Vec<_>, _>>()?;
    // The chain takes only SYNC replicas in stage 1a (`ValidateReplicaMode`, XS-75).
    if let Some((provider, mode)) = backups.iter().find(|(_, mode)| *mode != ReplicaMode::Sync) {
        return Err(Error::BackupModeUnsupported {
            provider: provider.to_string(),
            mode: match mode {
                ReplicaMode::Sync => "sync",
                ReplicaMode::Async => "async",
            }
            .to_owned(),
        }
        .into());
    }
    // The primary, and the backups named or the one default: no bucket has more than
    // `MaxActiveReplicas` (XS-9), which also keeps the batch of deployments under the 16 messages
    // of ID-74.
    let backup_count = match (request.no_backups, backups.len()) {
        (true, _) => 0,
        (false, 0) => 1,
        (false, named) => named,
    };
    if 1 + backup_count > MAX_REPLICAS {
        return Err(Error::ReplicasTooMany {
            count: 1 + backup_count,
            backups: backup_count,
            most: MAX_REPLICAS,
        }
        .into());
    }

    Ok(Named { primary, backups })
}

/// The backups of the plan: those named, none for `--no-backups`, otherwise one `sync` backup
/// whose provider the cheapest bid decides.
fn backups_of(request: &Request, named: &Named, deployment: &DeploymentPlan) -> Vec<Placement> {
    if request.no_backups {
        return Vec::new();
    }
    if request.backup.is_empty() {
        return vec![Placement {
            provider: None,
            mode: ReplicaMode::Sync,
            chosen_by: ChosenBy::CheapestBid,
            deployment: deployment.clone(),
        }];
    }

    named
        .backups
        .iter()
        .map(|(provider, mode)| Placement {
            provider: Some(provider.to_string()),
            mode: *mode,
            chosen_by: ChosenBy::Flag,
            deployment: deployment.clone(),
        })
        .collect()
}

fn describe(placement: &Placement) -> String {
    match &placement.provider {
        Some(provider) => format!("at the provider {provider}"),
        None => "at the provider of the cheapest bid of another provider with the attribute \
                 capabilities/aura/xs3 (the plan does not read the bids)"
            .to_owned(),
    }
}

/// What the plan and its command share: the plan the person sees, the messages it shows and the
/// estimates of the fees it shows, which the command signs.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgCreateBucket,
    pub swap: Option<MsgMintAct>,
    /// The simulation of the create the plan made when it could (no swap before it, the grant in
    /// place): the command signs its gas times the adjustment, not more than the bound, as the
    /// plan and the command are one call (G2).
    pub create_simulated: Option<Estimate>,
    pub quota_bytes: u64,
    pub max_price: MaxPrice,
    /// The deposit of each replica's deployment, the chain's least.
    pub replica_deposit: ChainCoin,
    /// The estimates of the create and of the transactions of the replicas, at the gas of
    /// [`Step::expected_gas`] by each one's path, for the number of replicas.
    pub replica_estimates: ReplicaEstimates,
    /// The deposits of a repeat into the escrows it holds, batched: sent before the other steps.
    pub top_up_batches: Vec<TopUpBatch>,
    /// What the chain holds of the bucket's places, and what is left to do.
    pub held: Held,
    pub to_do: ToDo,
    /// The swaps that wait for their epoch block, which the command waits for first.
    pub pending: Vec<PendingSwap>,
}

/// The longest the command may run, the sum of the host's waits for the steps left: the wait for
/// each of the `pending` swaps that wait (they are waited for one after the other), the swap and
/// the wait for its epoch, a block for each transaction (the batches of top-ups, `deposits`,
/// among them), the wait for the bids and the wait for the votes.
fn longest_run(
    limits: ChainLimits,
    to_do: &ToDo,
    deposits: usize,
    swaps: bool,
    pending: usize,
) -> Duration {
    // A place sends a lease or a close, never both. The deployments may collide with another
    // batch of the hosting account, and then the command waits for a block above the height they
    // were made at, at most a block wait (`wait_for_height_above`), before it sends another batch.
    let deploying = u32::from(!to_do.deploy.is_empty());
    let transactions = u32::from(swaps)
        + u32::try_from(deposits).unwrap_or(u32::MAX)
        + u32::from(to_do.create)
        + u32::try_from(to_do.close.len()).unwrap_or(u32::MAX)
        + 2 * deploying
        + u32::try_from(to_do.bid.len()).unwrap_or(u32::MAX)
        + u32::from(!to_do.declare.is_empty())
        + u32::from(to_do.primary);
    let waits = [
        (swaps, limits.swap_wait),
        (!to_do.bid.is_empty(), limits.bid_wait),
        (to_do.votes, limits.vote_wait),
    ];

    limits.block_wait * transactions
        + limits.swap_wait * u32::try_from(pending).unwrap_or(u32::MAX)
        + waits
            .into_iter()
            .filter_map(|(waited, wait)| waited.then_some(wait))
            .sum::<Duration>()
}

/// Refuses the plan when a grant the steps left need ends before `longest` has passed from the
/// chain's last block: the hosting grant when a step of the hosting account is left, and the grant
/// of `MsgUpdateBucket` when the primary is to be set through one.
async fn refuse_grants_that_end_too_soon(
    chain: &ChainRead,
    longest: Duration,
    to_do: &ToDo,
    hosting: &Hosting,
    update: Option<&Manager>,
    key: Address,
) -> Result<(), Refused<Error>> {
    let needed = [
        (
            to_do.hosted() && hosting.grant == GrantState::Present,
            hosting_exec_type_url(),
            hosting.signer.clone(),
            hosting.grantee().clone(),
            hosting.grant_expires(),
        ),
        (
            to_do.primary && update.is_some_and(|update| update.path() == Path::Exec),
            MsgUpdateBucket::type_url(),
            update
                .map(|update| update.signer.clone())
                .unwrap_or_default(),
            key,
            update.and_then(Manager::grant_expires),
        ),
    ];
    for (needs, grant, granter, grantee, expires) in needed {
        // The chain's time is read only when a grant that ends is needed.
        let Some(expires) = expires.filter(|_| needs) else {
            continue;
        };
        let now = chain.last_block_time().await?;
        let until = UnixTime {
            seconds: now
                .seconds
                .saturating_add(i64::try_from(longest.as_secs()).unwrap_or(i64::MAX)),
            nanoseconds: now.nanoseconds,
        };
        if expires <= until {
            return Err(Error::GrantExpiresTooSoon {
                grant: format!("{grant} from {granter} to {grantee}"),
                expires: expires.to_string(),
                until: until.to_string(),
                run: longest.as_secs(),
            }
            .into());
        }
    }

    Ok(())
}

/// The plan of `s3 mb`, the one function of the plan query and of its command: every flag
/// resolved, the address checked against the limit of S3, what the chain says of the name, the
/// identity, the organization's hosting account and the grant that opens it to the acting key. It
/// reads what the replicas cost (the deployments' least deposit, the grace reserve, the market's
/// `OrderMaxBids` and bounds of a reclamation window, the block's gas limit) and which providers
/// can bid on them, and refuses what the chain would refuse before anything is signed. The bids
/// that choose a default backup come only after the deployments, so the plan does not name that
/// provider.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    // What the request says by itself, before the chain is asked.
    let address = match bucket_target(&request.bucket)? {
        BucketTarget::Address(address) => address,
        BucketTarget::Ref(reference) => {
            return Err(Error::BucketNameRequired {
                reason: format!(
                    "{reference} is a ref, which names a bucket that exists: a new bucket is \
                     written `xs3://<name>.<organization>`, e.g. `xs3://docs.acme`"
                ),
            }
            .into());
        }
    };
    let quota_bytes =
        quota::parse(&request.quota).map_err(|reason| Error::QuotaInvalid { reason })?;
    let max_price =
        MaxPrice::parse(&request.max_price).map_err(|reason| Error::MaxPriceInvalid { reason })?;
    let min_copies = match request.min_copies {
        None | Some(1) => 1,
        Some(2) => 2,
        Some(value) => return Err(Error::MinCopiesInvalid { value }.into()),
    };
    if request.no_backups && min_copies == 2 {
        return Err(Error::MinCopiesWithoutBackup.into());
    }
    if request.no_backups && !request.backup.is_empty() {
        return Err(Error::BackupsAndNoBackups.into());
    }
    if request.primary.is_some() && request.near.is_some() {
        return Err(Error::PrimaryAndNear.into());
    }
    let named = named(request)?;
    let period = match &request.prepay {
        Some(text) => Period::parse(text).map_err(|reason| Error::PeriodInvalid {
            flag: "--prepay".to_owned(),
            reason,
        })?,
        None => Period::default_prepay(),
    };

    // What the chain says.
    let key = context.required_acting_key()?;
    let acting = key.acting_address();
    let acting_identity =
        identity_acting_as(chain, &acting)
            .await?
            .ok_or_else(|| Error::KeyWithoutIdentity {
                key: acting.to_string(),
            })?;
    let identity = match &request.identity {
        Some(name) => identity_named(chain, name).await?,
        None => acting_identity.clone(),
    };
    // The chain refuses a disabled identity and a tombstone, the bucket's (`MsgCreateBucket`) and
    // the acting one (`MsgHostingExec`): x refuses them before anything is swapped.
    for checked in [&identity, &acting_identity] {
        if checked.status == IdentityStatus::Deleted as i32 {
            return Err(Error::IdentityNotFound {
                identity: checked.name.clone(),
            }
            .into());
        }
        if checked.status == IdentityStatus::Disabled as i32 {
            return Err(Error::IdentityDisabled {
                identity: checked.name.clone(),
            }
            .into());
        }
    }

    let organization = address.organization();
    if organization_of(&identity.name) != organization {
        return Err(Error::BucketOrganizationMismatch {
            reason: format!(
                "the address {address} is of the organization {organization}, and the identity \
                 {} is of {}: a bucket's address is its name and its identity's organization",
                identity.name,
                organization_of(&identity.name)
            ),
        }
        .into());
    }
    if organization_of(&acting_identity.name) != organization {
        return Err(Error::BucketOrganizationMismatch {
            reason: format!(
                "the acting key is the active key of {}, of the organization {}, which cannot \
                 pay for a bucket of {organization}",
                acting_identity.name,
                organization_of(&acting_identity.name)
            ),
        }
        .into());
    }
    // A bucket of the name that this request made is continued; another organization's, or one with
    // other settings, is refused.
    let custody = request.custody.unwrap_or(Custody::Platform);
    let require_tee = request.require_tee != Some(RequireTee::False);
    let record = bucket_of_request(
        chain,
        &BucketRequest {
            address: &address.to_string(),
            organization,
            identity: &identity.name,
            custody,
            require_tee,
            min_copies,
        },
    )
    .await?;

    // What each replica costs the hosting account at most (XS-12, XS-15): the deposit of its
    // deployment, and the ceiling of its reserve, which the lease's price decides.
    let chain_params = params(chain).await.map_err(Failure::from)?;
    let market = market_params(chain).await?;
    let ReplicaDeposit {
        ceiling,
        least,
        minimum,
        deposit: replica_deposit,
        raised_to_minimum,
    } = replica_escrow_deposit(chain, max_price, &period).await?;
    let reserve_ceiling = reserve_ceiling_of(max_price, chain_params.grace_reserve_blocks)?;
    let deployment = DeploymentPlan::of(
        quota_bytes,
        max_price,
        coin_of(Some(replica_deposit.clone()))?,
        coin_of(Some(ChainCoin {
            denom: ACT.to_owned(),
            amount: reserve_ceiling.to_string(),
        }))?,
    );
    let primary = primary_of(
        chain,
        named.primary.as_ref(),
        request.near.as_deref(),
        &identity,
        &deployment,
    )
    .await?;
    let backups = backups_of(request, &named, &deployment);
    if let Some(provider) = primary.provider.as_ref().filter(|provider| {
        named
            .backups
            .iter()
            .any(|(backup, _)| backup.as_str() == provider.as_str())
    }) {
        return Err(Error::ProviderRepeated {
            provider: provider.clone(),
        }
        .into());
    }
    let mut named_backups: Vec<&Address> = named.backups.iter().map(|(backup, _)| backup).collect();
    named_backups.sort();
    if let Some(repeated) = named_backups.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(Error::ProviderRepeated {
            provider: repeated[0].to_string(),
        }
        .into());
    }

    let organization_identity = match organization_id(&acting_identity) {
        id if id == acting_identity.id => acting_identity.clone(),
        id => identity_of(chain, id).await?,
    };
    // The hosting account pays for the steps (ID-73, XS-59); what it lacks in ACT a swap of AKT
    // supplies. Everything it needs is known before anything is signed, so a transaction that
    // lacks the funds does not follow a swap that took them.
    // The bucket's deposit is in AKT alone (C-3, `DepositDenom` of the SDK, which the module's
    // params validation holds every proposal to): the hosting account pays it in AKT, and a chain
    // that names it in another denomination is none XS3 knows.
    let deposit = match chain_params.bucket_deposit.clone() {
        None => {
            return Err(NODE_ANSWER_UNREADABLE
                .failure("the chain answered no bucket deposit")
                .into());
        }
        Some(deposit) if deposit.denom != AKT => {
            return Err(NODE_ANSWER_UNREADABLE
                .failure(format!(
                    "the chain answered a bucket deposit in {}, and the module takes it in {AKT} \
                     alone",
                    deposit.denom
                ))
                .into());
        }
        Some(deposit) => deposit,
    };
    let hosting_account = hosting_account(organization_identity.id);
    let replicas = 1 + backups.len();
    // What the chain holds of the places already, which a repeat of `mb` does not make or pay
    // again.
    let held = match record {
        Some(record) => {
            let providers = std::iter::once(primary.provider.as_deref())
                .chain(backups.iter().map(|backup| backup.provider.as_deref()))
                .collect();

            Held::read(
                chain,
                &hosting_account,
                &address.to_string(),
                record,
                &Places {
                    providers,
                    primary: primary.provider.as_deref().unwrap_or_default(),
                    quota_bytes,
                    price: max_price,
                },
            )
            .await?
        }
        None => Held::nothing(replicas),
    };
    let mut to_do = ToDo::of(&held);
    // The escrows of the replicas a repeat holds are topped up to the target of `--prepay` at
    // each lease's price, less what each stores.
    let rows = top_ups_of(chain, &address.to_string(), &held, &period).await?;
    to_do.top_up = rows
        .iter()
        .filter(|row| row.amount > 0)
        .map(|row| row.index)
        .collect();
    let top_up_total: u128 = rows
        .iter()
        .try_fold(0_u128, |total, row| total.checked_add(row.amount))
        .ok_or_else(|| Error::PeriodInvalid {
            flag: "--prepay".to_owned(),
            reason: "the top-ups together do not fit an amount: write a shorter period".to_owned(),
        })?;
    // What only the deployments to make need: the deployments ask a reclamation window of 7 days,
    // and the chain refuses one outside the bounds of the market's params; and a provider the
    // market cannot match to a replica's group never bids, so the wait for its bid would end in a
    // closed deployment: the plan refuses both before anything is signed. A place that has its
    // deployment already needs neither.
    if !to_do.deploy.is_empty()
        && !(market.min_reclamation_window..=market.max_reclamation_window)
            .contains(&MIN_RECLAMATION_WINDOW)
    {
        return Err(Error::ReclamationWindowNotAllowed {
            asked: MIN_RECLAMATION_WINDOW.as_secs(),
            min: market.min_reclamation_window.as_secs(),
            max: market.max_reclamation_window.as_secs(),
        }
        .into());
    }
    for (place, (role, placement)) in std::iter::once(("primary", &primary))
        .chain(backups.iter().map(|backup| ("backup", backup)))
        .enumerate()
    {
        if let (Some(provider), true) = (&placement.provider, to_do.deploy.contains(&place)) {
            refuse_a_provider_that_cannot_bid(chain, role, placement, provider).await?;
        }
    }
    let costs = replica_costs(
        &held,
        &replica_deposit,
        reserve_ceiling,
        chain_params.grace_reserve_blocks,
    );
    let payments = Payments::of(to_do.create.then_some(&deposit), &costs)?;
    let refunds = refunds_of_paused(&held);
    // What the hosting account pays in ACT: the deposits and reserves of the places to make less
    // what the closes return, and the top-ups of the escrows it holds.
    let act_needed = payments
        .act()
        .saturating_sub(refunds)
        .checked_add(top_up_total)
        .ok_or_else(|| Error::PeriodInvalid {
            flag: "--prepay".to_owned(),
            reason: "the deposits together do not fit an amount: write a shorter period".to_owned(),
        })?;
    // The swaps an earlier call sent and the module has not settled give the account ACT, which
    // this plan counts as held and waits for: it never burns AKT twice for it.
    let Covered {
        act_held,
        pending,
        incoming,
        act_incoming,
        shortfall: act_shortfall,
    } = cover(chain, &hosting_account, act_needed)
        .await
        .map_err(swap_refusal)?;
    // BU-30: a swap spends AKT, which no budget governs, so the chain reverts one that goes
    // through a grant or a delegated key; only the organization's active key swaps, directly.
    // The refusal needs no price, so it comes before the oracle is asked. With a swap that
    // waits `cover` has asked the oracle already, for what that swap gives: the plan needs its
    // price to know whether any swap is left, and a key that may not swap is refused only one
    // that is left, so an unhealthy oracle is `swap_price_unavailable` first, not this refusal.
    let signs_as_the_active_key =
        key.delegated.is_none() && key.address().as_str() == organization_identity.active_key;
    if act_shortfall > 0 && !signs_as_the_active_key {
        return Err(Error::SwapNeedsActiveKey {
            key: key.address().to_string(),
            active_key: organization_identity.active_key.clone(),
            organization: organization_of(&acting_identity.name).to_owned(),
            shortfall: act_shortfall.to_string(),
        }
        .into());
    }
    // The primary is set by a `MsgUpdateBucket` that the active key of the bucket's identity
    // signs, itself or through its grant: decided before the oracle is asked and before anything is
    // signed, since a key that may not would be refused after the swap, the bucket and the
    // deployments.
    // A bucket that has its primary already needs no update, so no key is asked for it.
    let bucket_update = if to_do.primary {
        match Manager::read(chain, &identity, key, MsgUpdateBucket::type_url()).await? {
            Allowed::Yes(update) => Some(update),
            Allowed::No { reason } => {
                return Err(Error::BucketUpdateNotAllowed {
                    identity: identity.name.clone(),
                    manager: identity.active_key.clone(),
                    key: key.address().to_string(),
                    reason,
                }
                .into());
            }
        }
    } else {
        None
    };
    let quoted = match act_shortfall {
        0 => None,
        shortfall => Some(quote(chain, shortfall).await.map_err(swap_refusal)?),
    };

    let burn_ceiling = quoted.as_ref().map_or(0, |quote| quote.ceiling.amount);
    let mut paid_out: Vec<(&str, u128)> =
        payments.each().filter(|(denom, _)| *denom != ACT).collect();
    if burn_ceiling > 0 && !paid_out.iter().any(|(denom, _)| *denom == AKT) {
        paid_out.push((AKT, 0));
    }
    for (denom, amount) in paid_out {
        let swap_part = if denom == AKT { burn_ceiling } else { 0 };
        let needed = amount + swap_part;
        let balance = spendable_balance(chain, &hosting_account, denom).await?;
        if balance < needed {
            let purpose = match (amount > 0, swap_part > 0) {
                (true, true) => format!(
                    "{amount} {denom} for the bucket's deposit and {swap_part} {denom}, the most \
                     the swap that supplies the ACT of the replicas' deposits and the ceilings of \
                     their reserves may burn"
                ),
                (false, true) => "the most the swap that supplies the ACT of the replicas' \
                    deposits and the ceilings of their reserves may burn"
                    .to_owned(),
                _ => "the bucket's deposit".to_owned(),
            };

            return Err(Error::HostingAccountFundsInsufficient {
                organization: organization_of(&acting_identity.name).to_owned(),
                hosting_account: hosting_account.to_string(),
                needed: format!("{needed} {denom}"),
                purpose,
                balance: format!("{balance} {denom}"),
            }
            .into());
        }
    }

    let hosting = Hosting::read(
        chain,
        &organization_identity,
        &key.address(),
        key.delegated.is_some(),
        to_do.hosted_types(),
    )
    .await?;

    // The top-ups go in batches of at most 16 messages, each within the block's gas limit by the
    // bound of the entries of its escrows.
    let block_max_gas = chain.block_max_gas().await?;
    let items: Vec<((TxMessage, TopUp), Entries)> = rows
        .iter()
        .filter(|row| row.amount > 0)
        .map(|row| {
            let message = escrow::deposit_message(
                &hosting.account,
                row.shown.dseq.as_str(),
                row.shown.top_up.amount.as_str(),
            );

            ((message, row.shown.clone()), row.entries)
        })
        .collect();
    let mut top_up_batches = Vec::new();
    for (bound, items) in batches(
        ManagerStep::DepositEscrows,
        hosting.path(),
        items,
        block_max_gas,
    ) {
        let (messages, deposits): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        top_up_batches.push(TopUpBatch {
            messages,
            bound,
            deposits,
        });
    }
    let deposit_estimates: Vec<Estimate> = top_up_batches
        .iter()
        .map(|batch| chain.estimate_of_gas_wanted(batch.bound))
        .collect::<Result<_, _>>()?;

    // The grants the steps left need must outlast the longest the command may run: a step signed
    // after a grant ended is refused by the chain, and the swap and the steps before it stay.
    let swaps = act_shortfall > 0;
    let longest = longest_run(
        chain.limits(),
        &to_do,
        top_up_batches.len(),
        swaps,
        pending.len(),
    );
    refuse_grants_that_end_too_soon(
        chain,
        longest,
        &to_do,
        &hosting,
        bucket_update.as_ref(),
        key.address(),
    )
    .await?;

    let mut warnings = Vec::new();
    if !require_tee {
        warnings.push(Warning {
            code: "require_tee_false".to_owned(),
            text: REQUIRE_TEE_FALSE_WARNING.to_owned(),
        });
    }
    if custody == Custody::Owner {
        for subject in [&identity, &organization_identity] {
            let kinds = valid_attestation_kinds(chain, subject.id)
                .await
                .map_err(Failure::from)?;
            let already = warnings
                .iter()
                .any(|warning| warning.code == "assisted_identity");
            if kinds.iter().any(|kind| kind == ASSISTED_KIND) && !already {
                warnings.push(Warning {
                    code: "assisted_identity".to_owned(),
                    text: format!(
                        "the identity {} is at the level assisted: the operator can take its \
                         vault, and with it the key of this bucket (XS-30, ID-54)",
                        subject.name
                    ),
                });
            }
        }
    }
    if rows.iter().any(|row| row.shown.ran_dry) {
        warnings.push(Warning {
            code: escrow::ESCROW_RAN_DRY.to_owned(),
            text: "the escrow of a replica holds nothing now though the chain stored it as open \
                   (it settles only when something touches it): a provider's next withdraw of its \
                   lease settles the account, finds it overdrawn and closes the deployment, \
                   unless a deposit lands first; the top-up here counts the funds the escrow \
                   stores, which are not what it holds now, so `x s3 bucket fund --for` is the \
                   way to a full period from now"
                .to_owned(),
        });
    }
    if request.no_backups {
        warnings.push(Warning {
            code: "no_backups".to_owned(),
            text: "the bucket has only its primary: losing the primary's provider or its \
                   storage loses the data (XS-75)"
                .to_owned(),
        });
    }

    let message = MsgCreateBucket {
        signer: hosting.account.clone(),
        identity_id: identity.id,
        name: address.name().to_owned(),
        custody: match custody {
            Custody::Platform => ChainCustody::Platform as i32,
            Custody::Owner => ChainCustody::Owner as i32,
        },
        require_tee: Some(require_tee),
        min_copies,
        ..Default::default()
    };
    let swap = quoted.as_ref().map(|quote| MsgMintAct {
        owner: hosting.account.clone(),
        to: hosting.account.clone(),
        coins_to_burn: Some(akt_coin(quote.burn.amount)),
    });

    // The fees: a plan shows the bound of each step and the fee of that gas, the most it takes
    // (G2); the command simulates each step right before it signs it, and signs the gas of the
    // simulation times the network's adjustment, not more than the bound. So no fee in the plan
    // follows a simulation, and neither does its digest. The swap is bound by the chain's limit of
    // `MsgHostingExec{MsgMintACT}`; the create is still simulated here when it can be, so that a
    // refusal of the chain comes before anything is signed.
    let signers = [key.label.clone()];
    let create_transaction = hosting.exec(&[TxMessage::of(&message)]);
    let swap_estimate = quoted
        .as_ref()
        .map(|_| chain.estimate_of_gas_wanted(MINT_ACT_GAS))
        .transpose()?;
    let replicas = u64::try_from(replicas).unwrap_or(u64::MAX);
    let order_max_bids = market.order_max_bids;
    // A create that follows a swap, this one's or a pending one, cannot be simulated before the
    // swap has settled: the account lacks the ACT it takes until then.
    let create_bound = Step::CreateBucket.expected_gas(hosting.path(), replicas, order_max_bids);
    let create_estimate = chain.estimate_of_gas_wanted(create_bound)?;
    let simulable = swap_estimate.is_none()
        && pending.is_empty()
        && hosting.grant != GrantState::Missing
        && to_do.create;
    let mut create_simulated = None;
    if simulable {
        let simulated = chain
            .estimate(&signers, std::slice::from_ref(&create_transaction))
            .await
            .map_err(|error| refusal_of(error, &address.to_string()))?;
        if simulated.gas_used() > create_bound {
            return Err(Error::CreateGasOverExpected {
                address: address.to_string(),
                gas: simulated.gas_used(),
                expected: create_bound,
            }
            .into());
        }
        create_simulated = Some(simulated);
    }

    // The transactions of the replicas come after the swap and the create, so they cannot be
    // simulated: their gas is the measured function of the number of replicas, and the command
    // simulates each before it signs it.
    // A lease and a close close the other bids of an order, up to `OrderMaxBids` of the market's
    // params, so the params are part of the plan; each is a transaction of its own.
    let hosted = hosting.path();
    let updated = bucket_update.as_ref().map_or(Path::Direct, Manager::path);
    let replica_estimates = ReplicaEstimates::of(
        chain,
        Assumed {
            hosted,
            updated,
            replicas,
            order_max_bids,
            create: create_estimate,
            held: &held,
            to_do: &to_do,
        },
    )?;
    // A block takes no transaction that asks for more gas than its limit.
    if let Some(limit) = block_max_gas {
        let steps = [
            (
                to_do.create,
                "the creation of the bucket",
                &replica_estimates.create,
            ),
            (
                !to_do.deploy.is_empty(),
                "the creation of the deployments",
                &replica_estimates.create_deployments,
            ),
            (
                !to_do.close.is_empty(),
                "the close of a paused deployment",
                &replica_estimates.dearest_close_of_paused,
            ),
            (
                !to_do.bid.is_empty(),
                "the lease of a replica",
                &replica_estimates.lease,
            ),
            (
                !to_do.bid.is_empty(),
                "the conditional close of a deployment",
                &replica_estimates.dearest_close_without_bid,
            ),
            (
                !to_do.declare.is_empty(),
                "the declaration of the replicas",
                &replica_estimates.declare,
            ),
            (
                to_do.primary,
                "the update with the primary",
                &replica_estimates.update,
            ),
        ];
        let mut asked: Vec<(&str, &Estimate)> = steps
            .into_iter()
            .filter_map(|(left, what, estimate)| left.then_some((what, estimate)))
            .collect();
        asked.extend(
            deposit_estimates
                .iter()
                .map(|estimate| ("the deposits into the escrows", estimate)),
        );
        if let Some((what, estimate)) = asked.iter().find(|(_, each)| each.gas_wanted() > limit) {
            return Err(Error::TransactionOverBlockGas {
                transaction: (*what).to_owned(),
                gas: estimate.gas_wanted(),
                limit,
            }
            .into());
        }
    }

    // The acting key, or the key it acts for, pays every fee: the chain takes the fee of a
    // transaction before it runs it, so a fee the key cannot pay stops the command after the swap.
    // Each replica sends exactly one of its lease and its close, so the worst case counts the
    // dearer of the two for each, not both.
    let fee_denom = replica_estimates.create.fee().denom.clone();
    let fee_of = |estimate: &Estimate| estimate.fee().amount.as_str().parse::<u128>().unwrap_or(0);
    let fees: u128 = [
        to_do.create.then_some(&replica_estimates.create),
        swap_estimate.as_ref(),
        (!to_do.deploy.is_empty()).then_some(&replica_estimates.create_deployments),
        (!to_do.declare.is_empty()).then_some(&replica_estimates.declare),
        to_do.primary.then_some(&replica_estimates.update),
    ]
    .into_iter()
    .flatten()
    .map(fee_of)
    .sum::<u128>()
        + deposit_estimates.iter().map(fee_of).sum::<u128>()
        + to_do
            .bid
            .iter()
            .map(|place| {
                fee_of(&replica_estimates.lease)
                    .max(fee_of(&replica_estimates.closes_without_bid[*place]))
            })
            .sum::<u128>()
        + to_do
            .close
            .iter()
            .map(|place| fee_of(&replica_estimates.closes_of_paused[*place]))
            .sum::<u128>();
    let payer = key.acting_address();
    let payer_holds = spendable_balance(chain, &payer, &fee_denom).await?;
    if payer_holds < fees {
        return Err(Error::SignerFundsInsufficient {
            key: payer.to_string(),
            needed: format!("{fees} {fee_denom}"),
            balance: format!("{payer_holds} {fee_denom}"),
        }
        .into());
    }

    let mut transactions = Vec::new();
    // (what, estimate, assumed, conditional, replica)
    let mut listed_transactions = vec![
        (
            TransactionKind::Swap,
            swap_estimate.as_ref(),
            true,
            false,
            None,
        ),
        (
            TransactionKind::Create,
            to_do.create.then_some(&replica_estimates.create),
            true,
            false,
            None,
        ),
    ];
    // The top-ups of the escrows the repeat holds come right after the swap and the create.
    for estimate in &deposit_estimates {
        listed_transactions.push((
            TransactionKind::DepositEscrows,
            Some(estimate),
            true,
            false,
            None,
        ));
    }
    // A paused deployment is closed before the place is deployed again: it returns what its
    // escrow still holds.
    for place in &to_do.close {
        listed_transactions.push((
            TransactionKind::CloseDeployment,
            Some(&replica_estimates.closes_of_paused[*place]),
            true,
            false,
            Some(u32::try_from(*place).unwrap_or(u32::MAX)),
        ));
    }
    listed_transactions.push((
        TransactionKind::CreateDeployments,
        (!to_do.deploy.is_empty()).then_some(&replica_estimates.create_deployments),
        true,
        false,
        None,
    ));
    // The closes come before the leases: they return what their escrows hold.
    for (kind, conditional) in [
        (TransactionKind::CloseDeployment, true),
        (TransactionKind::CreateLease, false),
    ] {
        for place in &to_do.bid {
            let estimate = match kind {
                TransactionKind::CloseDeployment => &replica_estimates.closes_without_bid[*place],
                _ => &replica_estimates.lease,
            };
            listed_transactions.push((
                kind,
                Some(estimate),
                true,
                conditional,
                Some(u32::try_from(*place).unwrap_or(u32::MAX)),
            ));
        }
    }
    listed_transactions.push((
        TransactionKind::DeclareReplicas,
        (!to_do.declare.is_empty()).then_some(&replica_estimates.declare),
        true,
        false,
        None,
    ));
    listed_transactions.push((
        TransactionKind::UpdateBucket,
        to_do.primary.then_some(&replica_estimates.update),
        true,
        false,
        None,
    ));
    for (what, estimate, assumed, conditional, replica) in listed_transactions {
        if let Some(estimate) = estimate {
            transactions.push(PlannedTransaction {
                what,
                gas: SafeInteger::try_from(estimate.gas_wanted())?,
                fee: estimate.fee().clone(),
                gas_assumed: assumed,
                conditional,
                replica,
            });
        }
    }
    let signer_text = format!(
        "the acting key `{}` ({}) signs it through the call's signer",
        key.label,
        key.address()
    );

    let mut steps = Vec::new();
    if hosting.grant == GrantState::Missing && to_do.hosted() {
        steps.push(format!(
            "FIRST, outside this plan: the active key {} of the organization grants the acting \
             key {acting} MsgHostingExec for {} (aura-spec ID-80); without it the chain refuses \
             every step below",
            hosting.signer,
            hosting.lacking.join(", ")
        ));
    }
    if let Some(record) = &held.bucket {
        steps.push(format!(
            "the chain holds the bucket {address} (the bucket {}) of this request already, and {}; \
             the steps below are what is left{}",
            record.bucket.id,
            held.done()
                .places
                .iter()
                .map(|place| {
                    format!(
                        "its place {} has {}",
                        place.place,
                        match (place.deployment, place.replica_state) {
                            (DeploymentStatus::None, _) => "no deployment".to_owned(),
                            (DeploymentStatus::Open, _) =>
                                "an open deployment without a lease".to_owned(),
                            (DeploymentStatus::Paused, _) => "a paused deployment, its lease \
                                 closed by the provider"
                                .to_owned(),
                            (DeploymentStatus::Leased, None) => "a lease and no replica".to_owned(),
                            (DeploymentStatus::Leased, Some(state)) =>
                                format!("a lease and a replica {state:?}").to_lowercase(),
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("; "),
            if transactions.is_empty() && !to_do.votes {
                ": nothing is left to do"
            } else {
                ""
            },
        ));
    }
    if !incoming.is_empty() {
        steps.push(format!(
            "wait for the {} swap{} of AKT for ACT that an earlier call sent and the module has \
             not settled ({}): {act_incoming} ACT are incoming at the oracle's price of \
             the moment, at most {} s for each; no swap is made again for that ACT, and the \
             swap below, if any, covers only the rest",
            incoming.len(),
            if incoming.len() == 1 { "" } else { "s" },
            incoming
                .iter()
                .map(|(burn, _)| format!("{} {}", burn.amount, burn.denom))
                .collect::<Vec<_>>()
                .join(", "),
            chain.limits().swap_wait.as_secs(),
        ));
    }
    if let (Some(quote), Some(estimate)) = (&quoted, &swap_estimate) {
        // After swaps that waited the command sizes its own swap again, by what the account then
        // lacks of what the steps take.
        let after_waits = if incoming.is_empty() {
            String::new()
        } else {
            "; after the swaps that wait have settled, the command swaps what the hosting account \
             then still lacks of what the steps take, at most that burn, or nothing"
                .to_owned()
        };
        steps.push(format!(
            "swap AKT for ACT in bme with MsgMintACT, sent directly as MsgHostingExec by the \
             organization's active key, never through a grant (BU-30), from the hosting account \
             {}: the least AKT that gives the {act_shortfall} ACT it lacks after the module's \
             spread of {} basis points at the oracle's price of the moment, and never more than \
             {} {AKT}, the burn at a price at most {}% lower{}; {signer_text}, asking at most {} \
             gas for a fee of at most {} {} ({G2_NOTE}); then wait until the module settles it at \
             an epoch block (ID-71){after_waits}",
            hosting.account,
            quote.rule.mint_spread_bps,
            quote.ceiling.amount,
            PRICE_THRESHOLD_BPS / 100,
            if quote.ceiling.raised_to_min_mint {
                format!(
                    ", for the module cancels a mint below its minimum of {}",
                    quote.rule.min_mint
                )
            } else {
                String::new()
            },
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom,
        ));
    }
    if to_do.create {
        steps.push(format!(
            "create the bucket {address} of the identity {} with MsgCreateBucket through \
             MsgHostingExec, the hosting account paying the bucket's deposit of {} {}, in AKT, the \
             only denomination the module takes it in (ID-74, XS-59, C-3): custody \
             {}, require_tee {require_tee}, min_copies {min_copies}; {signer_text}, asking at most \
             {} gas ({G2_NOTE}) for a fee of at most {} {}",
            identity.name,
            deposit.amount,
            deposit.denom,
            match custody {
                Custody::Platform => "platform",
                Custody::Owner => "owner",
            },
            replica_estimates.create.gas_wanted(),
            replica_estimates.create.fee().amount,
            replica_estimates.create.fee().denom,
        ));
    }
    let stored_funds_note = format!(
        "the funds each escrow stores are as its last settlement left them and may not include \
         unsettled draws of its lease (an escrow settles only when something touches it): `x s3 \
         bucket fund <bucket> --for {period}` is the way to a full period from now"
    );
    if !rows.is_empty() && top_up_batches.is_empty() {
        steps.push(format!(
            "nothing to top up: the escrow of each replica the chain holds stores at least the \
             price of its lease times the {} blocks of {period} ({}); {stored_funds_note}",
            period.blocks(),
            rows.iter()
                .map(|row| format!(
                    "{}: {} of {} {ACT}",
                    row.shown.place,
                    row.shown.stored_funds.amount.as_str(),
                    row.shown.target.amount.as_str()
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    for (index, batch) in top_up_batches.iter().enumerate() {
        steps.push(format!(
            "top up the escrow of {} replica(s) with MsgAccountDeposit from the hosting account \
             {}'s balance, one MsgHostingExec of the hosting account (ID-74), batch {} of {}: {}; \
             each deposit is the price of the replica's lease times the {} blocks of {period} at 6 \
             s a block, less the funds its escrow stores; {signer_text}, asking at most {} gas for \
             a fee of at most {} {} ({G2_NOTE}); {stored_funds_note}",
            batch.deposits.len(),
            hosting.account,
            index + 1,
            top_up_batches.len(),
            batch
                .deposits
                .iter()
                .map(|each| format!(
                    "{} (deployment {}, at {} a block): target {}, stored {}, deposit {} {ACT}",
                    each.place,
                    each.dseq.as_str(),
                    each.price_per_block,
                    each.target.amount.as_str(),
                    each.stored_funds.amount.as_str(),
                    each.top_up.amount.as_str()
                ))
                .collect::<Vec<_>>()
                .join("; "),
            period.blocks(),
            batch.bound,
            deposit_estimates[index].fee().amount,
            deposit_estimates[index].fee().denom,
        ));
    }
    let fee_of = |estimate: &Estimate| {
        format!(
            "asking at most {} gas for a fee of at most {} {}",
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom
        )
    };
    for place in &to_do.close {
        let returned = held.places[*place]
            .escrow
            .as_ref()
            .filter(|escrow| escrow.state == Stored::Open)
            .map_or(0, |escrow| escrow.own_whole());
        steps.push(format!(
            "close the paused deployment of the place {} with MsgCloseDeployment, a MsgHostingExec \
             of its own, which gives back the hosting account's own entries of its escrow, \
             {returned} {ACT} as the chain stores it, which the plan counts against what the \
             hosting account lacks for the new \
             deployment: the provider closed its lease, which closed its order and paused its \
             group, so no bid can come to it, and the place is deployed again below; \
             {signer_text}, {} ({G2_NOTE})",
            crate::replica::place_name(*place),
            fee_of(&replica_estimates.closes_of_paused[*place]),
        ));
    }
    let places = std::iter::once(("primary", &primary))
        .chain(backups.iter().map(|backup| ("backup", backup)))
        .enumerate()
        .filter(|(place, _)| to_do.deploy.contains(place));
    let mut listed = Vec::new();
    for (_, (role, placement)) in places {
        listed.push(format!(
            "the {role} replica, {} {}",
            match placement.mode {
                ReplicaMode::Sync => "sync",
                ReplicaMode::Async => "async",
            },
            describe(placement),
        ));
    }
    if !to_do.deploy.is_empty() {
        steps.push(format!(
            "create the deployments of the replicas with MsgCreateDeployment, one MsgHostingExec \
             for all {}: {}; each of the fixed group of XS-12, requiring \
             capabilities/aura/xs3=true, with a volume of {}, a price of {}, a deposit of {} {ACT} \
             and a reclamation window of 7 days; {signer_text}, {} ({G2_NOTE})",
            listed.len(),
            listed.join("; "),
            quota::text_of(quota_bytes),
            max_price.text(),
            deployment.deposit.amount,
            fee_of(&replica_estimates.create_deployments),
        ));
        steps.push(format!(
            "the deposit of each deployment is its escrow's prepay for {period} ({} blocks at 6 s \
             a block), {} {ACT}: {} {ACT}, --max-price times those blocks, a ceiling, so that at a \
             lower lease price the escrow lasts longer, and what is unspent comes back at \
             MsgCloseDeployment; {}",
            period.blocks(),
            deployment.deposit.amount,
            ceiling,
            if quoted.is_some() {
                "the swap above covers what the hosting account lacks of it"
            } else {
                "no swap is needed for it"
            },
        ));
        if raised_to_minimum {
            steps.push(format!(
                "deposit raised to the chain's minimum: {least} {ACT} instead of {ceiling} {ACT}"
            ));
        }
    }
    if !to_do.bid.is_empty() {
        steps.push(format!(
            "wait for the bids on them, at most {} s: with a default backup the whole {} s, since \
             it takes the cheapest bid collected over the window, and otherwise until every named \
             provider has a usable bid",
            chain.limits().bid_wait.as_secs(),
            chain.limits().bid_wait.as_secs(),
        ));
    }
    if !to_do.bid.is_empty() {
        steps.push(format!(
            "ONLY IF a named provider does not bid in that time, or the default backup finds no \
             bid: close the deployment of that replica with MsgCloseDeployment, a MsgHostingExec \
             for each, which closes its open bids and returns what its escrow still holds, before \
             any lease; \
             {signer_text}, each {} ({G2_NOTE}; the key's fee check counts the dearer of \
             a replica's close and lease)",
            fee_of(&replica_estimates.dearest_close_without_bid),
        ));
    }
    if !to_do.bid.is_empty() {
        steps.push(format!(
            "lease the bid of each replica that has one with MsgCreateLease, without a manifest \
             (XS-13), a MsgHostingExec for each, since a lease closes the other open bids of its \
             order, up to {order_max_bids} (OrderMaxBids): the named provider's, or for the \
             default backup the cheapest of a provider other than the primary's with \
             capabilities/aura/xs3=true, a reclamation window of 7 days at least; {signer_text}, \
             each {} ({G2_NOTE}); if a step fails the answer says what is on the chain and \
             why the steps stopped",
            fee_of(&replica_estimates.lease),
        ));
    }
    if !to_do.declare.is_empty() {
        steps.push(format!(
            "declare each replica with MsgDeclareReplica, one MsgHostingExec for all {}, in the \
             mode sync, at the lease taken for it: each takes its reserve from the hosting \
             account, the price of its lease times {} blocks, at most {} {ACT} (XS-15); \
             {signer_text}, {} ({G2_NOTE})",
            to_do.declare.len(),
            chain_params.grace_reserve_blocks,
            deployment.reserve_ceiling.amount,
            fee_of(&replica_estimates.declare),
        ));
    }
    if let (true, Some(bucket_update)) = (to_do.primary, &bucket_update) {
        steps.push(format!(
            "set the primary with MsgUpdateBucket, a plain transaction, not of the hosting account \
             (XS-41): its signer is the active key {} of the identity {}, {}; it carries the lease \
             of the primary replica and the bucket's other settings as the chain holds them when \
             it is sent (MsgUpdateBucket replaces them all and has no compare-and-set, so a \
             manager's update that lands between the read and the send is overwritten); it comes \
             right after the declarations, so that the first leader is the primary; {signer_text}, \
             {} ({G2_NOTE})",
            bucket_update.signer,
            identity.name,
            bucket_update.describe(),
            fee_of(&replica_estimates.update),
        ));
    }
    if to_do.votes {
        steps.push(format!(
            "wait for the votes of the replicas, at most {} s: a replica votes when its provider's \
             server has learned the bucket and confirmed it",
            chain.limits().vote_wait.as_secs(),
        ));
    }
    if custody == Custody::Owner {
        steps.push(
            "NOT YET, a later step: finish with the first rotation from the vault, which wraps \
             the first epoch key for the recipients (XS-56)"
                .to_owned(),
        );
    }

    let characters = address.to_string().len();
    let room = (ADDRESS_MAX_LENGTH - 1 - organization.len()).min(BUCKET_NAME_MAX_LENGTH);

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: address.to_string(),
        address_boundary: AddressBoundary {
            characters: u32::try_from(characters).unwrap_or(u32::MAX),
            limit: u32::try_from(ADDRESS_MAX_LENGTH).unwrap_or(u32::MAX),
            room_for_name: u32::try_from(room).unwrap_or(u32::MAX),
        },
        identity: identity.name.clone(),
        custody,
        require_tee,
        quota: Quota {
            bytes: DecimalString::from(quota_bytes),
            text: quota::text_of(quota_bytes),
        },
        min_copies,
        deposit: coin_of(Some(deposit))?,
        max_price: max_price.text(),
        order_max_bids: SafeInteger::try_from(order_max_bids)?,
        block_max_gas: block_max_gas.map(DecimalString::from),
        done: held.done(),
        prepay: Prepay {
            period: period.to_string(),
            blocks: DecimalString::from(period.blocks()),
            ceiling: coin_of(Some(ChainCoin {
                denom: ACT.to_owned(),
                amount: ceiling.to_string(),
            }))?,
            minimum: coin_of(Some(minimum.clone()))?,
            deposit: coin_of(Some(replica_deposit.clone()))?,
            raised_to_minimum,
        },
        top_ups: rows.iter().map(|row| row.shown.clone()).collect(),
        longest_run_seconds: SafeInteger::try_from(longest.as_secs())?,
        funding: Funding {
            act_needed: decimal_of(act_needed)?,
            act_held: decimal_of(act_held)?,
            act_incoming: decimal_of(act_incoming)?,
            pending_swaps: incoming
                .iter()
                .map(|(burn, act)| -> Result<PendingSwapPlan, Failure> {
                    Ok(PendingSwapPlan {
                        burn: coin_of(Some(burn.clone()))?,
                        act_incoming: decimal_of(*act)?,
                    })
                })
                .collect::<Result<_, _>>()?,
            act_shortfall: decimal_of(act_shortfall)?,
            swap: quoted
                .as_ref()
                .map(|quote| -> Result<SwapPlan, Failure> {
                    Ok(SwapPlan {
                        burn_ceiling: coin_of(Some(akt_coin(quote.ceiling.amount)))?,
                        price_bound: quote.bound.price_text(),
                        price_threshold_bps: PRICE_THRESHOLD_BPS,
                        mint_spread_bps: quote.rule.mint_spread_bps,
                        min_mint: decimal_of(quote.rule.min_mint)?,
                        raised_to_min_mint: quote.ceiling.raised_to_min_mint,
                    })
                })
                .transpose()?,
        },
        transactions,
        primary,
        backups,
        hosting,
        bucket_update,
        note: FILE_NAMES_NOTE.to_owned(),
        warnings,
    };

    Ok(Planned {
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
    })
}

/// The plan of `s3 mb`: what the command would do and what it needs, from the chain's reads;
/// the person confirms it, and the command refuses a plan that changed (Korea's `plan_changed`).
#[operation(summary = "Plan a new bucket", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command waits for each swap that waits, one after the other, so the longest run holds
    /// one wait of the swaps for each of them.
    #[test]
    fn the_longest_run_holds_a_swap_wait_for_each_swap_that_waits() {
        let limits = ChainLimits::default();
        let run = |pending: usize| longest_run(limits, &ToDo::default(), 0, false, pending);

        assert_eq!(run(0), Duration::ZERO);
        assert_eq!(run(1), limits.swap_wait);
        assert_eq!(run(3), 3 * limits.swap_wait);
    }
}
