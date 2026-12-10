//! The identity and service modules of Aura on the substitute node, in memory: the queries and
//! messages the routers of `x` use (`MsgCreateIdentity`, `MsgOfferKey`, `MsgAcceptKey`,
//! `MsgCreateService`), with the rules that decide their answers (aura-spec,
//! `identities.typ` and `services.typ`, as far as `x` sees them). A creation takes what it costs
//! from the signer, as the modules do: an identity its name's price and its deposit, a service
//! its deposit. The node keeps the modules' state, so a transaction a message of fails changes
//! none of it.

use std::cell::RefCell;
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1 as identity;
use aura_chain_sdk::aura::service::v1 as service;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use x_core::Address;
use x_ports::chain::identity::{
    CODESPACE as IDENTITY_CODESPACE, IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME,
};
use x_ports::chain::{QueryMethod, RegisteredError};

use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SubstituteNode,
    page_of,
};

/// An error of a module of Aura, as its `types/errors.go` registers it.
const fn module_error(
    codespace: &'static str,
    code: u32,
    description: &'static str,
    grpc: GrpcCode,
) -> NodeError {
    NodeError {
        registered: RegisteredError {
            codespace,
            code,
            description,
        },
        grpc,
    }
}

/// The errors of the identity module the substitute refuses with.
pub const IDENTITY_NOT_FOUND: NodeError = NodeError {
    registered: x_ports::chain::identity::IDENTITY_NOT_FOUND,
    grpc: GrpcCode::NotFound,
};
pub const IDENTITY_INVALID_NAME: NodeError = module_error(
    IDENTITY_CODESPACE,
    3,
    "invalid name",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_NAME_TAKEN: NodeError =
    module_error(IDENTITY_CODESPACE, 4, "name taken", GrpcCode::AlreadyExists);
pub const IDENTITY_KEY_IN_USE: NodeError =
    module_error(IDENTITY_CODESPACE, 5, "key in use", GrpcCode::AlreadyExists);
pub const IDENTITY_NOT_ALLOWED: NodeError = module_error(
    IDENTITY_CODESPACE,
    6,
    "not allowed",
    GrpcCode::PermissionDenied,
);
pub const IDENTITY_NOT_TOP_LEVEL: NodeError = module_error(
    IDENTITY_CODESPACE,
    7,
    "not a top-level identity",
    GrpcCode::FailedPrecondition,
);
pub const IDENTITY_NO_KEY_OFFER: NodeError = module_error(
    IDENTITY_CODESPACE,
    13,
    "no key offer",
    GrpcCode::FailedPrecondition,
);
pub const IDENTITY_INVALID_KEY_ROLE: NodeError = module_error(
    IDENTITY_CODESPACE,
    20,
    "invalid key role",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_DISABLED: NodeError = module_error(
    IDENTITY_CODESPACE,
    9,
    "identity disabled",
    GrpcCode::FailedPrecondition,
);
pub const IDENTITY_DELETED: NodeError = module_error(
    IDENTITY_CODESPACE,
    11,
    "identity deleted",
    GrpcCode::FailedPrecondition,
);

/// The errors of the service module the substitute refuses with.
pub const SERVICE_NOT_FOUND: NodeError =
    module_error("service", 2, "service not found", GrpcCode::NotFound);
pub const SERVICE_INVALID_NAME: NodeError = module_error(
    "service",
    3,
    "invalid service name or address",
    GrpcCode::InvalidArgument,
);
pub const SERVICE_NAME_TAKEN: NodeError =
    module_error("service", 4, "service name taken", GrpcCode::AlreadyExists);
pub const SERVICE_INVALID_KIND: NodeError = module_error(
    "service",
    5,
    "invalid service kind",
    GrpcCode::InvalidArgument,
);
pub const SERVICE_INVALID_CAPABILITIES_HASH: NodeError = module_error(
    "service",
    6,
    "invalid capabilities hash",
    GrpcCode::InvalidArgument,
);

/// The kinds of a public service (SV-33), in byte order.
pub const SERVICE_KINDS: [&str; 4] = ["xagent", "xautomation", "xmcp", "xserver"];

const IDENTITY: QueryMethod<identity::QueryIdentityRequest, identity::QueryIdentityResponse> =
    QueryMethod::new("/aura.identity.v1.Query/Identity");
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

/// Whether `text` is a label of ID-25: 1 to 32 characters `a-z`, `0-9` and `-`, starting with a
/// letter, not ending with `-` and without `--`.
pub fn is_label(text: &str) -> bool {
    let bytes = text.as_bytes();

    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && !text.contains("--")
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Whether `name` is a top-level name: one label of 3 to 32 characters (ID-25).
pub fn is_top_level_name(name: &str) -> bool {
    name.len() >= 3 && is_label(name)
}

/// `ErrInvalidName` unless `name` is a top-level name, as `ValidateTopLevelName` refuses.
fn validate_top_level_name(name: &str) -> Result<(), NodeRefusal> {
    if !is_top_level_name(name) {
        return Err(IDENTITY_INVALID_NAME.wrap(format!("{name:?} is not a top-level name")));
    }

    Ok(())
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

#[derive(Clone, Default)]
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

    /// The controller of `identity` now, as `isController` decides it (ID-51): its control key,
    /// or for an owned identity the active key of its owner.
    fn controller_of(&self, identity: &identity::Identity) -> String {
        if identity.owner_id == 0 {
            return identity.control_key.clone();
        }

        self.identities
            .iter()
            .find(|owner| owner.id == identity.owner_id)
            .map(|owner| owner.active_key.clone())
            .unwrap_or_default()
    }

    /// The identity whose active key is `address`, as `identityByActiveKey` finds it.
    fn identity_acting_as(&self, address: &str) -> Result<&identity::Identity, NodeRefusal> {
        self.identities
            .iter()
            .find(|identity| identity.active_key == address)
            .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("{address} is not an active key")))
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

        let registry = aura.registry.clone();
        node.keep_module_state(move || -> RestoreState {
            let saved = registry.borrow().clone();
            let registry = registry.clone();

            Box::new(move || *registry.borrow_mut() = saved)
        });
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

    /// Adds an identity of the space of the identity `owner`, as if its owner's active key had
    /// created it: enabled, with no control key, its active key accepted.
    pub fn add_owned_identity(&self, name: &str, owner: &str, active_key: &Address) -> u64 {
        let mut registry = self.registry.borrow_mut();
        let owner_id = registry
            .identity_named(owner)
            .map(|owner| owner.id)
            .expect("an owned identity's owner exists");
        let id = registry.identities.len() as u64 + 1;

        registry.identities.push(identity::Identity {
            id,
            name: name.to_owned(),
            owner_id,
            active_key: active_key.as_str().to_owned(),
            status: identity::IdentityStatus::Enabled as i32,
            deposit: Some(coin(0)),
            ..Default::default()
        });

        id
    }

    /// Offers `key` the role `role` of the identity `name`, as its control key does with
    /// `MsgOfferKey`: the offer's issuer is the identity's control key.
    pub fn offer_key(&self, name: &str, role: identity::KeyRole, key: &Address) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("a key is offered by an identity that exists");
        let issuer = found.control_key.clone();

        match role {
            identity::KeyRole::Active => {
                found.pending_active_key = key.as_str().to_owned();
                found.pending_active_issuer = issuer;
            }
            identity::KeyRole::Control => {
                found.pending_control_key = key.as_str().to_owned();
                found.pending_control_issuer = issuer;
            }
            identity::KeyRole::Unspecified => panic!("a key is offered in a role"),
        }
    }

    /// Deletes the identity `name`, as its controller does with `MsgDeleteIdentity`: it keeps
    /// its name and number as a tombstone, with no keys, no offers and no deposit.
    pub fn delete_identity(&self, name: &str) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("an identity that exists is deleted");

        *found = identity::Identity {
            id: found.id,
            name: found.name.clone(),
            owner_id: found.owner_id,
            status: identity::IdentityStatus::Deleted as i32,
            deposit: Some(coin(0)),
            ..Default::default()
        };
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
        node.answer_query(IDENTITY, move |request| {
            let registry = registry.borrow();
            let found = registry
                .identities
                .iter()
                .find(|identity| identity.id == request.identity_id)
                .cloned()
                .ok_or_else(|| {
                    IDENTITY_NOT_FOUND.wrap(format!("identity {}", request.identity_id))
                })?;

            Ok(identity::QueryIdentityResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITY_BY_NAME, move |request| {
            let registry = registry.borrow();
            let found = registry
                .identity_named(&request.name)
                .cloned()
                .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("name {:?}", request.name)))?;

            Ok(identity::QueryIdentityByNameResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITY_BY_ACTIVE_KEY, move |request| {
            let registry = registry.borrow();
            let found = registry.identity_acting_as(&request.address)?.clone();

            Ok(identity::QueryIdentityByActiveKeyResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITIES_BY_CONTROL_KEY, move |request| {
            let identities: Vec<_> = registry
                .borrow()
                .identities
                .iter()
                .filter(|identity| identity.control_key == request.address)
                .cloned()
                .collect();
            let (identities, page) = page_of(&identities, request.pagination.as_ref())?;

            Ok(identity::QueryIdentitiesByControlKeyResponse {
                identities,
                pagination: Some(page),
            })
        });

        node.answer_query(NAME_PRICE, move |request| {
            validate_top_level_name(&request.name)?;

            Ok(identity::QueryNamePriceResponse {
                price: Some(coin(name_price(&request.name))),
                deposit: Some(coin(TOP_LEVEL_DEPOSIT)),
            })
        });

        let registry = self.registry.clone();
        node.answer_message(
            |message: &identity::MsgCreateIdentity| message.control_key.clone(),
            |message: &identity::MsgCreateIdentity| validate_top_level_name(&message.name),
            move |signer: &Address, bank: &Bank<'_>, message: identity::MsgCreateIdentity| {
                let mut registry = registry.borrow_mut();
                if registry.identity_named(&message.name).is_some() {
                    return Err(IDENTITY_NAME_TAKEN.wrap(format!("{:?}", message.name)));
                }

                let is_in_use = registry
                    .identities
                    .iter()
                    .any(|identity| identity.active_key == message.active_key);
                if is_in_use {
                    return Err(IDENTITY_KEY_IN_USE
                        .wrap(format!("{} is an active key", message.active_key)));
                }

                let id = registry.identities.len() as u64 + 1;
                bank.take(signer, DENOM, name_price(&message.name) + TOP_LEVEL_DEPOSIT)?;

                // ID-47: an active key equal to the signer is accepted at once; another one waits
                // for its owner to accept it, offered by the control key.
                let accepted_at_once = message.active_key == signer.as_str();
                let (active_key, pending_active_key, pending_active_issuer) = if accepted_at_once {
                    (message.active_key, String::new(), String::new())
                } else {
                    (
                        String::new(),
                        message.active_key,
                        message.control_key.clone(),
                    )
                };
                registry.identities.push(identity::Identity {
                    id,
                    name: message.name,
                    control_key: message.control_key,
                    active_key,
                    pending_active_key,
                    pending_active_issuer,
                    status: identity::IdentityStatus::Enabled as i32,
                    deposit: Some(coin(TOP_LEVEL_DEPOSIT)),
                    ..Default::default()
                });

                Ok(identity::MsgCreateIdentityResponse { identity_id: id })
            },
        );

        let registry = self.registry.clone();
        node.answer_message(
            |message: &identity::MsgOfferKey| message.signer.clone(),
            validate_offer_key,
            move |signer: &Address, _bank: &Bank<'_>, message: identity::MsgOfferKey| {
                let mut registry = registry.borrow_mut();
                let role = identity::KeyRole::try_from(message.role)
                    .unwrap_or(identity::KeyRole::Unspecified);
                let found = registry
                    .identities
                    .iter()
                    .find(|identity| identity.id == message.identity_id)
                    .cloned()
                    .ok_or_else(|| {
                        IDENTITY_NOT_FOUND.wrap(format!("identity {}", message.identity_id))
                    })?;
                // `controlledIdentity`: live, top-level for a control key, offered by its
                // controller (ID-43, ID-44).
                if found.status == identity::IdentityStatus::Deleted as i32 {
                    return Err(IDENTITY_DELETED.wrap(format!("identity {}", found.id)));
                }
                if role == identity::KeyRole::Control && found.owner_id != 0 {
                    return Err(IDENTITY_NOT_TOP_LEVEL
                        .wrap(format!("identity {} has no control key", found.id)));
                }
                if registry.controller_of(&found) != signer.as_str() {
                    return Err(IDENTITY_NOT_ALLOWED
                        .wrap(format!("{signer} does not control identity {}", found.id)));
                }
                match role {
                    identity::KeyRole::Active => {
                        let is_in_use = registry
                            .identities
                            .iter()
                            .any(|identity| identity.active_key == message.key);
                        if is_in_use {
                            return Err(IDENTITY_KEY_IN_USE
                                .wrap(format!("{} is an active key", message.key)));
                        }
                    }
                    _ => {
                        if found.control_key == message.key {
                            return Err(IDENTITY_KEY_IN_USE.wrap(format!(
                                "{} is the control key of identity {}",
                                message.key, found.id
                            )));
                        }
                    }
                }

                let offered = registry
                    .identities
                    .iter_mut()
                    .find(|identity| identity.id == message.identity_id)
                    .expect("the identity was found above");
                // ID-47: a key that signs its own offer accepts it at once.
                let accepted_at_once = message.key == signer.as_str();
                match (role, accepted_at_once) {
                    (identity::KeyRole::Active, true) => {
                        offered.active_key = message.key;
                        offered.pending_active_key.clear();
                        offered.pending_active_issuer.clear();
                    }
                    (identity::KeyRole::Active, false) => {
                        offered.pending_active_key = message.key;
                        offered.pending_active_issuer = signer.to_string();
                    }
                    (_, true) => {
                        offered.control_key = message.key;
                        offered.pending_control_key.clear();
                        offered.pending_control_issuer.clear();
                    }
                    (_, false) => {
                        offered.pending_control_key = message.key;
                        offered.pending_control_issuer = signer.to_string();
                    }
                }

                Ok(identity::MsgOfferKeyResponse {})
            },
        );

        let registry = self.registry.clone();
        node.answer_message(
            |message: &identity::MsgAcceptKey| message.key.clone(),
            validate_accept_key,
            move |_signer: &Address, _bank: &Bank<'_>, message: identity::MsgAcceptKey| {
                let mut registry = registry.borrow_mut();
                let role = identity::KeyRole::try_from(message.role)
                    .unwrap_or(identity::KeyRole::Unspecified);
                let is_in_use = role == identity::KeyRole::Active
                    && registry
                        .identities
                        .iter()
                        .any(|identity| identity.active_key == message.key);
                let controller = registry
                    .identity_named(&message.name)
                    .map(|identity| registry.controller_of(identity))
                    .unwrap_or_default();
                let found = registry
                    .identities
                    .iter_mut()
                    .find(|identity| identity.name == message.name)
                    .ok_or_else(|| IDENTITY_NOT_FOUND.wrap(format!("name {:?}", message.name)))?;
                // `liveIdentityByName`: a deleted identity is a tombstone.
                if found.status == identity::IdentityStatus::Deleted as i32 {
                    return Err(IDENTITY_DELETED.wrap(format!("identity {}", found.id)));
                }

                let (offered, issuer) = match role {
                    identity::KeyRole::Active => {
                        (&found.pending_active_key, &found.pending_active_issuer)
                    }
                    _ => (&found.pending_control_key, &found.pending_control_issuer),
                };
                if *offered != message.key {
                    return Err(IDENTITY_NO_KEY_OFFER.wrap(format!(
                        "identity {} offers no {} key to {}",
                        found.id,
                        role.as_str_name(),
                        message.key
                    )));
                }
                // ID-51: an offer counts only while its issuer still controls the identity.
                if issuer.is_empty() || *issuer != controller {
                    return Err(IDENTITY_NO_KEY_OFFER.wrap(format!(
                        "the {} offer of identity {} was made by {issuer}, no longer its controller",
                        role.as_str_name(),
                        found.id
                    )));
                }
                if is_in_use {
                    return Err(IDENTITY_KEY_IN_USE.wrap(format!("{} is an active key", message.key)));
                }

                match role {
                    identity::KeyRole::Active => {
                        found.active_key = message.key;
                        found.pending_active_key.clear();
                        found.pending_active_issuer.clear();
                    }
                    _ => {
                        found.control_key = message.key;
                        found.pending_control_key.clear();
                        found.pending_control_issuer.clear();
                    }
                }

                Ok(identity::MsgAcceptKeyResponse {})
            },
        );
    }

    fn mount_service(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.answer_query(SERVICE_BY_ADDRESS, move |request| {
            let not_an_address = || {
                SERVICE_INVALID_NAME.wrap(format!("{:?} is not a service address", request.address))
            };
            let (identity_name, name) =
                request.address.split_once(':').ok_or_else(not_an_address)?;
            if identity_name.is_empty() || !is_label(name) {
                return Err(not_an_address());
            }

            let registry = registry.borrow();
            let identity_id = registry
                .identity_named(identity_name)
                .map(|identity| identity.id)
                .ok_or_else(|| {
                    SERVICE_NOT_FOUND.wrap(format!("identity {identity_name:?} does not exist"))
                })?;
            let found = registry
                .services
                .iter()
                .find(|service| service.identity_id == identity_id && service.name == name)
                .cloned()
                .ok_or_else(|| SERVICE_NOT_FOUND.wrap(format!("address {:?}", request.address)))?;

            Ok(service::QueryServiceByAddressResponse {
                service: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(SERVICES_BY_IDENTITY, move |request| {
            let services: Vec<_> = registry
                .borrow()
                .services
                .iter()
                .filter(|service| service.identity_id == request.identity_id)
                .cloned()
                .collect();
            let (services, page) = page_of(&services, request.pagination.as_ref())?;

            Ok(service::QueryServicesByIdentityResponse {
                services,
                pagination: Some(page),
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
            |message: &service::MsgCreateService| message.signer.clone(),
            validate_create_service,
            move |signer: &Address, bank: &Bank<'_>, message: service::MsgCreateService| {
                let mut registry = registry.borrow_mut();

                let identity = registry.identity_acting_as(signer.as_str())?;
                if identity.status == identity::IdentityStatus::Disabled as i32 {
                    return Err(IDENTITY_DISABLED.wrap(format!("identity {}", identity.id)));
                }
                let identity_id = identity.id;

                let is_taken = registry.services.iter().any(|service| {
                    service.identity_id == identity_id && service.name == message.name
                });
                if is_taken {
                    return Err(SERVICE_NAME_TAKEN.wrap(format!(
                        "identity {identity_id} has service {:?}",
                        message.name
                    )));
                }

                let id = registry.services.len() as u64 + 1;
                bank.take(signer, DENOM, SERVICE_DEPOSIT)?;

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

/// `ValidateBasic` of `MsgOfferKey`: two addresses and a role.
fn validate_offer_key(message: &identity::MsgOfferKey) -> Result<(), NodeRefusal> {
    Address::parse(&message.signer)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("signer: {reason}")))?;
    Address::parse(&message.key)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("key: {reason}")))?;
    let role = identity::KeyRole::try_from(message.role).unwrap_or(identity::KeyRole::Unspecified);
    if role == identity::KeyRole::Unspecified {
        return Err(IDENTITY_INVALID_KEY_ROLE.wrap(format!("role {}", message.role)));
    }

    Ok(())
}

/// `ValidateBasic` of `MsgAcceptKey`: an address, a name and a role.
fn validate_accept_key(message: &identity::MsgAcceptKey) -> Result<(), NodeRefusal> {
    Address::parse(&message.key)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("key: {reason}")))?;
    if message.name.is_empty() {
        return Err(IDENTITY_INVALID_NAME.wrap("the name is empty"));
    }
    let role = identity::KeyRole::try_from(message.role).unwrap_or(identity::KeyRole::Unspecified);
    if role == identity::KeyRole::Unspecified {
        return Err(IDENTITY_INVALID_KEY_ROLE.wrap(format!("role {}", message.role)));
    }

    Ok(())
}

/// `ValidateBasic` of `MsgCreateService`: a label for a name, and for a public service a kind of
/// SV-33 and a capabilities hash of 32 bytes.
fn validate_create_service(message: &service::MsgCreateService) -> Result<(), NodeRefusal> {
    if !is_label(&message.name) {
        return Err(SERVICE_INVALID_NAME.wrap(format!("{:?} is not a label", message.name)));
    }
    if message.sealed {
        return Ok(());
    }
    if !SERVICE_KINDS.contains(&message.kind.as_str()) {
        return Err(SERVICE_INVALID_KIND.wrap(format!(
            "{:?} is not one of [{}]",
            message.kind,
            SERVICE_KINDS.join(" ")
        )));
    }
    if message.capabilities_hash.len() != 32 {
        return Err(SERVICE_INVALID_CAPABILITIES_HASH.wrap(format!(
            "the capabilities hash has {} bytes, not 32",
            message.capabilities_hash.len()
        )));
    }

    Ok(())
}
