//! A service and its address as the router's contract shows them.

use aura_chain_sdk::aura::service::v1::Service as ChainService;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

/// A service of the registry.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = Service)]
pub struct Service {
    /// The service's number on the chain.
    pub id: DecimalString,
    /// `<identity>:<name>`, e.g. `acme:public`.
    pub address: String,
    /// The identity the service belongs to.
    pub identity: String,
    pub name: String,
    /// `xagent`, `xmcp`, `xserver` or `xautomation`; `null` for a sealed service.
    pub kind: Option<String>,
    /// The hash of the service's off-chain description, hex; `null` for a sealed service.
    pub capabilities_hash: Option<String>,
    pub sealed: bool,
    /// What the service locked.
    pub deposit: Coin,
}

impl Service {
    pub fn of_chain(identity: &str, service: ChainService) -> Result<Self, Failure> {
        let kind = Some(service.kind).filter(|kind| !kind.is_empty());
        let capabilities_hash =
            Some(hex::encode(&service.capabilities_hash)).filter(|hash| !hash.is_empty());

        Ok(Self {
            id: DecimalString::from(service.id),
            address: format!("{identity}:{}", service.name),
            identity: identity.to_owned(),
            name: service.name,
            kind,
            capabilities_hash,
            sealed: service.sealed,
            deposit: coin_of(service.deposit)?,
        })
    }
}

/// A coin of the chain as the contract shows it.
pub fn coin_of(coin: Option<ChainCoin>) -> Result<Coin, Failure> {
    let coin = coin.unwrap_or_default();

    Ok(Coin {
        amount: DecimalString::parse(&coin.amount)
            .map_err(|problem| NODE_ANSWER_UNREADABLE.failure(problem))?,
        denom: coin.denom,
    })
}

/// A service's address split into its identity and its name: `<identity>:<name>`, both parts
/// present.
pub fn split_address(address: &str) -> Result<(&str, &str), String> {
    match address.split_once(':') {
        Some((identity, name))
            if !identity.is_empty() && !name.is_empty() && !name.contains(':') =>
        {
            Ok((identity, name))
        }
        _ => Err(format!(
            "{address:?} is no service address: `<identity>:<name>`, e.g. `acme:public`"
        )),
    }
}
