use aura_chain_sdk::aura::bme::v1::MsgMintAct;
use aura_chain_sdk::aura::identity::v1::{
    Custody as ChainCustody, Identity, IdentityStatus, QueryIdentityByNameRequest,
};
use aura_chain_sdk::aura::service::v1::QueryServiceByAddressRequest;
use aura_chain_sdk::aura::xs3::v1::MsgCreateBucket;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, DecimalString, Failure, SafeInteger};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::bme::params as bme_params;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{
    IDENTITY_BY_NAME, IDENTITY_NOT_FOUND, hosting_account, identity_acting_as, organization_id,
    valid_attestation_kinds,
};
use x_ports::chain::oracle::akt_twap;
use x_ports::chain::service::{SERVICE_BY_ADDRESS, SERVICE_NOT_FOUND, services_of_identity};
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::{bucket_by_address, params};
use x_ports::chain::{ChainError, ChainRead, Estimate, TxMessage};
use xs3_format::{ADDRESS_MAX_LENGTH, BUCKET_NAME_MAX_LENGTH, BucketTarget};

use crate::bucket::{Custody, ReplicaMode, coin_of, identity_of};
use crate::funding::Payments;
use crate::hosting::{GrantState, Hosting, inner_types};
use crate::placement::{ChosenBy, Placement, parse_backup, provider_of};
use crate::ports::S3PortsRead;
use crate::quota;
use crate::reference::bucket_target;
/// The plan shares the request and the errors of its command.
use crate::routes::_command::mb::refusal_of;
pub use crate::routes::_command::mb::{Error, Request, RequireTee};
use crate::swap::{ACT, AKT, Burn, PRICE_THRESHOLD_BPS, Rule, parse_price};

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
    /// `bucket_without_replicas`.
    pub code: String,
    pub text: String,
}

/// What the hosting account pays in ACT, what it holds, and the swap of AKT that makes up the
/// shortfall (ID-71, XS-59). The fees of the transactions are the acting key's and are no part of
/// it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Funding)]
pub struct Funding {
    /// What the steps take from the hosting account in ACT: the deposit when the module names it
    /// in ACT. The reserves of the replicas join it with the step that makes them.
    pub act_needed: DecimalString,
    /// What the hosting account can spend in ACT now.
    pub act_held: DecimalString,
    /// What it lacks: the amount the plan binds.
    pub act_shortfall: DecimalString,
    /// The swap that closes the shortfall; `null` when the account holds enough ACT.
    pub swap: Option<SwapPlan>,
}

/// The swap of AKT for ACT as the plan binds it (decision H1 of the owner): the shortfall and the
/// most AKT the swap may burn, which is the burn at a price lowered by the threshold. The exact
/// price and the exact burn are not here, since they move with the oracle: the command computes
/// the burn at the price of its moment and refuses `swap_price_moved` when it would exceed the
/// ceiling.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbSwapPlan)]
pub struct SwapPlan {
    /// The most AKT the swap burns.
    pub burn_ceiling: Coin,
    /// The price of one AKT in dollars the ceiling is computed at: the oracle's price lowered by
    /// half of `price_threshold_bps` and brought down to a grid whose step is the other half, so
    /// that it is at most `price_threshold_bps` below the oracle's price and moves only when the
    /// oracle's price crosses a point of the grid.
    pub price_bound: String,
    /// How far the price may fall before the ceiling no longer holds: 1% (owner's decision H1).
    pub price_threshold_bps: u32,
    /// The module's spread of a mint, in basis points.
    pub mint_spread_bps: u32,
    /// The least ACT the module mints; a smaller mint is cancelled.
    pub min_mint: DecimalString,
    /// Whether the shortfall is below the module's minimum, so that the swap is the one that
    /// mints the minimum and ACT is left over.
    pub raised_to_min_mint: bool,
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
}

/// A transaction the command signs: what it does, the gas it asks for and the fee it pays, which
/// the command signs as the plan shows (the one function of every plan).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbTransaction)]
pub struct PlannedTransaction {
    pub what: TransactionKind,
    pub gas: SafeInteger,
    pub fee: Coin,
    /// Whether the gas is the plan's assumption (`CREATE_GAS_EXPECTED`) and not a simulation: a
    /// create that follows a swap cannot be simulated before the swap is in a block.
    pub gas_assumed: bool,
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
    /// What the hosting account pays in ACT and the swap that makes up what it lacks.
    pub funding: Funding,
    /// The transactions of the command, in order, with their gas and fee.
    pub transactions: Vec<PlannedTransaction>,
    /// What the hosting account pays for the bucket itself, in the module's denomination.
    pub deposit: Coin,
    /// The primary replica, `sync` always (XS-75).
    pub primary: Placement,
    /// The backups; none for `--no-backups`.
    pub backups: Vec<Placement>,
    pub hosting: Hosting,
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

    Ok(Named { primary, backups })
}

/// The primary: the provider named, the one that runs the service of `--near`, or the one that
/// runs the identity's single service.
async fn primary_of(
    chain: &ChainRead,
    request: &Request,
    named: &Named,
    identity: &Identity,
) -> Result<Placement, Refused<Error>> {
    let sync = |provider: String, chosen_by| Placement {
        provider: Some(provider),
        mode: ReplicaMode::Sync,
        chosen_by,
    };
    if let Some(primary) = &named.primary {
        return Ok(sync(primary.to_string(), ChosenBy::Flag));
    }

    if let Some(address) = &request.near {
        let query = QueryServiceByAddressRequest {
            address: address.clone(),
        };
        let found = match chain.query(SERVICE_BY_ADDRESS, &query).await {
            Ok(found) => found,
            Err(ChainError::Refused(refusal))
                if refusal.is_not_found()
                    || refusal.registered_in(&[SERVICE_NOT_FOUND]).is_some() =>
            {
                return Err(Error::ServiceNotFound {
                    address: address.clone(),
                }
                .into());
            }
            Err(error) => return Err(Failure::from(error).into()),
        };
        let service = found
            .service
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no service"))?;

        return match provider_of(chain, &service).await? {
            Ok(provider) => Ok(sync(provider, ChosenBy::Near)),
            Err(reason) => Err(Error::NearUnknown { reason }.into()),
        };
    }

    let services = services_of_identity(chain, identity.id)
        .await
        .map_err(Failure::from)?;
    match services.as_slice() {
        [service] => match provider_of(chain, service).await? {
            Ok(provider) => Ok(sync(provider, ChosenBy::ServiceLease)),
            Err(reason) => Err(Error::NearUnknown { reason }.into()),
        },
        [] => Err(Error::NearUnknown {
            reason: format!("the identity {} has no service", identity.name),
        }
        .into()),
        _ => Err(Error::NearUnknown {
            reason: format!(
                "the identity {} has {} services, and none is the one",
                identity.name,
                services.len()
            ),
        }
        .into()),
    }
}

/// The backups of the plan: those named, none for `--no-backups`, otherwise one `sync` backup
/// whose provider the cheapest bid decides.
fn backups_of(request: &Request, named: &Named) -> Vec<Placement> {
    if request.no_backups {
        return Vec::new();
    }
    if request.backup.is_empty() {
        return vec![Placement {
            provider: None,
            mode: ReplicaMode::Sync,
            chosen_by: ChosenBy::CheapestBid,
        }];
    }

    named
        .backups
        .iter()
        .map(|(provider, mode)| Placement {
            provider: Some(provider.to_string()),
            mode: *mode,
            chosen_by: ChosenBy::Flag,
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
    pub swap_estimate: Option<Estimate>,
    pub create_estimate: Estimate,
    /// Whether `create_estimate` is the plan's assumed gas, which the command checks against a
    /// simulation once the swap is in a block.
    pub create_assumed: bool,
}

/// The gas the plan assumes for the `MsgHostingExec` of a `MsgCreateBucket` that follows a swap,
/// which cannot be simulated before the swap settles; a create that the plan can simulate is
/// simulated. Measured on the full application (aura-node ab48dc4d,
/// `app/bucket_create_gas_test.go`, simulation / block, after the swap by the same key): a typical
/// bucket 104 187 / 102 213, the heaviest `mb` can ask for (an identity in a space, labels of 32
/// characters, two copies, the identity's second bucket) 110 138 / 108 164. This is the heaviest
/// times 1.5, rounded up to 10 000. The signer after a swap is always the organization's active
/// key directly (BU-30), never a delegated key's `MsgExec`, so that heavier case does not apply.
/// `create_gas_over_expected` stops a transaction the plan could not cover.
pub const CREATE_GAS_EXPECTED: u64 = 170_000;

/// What the oracle and the module `bme` say of a swap now: the burn at the price of this moment,
/// and the ceiling the plan binds.
pub(crate) struct Quote {
    /// The least burn at the current price.
    pub burn: Burn,
    /// The burn at the bound price: the most the plan allows.
    pub ceiling: Burn,
    pub rule: Rule,
    pub bound: Rule,
}

/// The swap that gives the hosting account the `shortfall` of ACT it lacks, as the chain's `bme`
/// computes a mint: the module's spread and minimum and the oracle's price of AKT are read from
/// the chain, the burn is the least that leaves the account at least the shortfall after the
/// spread with a mint that reaches the minimum, and the ceiling is the same at the price lowered
/// by [`PRICE_THRESHOLD_BPS`].
pub(crate) async fn quote(chain: &ChainRead, shortfall: u128) -> Result<Quote, Refused<Error>> {
    let unavailable = |reason: String| Refused::from(Error::SwapPriceUnavailable { reason });
    let bme = bme_params(chain).await.map_err(Failure::from)?;
    let (twap, healthy) = akt_twap(chain).await.map_err(Failure::from)?;
    if !healthy {
        return Err(unavailable(format!(
            "the oracle's feed of the price of AKT is not healthy (TWAP {twap}), and the module \
             refuses a swap at such a price"
        )));
    }
    let price = parse_price(&twap).map_err(unavailable)?;
    let min_mint = match bme.min_mint.iter().find(|coin| coin.denom == ACT) {
        Some(coin) => coin.amount.parse::<u128>().map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the minimum mint {:?} of {ACT}, which is no amount",
                coin.amount
            ))
        })?,
        None => 0,
    };
    let rule = Rule {
        price,
        mint_spread_bps: bme.mint_spread_bps,
        min_mint,
    };
    let sized = |rule: &Rule| {
        rule.least_burn(shortfall).ok_or_else(|| {
            unavailable(format!(
                "no swap of AKT gives {shortfall} {ACT} at the price {twap} and the spread of {} \
                 basis points",
                bme.mint_spread_bps
            ))
        })
    };
    let bound = rule.bound(PRICE_THRESHOLD_BPS).ok_or_else(|| {
        unavailable(format!(
            "the price {twap} of AKT is too low to bind a swap to"
        ))
    })?;

    Ok(Quote {
        burn: sized(&rule)?,
        ceiling: sized(&bound)?,
        rule,
        bound,
    })
}

fn decimal_of(amount: u128) -> Result<DecimalString, Failure> {
    u64::try_from(amount)
        .map(DecimalString::from)
        .map_err(|_| NODE_ANSWER_UNREADABLE.failure(format!("{amount} is too large to show")))
}

pub(crate) fn akt_coin(amount: u128) -> ChainCoin {
    ChainCoin {
        denom: AKT.to_owned(),
        amount: amount.to_string(),
    }
}

/// The plan of `s3 mb`, the one function of the plan query and of its command: every flag
/// resolved, the address checked against the limit of S3, what the chain says of the name, the
/// identity, the organization's hosting account and the grant that opens it to the acting key. The
/// bids that choose a default backup and the amounts of the deployments are not read, so the
/// plan does not name them.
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
    if bucket_by_address(chain, &address.to_string())
        .await
        .map_err(Failure::from)?
        .is_some()
    {
        return Err(Error::BucketNameTaken {
            address: address.to_string(),
        }
        .into());
    }

    let primary = primary_of(chain, request, &named, &identity).await?;
    let backups = backups_of(request, &named);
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
    let deposit = params(chain)
        .await
        .map_err(Failure::from)?
        .bucket_deposit
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no bucket deposit"))?;
    let hosting_account = hosting_account(organization_identity.id);
    let payments = Payments::of(&deposit)?;
    let act_held = spendable_balance(chain, &hosting_account, ACT).await?;
    let act_shortfall = payments.act().saturating_sub(act_held);
    // BU-30: a swap spends AKT, which no budget governs, so the chain reverts one that goes
    // through a grant or a delegated key; only the organization's active key swaps, directly.
    // The refusal needs no price, so it comes before the oracle is asked.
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
    let quoted = match act_shortfall {
        0 => None,
        shortfall => Some(quote(chain, shortfall).await?),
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
                     the swap that supplies the ACT of the deposit may burn"
                ),
                (false, true) => "the most the swap that supplies the ACT of the bucket's deposit \
                                  may burn"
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
        inner_types(),
    )
    .await?;

    let mut warnings = Vec::new();
    let custody = request.custody.unwrap_or(Custody::Platform);
    let require_tee = request.require_tee != Some(RequireTee::False);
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
    if request.no_backups {
        warnings.push(Warning {
            code: "no_backups".to_owned(),
            text: "the bucket has only its primary: losing the primary's provider or its \
                   storage loses the data (XS-75)"
                .to_owned(),
        });
    }

    warnings.push(Warning {
        code: "bucket_without_replicas".to_owned(),
        text: "this command makes the bucket and not its replicas, their deployments and leases, \
               or its primary: those come with the steps after it, and the command says so in \
               `unfinished`"
            .to_owned(),
    });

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

    // The fees: every transaction is simulated, and its estimate is the one the command signs
    // (x-spec 05-lancuch, "Plan i opłata"). The create that follows a swap cannot be simulated
    // before the swap is in a block, so its gas is the plan's named assumption; the command
    // simulates it after the swap and refuses a transaction that uses more. A create whose grant
    // is missing cannot be simulated either, since the chain would refuse it.
    let signers = [key.label.clone()];
    let create_transaction = hosting.exec(&[TxMessage::of(&message)]);
    // The swap is simulated with the burn ceiling, which holds within a cell of the price grid,
    // not with the burn of the moment: the gas it shows, and so the fee and the plan's digest,
    // then do not move with the oracle's price. The command signs the burn of its moment with
    // this gas.
    let swap_transaction = quoted.as_ref().map(|quote| {
        hosting.direct(&[TxMessage::of(&MsgMintAct {
            owner: hosting.account.clone(),
            to: hosting.account.clone(),
            coins_to_burn: Some(akt_coin(quote.ceiling.amount)),
        })])
    });
    let swap_estimate = match &swap_transaction {
        Some(transaction) => Some(
            chain
                .estimate(&signers, std::slice::from_ref(transaction))
                .await
                .map_err(Failure::from)?,
        ),
        None => None,
    };
    let create_assumed = swap_transaction.is_some() || hosting.grant == GrantState::Missing;
    let create_estimate = if create_assumed {
        chain.estimate_of_gas(CREATE_GAS_EXPECTED)?
    } else {
        chain
            .estimate(&signers, std::slice::from_ref(&create_transaction))
            .await
            .map_err(|error| refusal_of(error, &address.to_string()))?
    };

    // The acting key, or the key it acts for, pays both fees: the chain takes the fee of a
    // transaction before it runs it, so a fee the key cannot pay stops the command after the swap.
    let fee_denom = create_estimate.fee().denom.clone();
    let fees: u128 = [Some(&create_estimate), swap_estimate.as_ref()]
        .into_iter()
        .flatten()
        .map(|estimate| estimate.fee().amount.as_str().parse::<u128>().unwrap_or(0))
        .sum();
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
    for (what, estimate, assumed) in [
        (TransactionKind::Swap, swap_estimate.as_ref(), false),
        (
            TransactionKind::Create,
            Some(&create_estimate),
            create_assumed,
        ),
    ] {
        if let Some(estimate) = estimate {
            transactions.push(PlannedTransaction {
                what,
                gas: SafeInteger::try_from(estimate.gas_wanted())?,
                fee: estimate.fee().clone(),
                gas_assumed: assumed,
            });
        }
    }
    let signer_text = format!(
        "the acting key `{}` ({}) signs it through the call's signer",
        key.label,
        key.address()
    );

    let mut steps = Vec::new();
    if hosting.grant == GrantState::Missing {
        steps.push(format!(
            "FIRST, outside this plan: the active key {} of the organization grants the acting \
             key {acting} MsgHostingExec for {} (aura-spec ID-80); without it the chain refuses \
             every step below",
            hosting.signer,
            hosting.lacking.join(", ")
        ));
    }
    if let (Some(quote), Some(estimate)) = (&quoted, &swap_estimate) {
        steps.push(format!(
            "swap AKT for ACT in bme with MsgMintACT, sent directly as MsgHostingExec by the \
             organization's active key, never through a grant (BU-30), from the hosting account \
             {}: the least AKT that gives the {act_shortfall} ACT it lacks after the module's \
             spread of {} basis points at the oracle's price of the moment, and never more than \
             {} {AKT}, the burn at a price at most {}% lower{}; {signer_text}, asking {} gas for \
             a fee of {} {}; then wait until the module settles it at an epoch block (ID-71)",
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
    steps.push(format!(
        "create the bucket {address} of the identity {} with MsgCreateBucket through \
         MsgHostingExec, the hosting account paying the deposit of {} {} (ID-74, XS-59): custody \
         {}, require_tee {require_tee}, min_copies {min_copies}; {signer_text}, asking {} gas{} \
         for a fee of {} {}",
        identity.name,
        deposit.amount,
        deposit.denom,
        match custody {
            Custody::Platform => "platform",
            Custody::Owner => "owner",
        },
        create_estimate.gas_wanted(),
        if create_assumed {
            " (the plan's assumption, which the command checks by a simulation after the swap)"
        } else {
            ""
        },
        create_estimate.fee().amount,
        create_estimate.fee().denom,
    ));
    let replicas = std::iter::once(("primary", &primary))
        .chain(backups.iter().map(|backup| ("backup", backup)));
    for (role, placement) in replicas {
        steps.push(format!(
            "NOT YET, a later step: the {role} replica, {} {}, with a volume of {}: \
             MsgCreateDeployment of the fixed group of XS-12, MsgCreateLease without a manifest, \
             MsgDeclareReplica",
            match placement.mode {
                ReplicaMode::Sync => "sync",
                ReplicaMode::Async => "async",
            },
            describe(placement),
            quota::text_of(quota_bytes)
        ));
    }
    steps.push(
        "NOT YET, a later step: set the primary with MsgUpdateBucket, a plain transaction of the \
         acting key (XS-41)"
            .to_owned(),
    );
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
        funding: Funding {
            act_needed: decimal_of(payments.act())?,
            act_held: decimal_of(act_held)?,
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
        note: FILE_NAMES_NOTE.to_owned(),
        warnings,
    };

    Ok(Planned {
        plan,
        message,
        swap,
        swap_estimate,
        create_estimate,
        create_assumed,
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
