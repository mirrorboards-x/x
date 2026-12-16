//! Where the replicas of a new bucket go (XS-75, XS-16): the primary and the backups, each with
//! the provider and how it was chosen. A provider is an account address `aura1…`.

use std::collections::BTreeSet;

use aura_chain_sdk::aura::identity::v1::Identity;
use aura_chain_sdk::aura::service::v1::{QueryServiceByAddressRequest, Service};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::provider::{attributes, has_capability, has_volume};
use x_ports::chain::service::{
    SERVICE_BY_ADDRESS, SERVICE_NOT_FOUND, live_bindings, services_of_identity,
};
use x_ports::chain::{ChainError, ChainRead};

use crate::bucket::ReplicaMode;
use crate::replica::DeploymentPlan;

/// How the provider of a replica was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ChosenBy)]
#[serde(rename_all = "snake_case")]
pub enum ChosenBy {
    /// The person named it: `--primary`, or the provider of `--backup`.
    Flag,
    /// The provider that has the live binding of the service of `--near` (XS-16).
    Near,
    /// The provider of the lease of the identity's single service (XS-75).
    ServiceLease,
    /// The cheapest bid of a provider other than the primary's with the attribute
    /// `capabilities/aura/xs3` (XS-12, XS-16), which `mb` takes when it reads the bids; the plan
    /// does not read them, so it has no provider to name.
    CheapestBid,
}

/// One replica of the new bucket.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Placement)]
pub struct Placement {
    /// The provider's account address, `aura1…`; `null` while the cheapest bid decides.
    pub provider: Option<String>,
    pub mode: ReplicaMode,
    pub chosen_by: ChosenBy,
    /// The deployment `mb` makes for the replica, and what it costs the hosting account at most.
    pub deployment: DeploymentPlan,
}

/// A `--backup` value: `<provider>:sync` or `<provider>:async`.
pub fn parse_backup(text: &str) -> Result<(Address, ReplicaMode), String> {
    let (provider, mode) = text.rsplit_once(':').ok_or_else(|| {
        format!("{text:?} is no backup: write `<provider>:sync` or `<provider>:async`")
    })?;
    let mode = match mode {
        "sync" => ReplicaMode::Sync,
        "async" => ReplicaMode::Async,
        _ => {
            return Err(format!(
                "{text:?} is no backup: the mode is `sync` or `async`, not {mode:?}"
            ));
        }
    };
    let provider =
        Address::parse(provider).map_err(|problem| format!("backup {provider:?}: {problem}"))?;

    Ok((provider, mode))
}

/// The provider that runs `service` now: the one provider of its live bindings, or why it is
/// none (`Err`), when it has no live binding or the providers of several.
pub async fn provider_of(
    chain: &ChainRead,
    service: &Service,
) -> Result<Result<String, String>, Failure> {
    let providers: BTreeSet<String> = live_bindings(chain, service.id)
        .await
        .map_err(Failure::from)?
        .into_iter()
        .filter_map(|binding| binding.lease)
        .map(|lease| lease.provider)
        .collect();
    let mut providers = providers.into_iter();

    Ok(match (providers.next(), providers.next()) {
        (Some(provider), None) => Ok(provider),
        (None, _) => Err(format!(
            "the service {} has no live binding, so no provider runs it",
            service.name
        )),
        (Some(_), Some(_)) => Err(format!(
            "the service {} runs at more than one provider",
            service.name
        )),
    })
}

/// Why a replica has no provider, or one that cannot take it: the service `--near` names is no
/// service, no provider is known to run the primary, or a provider named or chosen is no provider
/// of XS3, which the market would never match to a replica's group.
#[derive(Debug)]
pub(crate) enum Unplaceable {
    ServiceNotFound {
        address: String,
    },
    NearUnknown {
        reason: String,
    },
    ProviderNotXs3 {
        provider: String,
        how: String,
        why: String,
    },
    Failed(Failure),
}

impl From<Failure> for Unplaceable {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<ChainError> for Unplaceable {
    fn from(error: ChainError) -> Self {
        Self::Failed(Failure::from(error))
    }
}

/// The primary: the provider `named`, the one that runs the service at the address `near`, or the
/// one that runs the identity's single service.
pub(crate) async fn primary_of(
    chain: &ChainRead,
    named: Option<&Address>,
    near: Option<&str>,
    identity: &Identity,
    deployment: &DeploymentPlan,
) -> Result<Placement, Unplaceable> {
    let sync = |provider: String, chosen_by| Placement {
        provider: Some(provider),
        mode: ReplicaMode::Sync,
        chosen_by,
        deployment: deployment.clone(),
    };
    if let Some(primary) = named {
        return Ok(sync(primary.to_string(), ChosenBy::Flag));
    }

    if let Some(address) = near {
        let query = QueryServiceByAddressRequest {
            address: address.to_owned(),
        };
        let found = match chain.query(SERVICE_BY_ADDRESS, &query).await {
            Ok(found) => found,
            Err(ChainError::Refused(refusal))
                if refusal.is_not_found()
                    || refusal.registered_in(&[SERVICE_NOT_FOUND]).is_some() =>
            {
                return Err(Unplaceable::ServiceNotFound {
                    address: address.to_owned(),
                });
            }
            Err(error) => return Err(Failure::from(error).into()),
        };
        let service = found
            .service
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no service"))?;

        return match provider_of(chain, &service).await? {
            Ok(provider) => Ok(sync(provider, ChosenBy::Near)),
            Err(reason) => Err(Unplaceable::NearUnknown { reason }),
        };
    }

    let services = services_of_identity(chain, identity.id)
        .await
        .map_err(Failure::from)?;
    match services.as_slice() {
        [service] => match provider_of(chain, service).await? {
            Ok(provider) => Ok(sync(provider, ChosenBy::ServiceLease)),
            Err(reason) => Err(Unplaceable::NearUnknown { reason }),
        },
        [] => Err(Unplaceable::NearUnknown {
            reason: format!("the identity {} has no service", identity.name),
        }),
        _ => Err(Unplaceable::NearUnknown {
            reason: format!(
                "the identity {} has {} services, and none is the one",
                identity.name,
                services.len()
            ),
        }),
    }
}

/// Refuses `provider`, named for the replica `placement` of `role`, when it is no registered
/// provider or is none the market would match a replica's group to (XS-12, XS-13): it lacks the
/// attribute of XS3 or the persistent volume of class `xs3`, and its order would never get its
/// bid.
pub(crate) async fn refuse_a_provider_that_cannot_bid(
    chain: &ChainRead,
    role: &str,
    placement: &Placement,
    provider: &str,
) -> Result<(), Unplaceable> {
    let why = match Address::parse(provider) {
        Err(_) => Some("is no account address".to_owned()),
        Ok(address) => match attributes(chain, &address).await? {
            None => Some("is no registered provider".to_owned()),
            Some(held) if !has_capability(&held) => {
                Some("has not the attribute capabilities/aura/xs3=true".to_owned())
            }
            Some(held) if !has_volume(&held) => Some(
                "has no persistent volume of class xs3 (one capabilities/storage/<n> group with \
                 class=xs3 and persistent=true)"
                    .to_owned(),
            ),
            Some(_) => None,
        },
    };
    let Some(why) = why else {
        return Ok(());
    };
    let how = match (placement.chosen_by, role) {
        (ChosenBy::Flag, "primary") => "named with --primary",
        (ChosenBy::Flag, _) => "named with --backup",
        (ChosenBy::Near, _) => "the provider that runs the service of --near",
        (ChosenBy::ServiceLease, _) => "the provider of the lease of the identity's single service",
        (ChosenBy::CheapestBid, _) => "the provider of the cheapest bid",
    };

    Err(Unplaceable::ProviderNotXs3 {
        provider: provider.to_owned(),
        how: how.to_owned(),
        why,
    })
}
