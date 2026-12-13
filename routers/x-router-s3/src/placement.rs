//! Where the replicas of a new bucket go (XS-75, XS-16): the primary and the backups, each with
//! the provider and how it was chosen. A provider is an account address `aura1…`.

use std::collections::BTreeSet;

use aura_chain_sdk::aura::service::v1::Service;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Failure};
use x_ports::chain::ChainRead;
use x_ports::chain::service::live_bindings;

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
