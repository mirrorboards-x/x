//! An identity and the role of a key of it, as the router's contract shows them.

use aura_chain_sdk::aura::identity::v1::{Identity as ChainIdentity, IdentityStatus};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

/// An identity of the registry.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = Identity)]
pub struct Identity {
    /// The identity's number on the chain.
    pub id: DecimalString,
    /// The identity's name, e.g. `acme` or `acme/agent`.
    pub name: String,
    /// `enabled`, `disabled` or `deleted`.
    pub status: String,
    /// The key that controls the identity, `aura1…`.
    pub control_key: String,
    /// The key that acts for the identity, `aura1…`; `null` until one is accepted.
    pub active_key: Option<String>,
    /// An active key offered and not yet accepted.
    pub pending_active_key: Option<String>,
    /// A control key offered and not yet accepted.
    pub pending_control_key: Option<String>,
    /// What the identity locked.
    pub deposit: Coin,
}

impl Identity {
    pub fn of_chain(identity: ChainIdentity) -> Result<Self, Failure> {
        let status = match IdentityStatus::try_from(identity.status) {
            Ok(IdentityStatus::Enabled) => "enabled",
            Ok(IdentityStatus::Disabled) => "disabled",
            Ok(IdentityStatus::Deleted) => "deleted",
            Ok(IdentityStatus::Unspecified) | Err(_) => "unspecified",
        };
        let present = |address: String| Some(address).filter(|address| !address.is_empty());

        Ok(Self {
            id: DecimalString::from(identity.id),
            name: identity.name,
            status: status.to_owned(),
            control_key: identity.control_key,
            active_key: present(identity.active_key),
            pending_active_key: present(identity.pending_active_key),
            pending_control_key: present(identity.pending_control_key),
            deposit: coin_of(identity.deposit)?,
        })
    }
}

/// A coin of the chain as the contract shows it.
pub fn coin_of(coin: Option<aura_chain_sdk::cosmos::base::v1beta1::Coin>) -> Result<Coin, Failure> {
    let coin = coin.unwrap_or_default();

    Ok(Coin {
        amount: DecimalString::parse(&coin.amount)
            .map_err(|problem| NODE_ANSWER_UNREADABLE.failure(problem))?,
        denom: coin.denom,
    })
}

/// The role of a key of an identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = IdentityKeyRole)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The key that acts for the identity and grants its delegated keys.
    Active,
    /// The key that replaces the identity's keys; a top-level identity's only.
    Control,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Control => "control",
        }
    }
}
