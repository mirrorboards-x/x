//! The identity and service modules of Aura on the substitute node, in memory: the queries and
//! messages the routers of `x` use, with the rules that decide their answers (aura-spec,
//! `identities.typ` and `services.typ`, as far as `x` sees them).

use std::cell::RefCell;
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1 as identity;
use aura_chain_sdk::aura::service::v1 as service;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use x_core::Address;
use x_ports::chain::{
    ChainRefusal, QueryMethod, SDK_CODESPACE, SDK_INVALID_REQUEST, SDK_KEY_NOT_FOUND,
};

use crate::chain_node::SubstituteNode;

/// The codespace of the identity module and its codes `x` meets.
pub const IDENTITY_CODESPACE: &str = "identity";
pub const IDENTITY_NAME_TAKEN: u32 = 4;
pub const IDENTITY_KEY_IN_USE: u32 = 5;
pub const IDENTITY_NOT_ALLOWED: u32 = 6;

/// The codespace of the service module and its codes `x` meets.
pub const SERVICE_CODESPACE: &str = "service";
pub const SERVICE_NAME_TAKEN: u32 = 4;
pub const SERVICE_NOT_ALLOWED: u32 = 7;

const IDENTITY_BY_NAME: QueryMethod<
    identity::QueryIdentityByNameRequest,
    identity::QueryIdentityByNameResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentityByName");
const IDENTITY_BY_ACTIVE_KEY: QueryMethod<
    identity::QueryIdentityByActiveKeyRequest,
    identity::QueryIdentityByActiveKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentityByActiveKey");
const IDENTITIES_BY_CONTROL_KEY: QueryMethod<
    identity::QueryIdentitiesByControlKeyRequest,
    identity::QueryIdentitiesByControlKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentitiesByControlKey");
const NAME_PRICE: QueryMethod<identity::QueryNamePriceRequest, identity::QueryNamePriceResponse> =
    QueryMethod::new("/aura.identity.v1.Query/NamePrice");
const SERVICE_BY_ADDRESS: QueryMethod<
    service::QueryServiceByAddressRequest,
    service::QueryServiceByAddressResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServiceByAddress");
const SERVICES_BY_IDENTITY: QueryMethod<
    service::QueryServicesByIdentityRequest,
    service::QueryServicesByIdentityResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServicesByIdentity");
const SERVICE_PARAMS: QueryMethod<service::QueryParamsRequest, service::QueryParamsResponse> =
    QueryMethod::new("/aura.service.v1.Query/Params");

/// The denomination of every price and deposit.
pub const DENOM: &str = "uakt";

/// The price of a name by its length, as the localnet's parameters say: the longest
/// `min_length` the name reaches decides.
pub const NAME_PRICES: [(u32, u128); 5] = [
    (3, 2_000_000_000),
    (4, 500_000_000),
    (5, 100_000_000),
    (6, 25_000_000),
    (8, 5_000_000),
];

/// The deposit of a top-level identity.
pub const TOP_LEVEL_DEPOSIT: u128 = 5_000_000;

/// The deposit of a service.
pub const SERVICE_DEPOSIT: u128 = 1_000_000;

fn coin(amount: u128) -> ChainCoin {
    ChainCoin {
        denom: DENOM.to_owned(),
        amount: amount.to_string(),
    }
}

fn refusal(codespace: &str, code: u32, log: String) -> ChainRefusal {
    ChainRefusal {
        codespace: codespace.to_owned(),
        code,
        log,
    }
}

fn not_found(log: String) -> ChainRefusal {
    refusal(
        SDK_CODESPACE,
        SDK_KEY_NOT_FOUND,
        format!("{log}: key not found"),
    )
}

/// The price of `name`.
pub fn name_price(name: &str) -> u128 {
    let length = name.chars().count() as u32;

    NAME_PRICES
        .iter()
        .rev()
        .find(|(min_length, _)| length >= *min_length)
        .map(|(_, price)| *price)
        .unwrap_or(NAME_PRICES[0].1)
}

#[derive(Default)]
struct Registry {
    identities: Vec<identity::Identity>,
    services: Vec<service::Service>,
}

impl Registry {
    fn identity_named(&self, name: &str) -> Option<&identity::Identity> {
        self.identities
            .iter()
            .find(|identity| identity.name == name)
    }
}

/// The two modules, mounted on one node.
#[derive(Clone, Default)]
pub struct SubstituteAura {
    registry: Rc<RefCell<Registry>>,
}

impl SubstituteAura {
    /// The modules with no identity and no service, answering on `node`.
    pub fn mount_on(node: &SubstituteNode) -> Self {
        let aura = Self::default();

        aura.mount_identity(node);
        aura.mount_service(node);

        aura
    }

    /// Adds an identity, as if it had been created: enabled, its active key accepted.
    pub fn add_identity(&self, name: &str, control_key: &Address, active_key: &Address) -> u64 {
        let mut registry = self.registry.borrow_mut();
        let id = registry.identities.len() as u64 + 1;

        registry.identities.push(identity::Identity {
            id,
            name: name.to_owned(),
            control_key: control_key.as_str().to_owned(),
            active_key: active_key.as_str().to_owned(),
            status: identity::IdentityStatus::Enabled as i32,
            deposit: Some(coin(TOP_LEVEL_DEPOSIT)),
            ..Default::default()
        });

        id
    }

    /// Adds a public service of the identity `identity_name`.
    pub fn add_service(
        &self,
        identity_name: &str,
        name: &str,
        kind: &str,
        capabilities_hash: &[u8],
    ) -> u64 {
        let mut registry = self.registry.borrow_mut();
        let identity_id = registry
            .identity_named(identity_name)
            .map(|identity| identity.id)
            .expect("a service is added to an identity that exists");
        let id = registry.services.len() as u64 + 1;

        registry.services.push(service::Service {
            id,
            identity_id,
            name: name.to_owned(),
            kind: kind.to_owned(),
            capabilities_hash: capabilities_hash.to_vec().into(),
            sealed: false,
            deposit: Some(coin(SERVICE_DEPOSIT)),
        });

        id
    }

    fn mount_identity(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.answer_query(IDENTITY_BY_NAME, move |request| {
            let registry = registry.borrow();
            let found = registry
                .identity_named(&request.name)
                .cloned()
                .ok_or_else(|| not_found(format!("name {:?}: identity not found", request.name)))?;

            Ok(identity::QueryIdentityByNameResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITY_BY_ACTIVE_KEY, move |request| {
            let registry = registry.borrow();
            let found = registry
                .identities
                .iter()
                .find(|identity| identity.active_key == request.address)
                .cloned()
                .ok_or_else(|| {
                    not_found(format!(
                        "{} is not an active key: identity not found",
                        request.address
                    ))
                })?;

            Ok(identity::QueryIdentityByActiveKeyResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITIES_BY_CONTROL_KEY, move |request| {
            let identities = registry
                .borrow()
                .identities
                .iter()
                .filter(|identity| identity.control_key == request.address)
                .cloned()
                .collect();

            Ok(identity::QueryIdentitiesByControlKeyResponse {
                identities,
                pagination: None,
            })
        });

        node.answer_query(NAME_PRICE, move |request| {
            Ok(identity::QueryNamePriceResponse {
                price: Some(coin(name_price(&request.name))),
                deposit: Some(coin(TOP_LEVEL_DEPOSIT)),
            })
        });

        let registry = self.registry.clone();
        node.answer_message(
            move |signer: &Address, message: identity::MsgCreateIdentity| {
                if message.control_key != signer.as_str() {
                    return Err(refusal(
                        IDENTITY_CODESPACE,
                        IDENTITY_NOT_ALLOWED,
                        "the control key signs the creation: not allowed".to_owned(),
                    ));
                }

                let mut registry = registry.borrow_mut();
                if registry.identity_named(&message.name).is_some() {
                    return Err(refusal(
                        IDENTITY_CODESPACE,
                        IDENTITY_NAME_TAKEN,
                        format!("name {:?}: name taken", message.name),
                    ));
                }

                let is_in_use = registry
                    .identities
                    .iter()
                    .any(|identity| identity.active_key == message.active_key);
                if is_in_use {
                    return Err(refusal(
                        IDENTITY_CODESPACE,
                        IDENTITY_KEY_IN_USE,
                        format!("{} is an active key: key in use", message.active_key),
                    ));
                }

                // ID-47: an active key equal to the signer is accepted at once; another one waits
                // for its owner to accept it.
                let accepted_at_once = message.active_key == signer.as_str();
                let id = registry.identities.len() as u64 + 1;
                registry.identities.push(identity::Identity {
                    id,
                    name: message.name,
                    control_key: message.control_key,
                    active_key: if accepted_at_once {
                        message.active_key.clone()
                    } else {
                        String::new()
                    },
                    pending_active_key: if accepted_at_once {
                        String::new()
                    } else {
                        message.active_key
                    },
                    status: identity::IdentityStatus::Enabled as i32,
                    deposit: Some(coin(TOP_LEVEL_DEPOSIT)),
                    ..Default::default()
                });

                Ok(identity::MsgCreateIdentityResponse { identity_id: id })
            },
        );
    }

    fn mount_service(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.answer_query(SERVICE_BY_ADDRESS, move |request| {
            let Some((identity_name, name)) = request.address.split_once(':') else {
                return Err(refusal(
                    SDK_CODESPACE,
                    SDK_INVALID_REQUEST,
                    format!(
                        "{:?} is not a service address: invalid request",
                        request.address
                    ),
                ));
            };

            let registry = registry.borrow();
            let identity_id = registry
                .identity_named(identity_name)
                .map(|identity| identity.id);
            let found = registry
                .services
                .iter()
                .find(|service| Some(service.identity_id) == identity_id && service.name == name)
                .cloned()
                .ok_or_else(|| {
                    not_found(format!("address {:?}: service not found", request.address))
                })?;

            Ok(service::QueryServiceByAddressResponse {
                service: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(SERVICES_BY_IDENTITY, move |request| {
            let services = registry
                .borrow()
                .services
                .iter()
                .filter(|service| service.identity_id == request.identity_id)
                .cloned()
                .collect();

            Ok(service::QueryServicesByIdentityResponse {
                services,
                pagination: None,
            })
        });

        node.answer_query(SERVICE_PARAMS, move |_request| {
            Ok(service::QueryParamsResponse {
                params: Some(service::Params {
                    service_deposit: Some(coin(SERVICE_DEPOSIT)),
                    max_bindings: 8,
                    max_sealed_size: 4096,
                }),
            })
        });

        let registry = self.registry.clone();
        node.answer_message(
            move |signer: &Address, message: service::MsgCreateService| {
                let mut registry = registry.borrow_mut();

                let identity_id = registry
                    .identities
                    .iter()
                    .find(|identity| identity.active_key == signer.as_str())
                    .map(|identity| identity.id)
                    .ok_or_else(|| {
                        refusal(
                            SERVICE_CODESPACE,
                            SERVICE_NOT_ALLOWED,
                            format!("{signer} is the active key of no identity: not allowed"),
                        )
                    })?;

                let is_taken = registry.services.iter().any(|service| {
                    service.identity_id == identity_id && service.name == message.name
                });
                if is_taken {
                    return Err(refusal(
                        SERVICE_CODESPACE,
                        SERVICE_NAME_TAKEN,
                        format!("name {:?}: service name taken", message.name),
                    ));
                }

                let id = registry.services.len() as u64 + 1;
                registry.services.push(service::Service {
                    id,
                    identity_id,
                    name: message.name,
                    kind: message.kind,
                    capabilities_hash: message.capabilities_hash,
                    sealed: message.sealed,
                    deposit: Some(coin(SERVICE_DEPOSIT)),
                });

                Ok(service::MsgCreateServiceResponse { service_id: id })
            },
        );
    }
}
