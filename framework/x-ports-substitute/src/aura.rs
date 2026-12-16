//! The identity and service modules of Aura on the substitute node, in memory: the queries and
//! messages the routers of `x` use (`MsgCreateIdentity`, `MsgOfferKey`, `MsgAcceptKey`,
//! `MsgCreateService`) and the ones of the hosting account (`MsgDeleteIdentity`,
//! `MsgHostingExec`), with the rules that decide their answers (aura-spec,
//! `identities.typ` and `services.typ`, as far as `x` sees them). A creation takes what it costs
//! as the modules do: an identity takes its name's price and its deposit from the signer, a
//! service its deposit from the hosting account of its organization (SV-9, ID-73), which someone
//! must have funded: anyone can send coins to it. A balance on that account blocks the deletion
//! of its identity and the `IDENTITY` takeover (ID-35, ID-71), and `MsgHostingExec` drains it
//! through `MsgSend`. The hosting account has two denominations, `uact` and `uakt` (ID-73): the
//! node refuses a send to it or from it in another one with `ErrDenomNotAccepted` (`identity`
//! 32), a send to the account of a tombstone with `ErrIdentityDeleted` (`identity` 11), as the
//! application's send restriction of `x/bank` does (`app/types/hosting_restriction.go`), and only
//! the two denominations count for the balance that blocks the deletion and the takeover. The
//! node keeps the modules' state, so a transaction a message of fails changes none of it.
//!
//! The buckets of `xs3` and the swaps in progress of `bme` hold an identity, as the modules mounted
//! on the same node say ([`SubstituteAura::add_holder`], ID-35): they block its deletion. The
//! counter `control_epoch` of a top-level identity starts at 1, as the chain makes it, and nothing
//! raises it, since the `IDENTITY` acceptance is refused (a test sets it,
//! [`SubstituteAura::set_control_epoch`]); an owned identity has the counter of its owner at its
//! creation in `owner_control_epoch`.
//!
//! `taken_over_at` of an identity (ID-68) is empty until a control key is accepted in the mode
//! `WHOLE`, which sets it to the time of the block of the acceptance; a `ROTATE` acceptance
//! leaves it as it was, and an identity in a space, which has no control key, keeps it empty. The
//! `IDENTITY` acceptance, which would set it too, is refused (below).
//!
//! Not modelled: the deletion of a service and so the refund of its deposit to the hosting
//! account (SV-9); deployments of the hosting account, which would block the deletion and the
//! takeover too; the `OriginalVesting` of a vesting account at the hosting
//! address (ID-35), so every coin of the two denominations there counts; the payouts of module
//! accounts to a hosting account (ID-73: they always arrive, a tombstone's account included),
//! because the substitute has none (see `mount_send_restriction`); the sends of IBC transfer.
//!
//! Bindings of a service ([`SubstituteAura::add_binding`], SV-14) and attestations of an identity
//! ([`SubstituteAura::add_attestation`], ID-53) are scripted: the queries `Bindings` and
//! `AttestationsBySubject` answer them, all live and valid, and no message makes or ends one.
//! An attestation does not block the deletion of its identity, as ID-35 says it would.
//!
//! The substitute checks the whole of ID-68 and ID-81, the target behavior, and
//! simulates `ROTATE` and `WHOLE`; it refuses the `IDENTITY` acceptance (ID-69, ID-70, ID-71)
//! after the check of the hosting account's balance. The
//! C1k chain refuses `WHOLE` and `IDENTITY` offers and acceptances, and a price, a refund address
//! or `expected_*` in them, with `Unimplemented` until stage Ł1b; `x` sends none of them.

use std::cell::RefCell;
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1 as identity;
use aura_chain_sdk::aura::service::v1 as service;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use pbjson_types::Timestamp;
use prost::Name as _;
use x_core::Address;
use x_ports::chain::identity::{
    ATTESTATIONS_BY_SUBJECT, CODESPACE as IDENTITY_CODESPACE, IDENTITY_BY_ACTIVE_KEY,
    IDENTITY_BY_ID, IDENTITY_BY_NAME, is_label, is_top_level_name, organization_hosting_account,
};
use x_ports::chain::service::{
    BINDINGS, CODESPACE as SERVICE_CODESPACE, SERVICE_BY_ADDRESS, SERVICE_BY_ID,
    SERVICES_BY_IDENTITY,
};
use x_ports::chain::{QueryMethod, RegisteredError};

use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SDK_INVALID_REQUEST,
    SubstituteNode, paginate, sdk_address,
};
use crate::hosting::{self, Hosted, NoModuleRuns};

/// An error of a module of Aura, as its `types/errors.go` registers it.
pub(crate) const fn module_error(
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
pub const IDENTITY_INVALID_HOSTING_MSG: NodeError = module_error(
    IDENTITY_CODESPACE,
    26,
    "invalid hosting message",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_HOLDS_OBJECTS: NodeError = module_error(
    IDENTITY_CODESPACE,
    12,
    "identity holds objects",
    GrpcCode::FailedPrecondition,
);
pub const IDENTITY_TRANSFER_BLOCKED: NodeError = module_error(
    IDENTITY_CODESPACE,
    25,
    "transfer blocked",
    GrpcCode::FailedPrecondition,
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
pub const IDENTITY_INVALID_TRANSFER_MODE: NodeError = module_error(
    IDENTITY_CODESPACE,
    24,
    "invalid transfer mode",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_INVALID_REFUND_ADDRESS: NodeError = module_error(
    IDENTITY_CODESPACE,
    28,
    "invalid refund address",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_INVALID_TRANSFER_TERMS: NodeError = module_error(
    IDENTITY_CODESPACE,
    29,
    "invalid transfer terms",
    GrpcCode::InvalidArgument,
);
/// The error of the `budget` module that reverts a spend of a coin no budget governs (BU-30).
pub const BUDGET_UNBUDGETED_SPEND: NodeError = module_error(
    "budget",
    19,
    "unbudgeted spend",
    GrpcCode::FailedPrecondition,
);

pub const IDENTITY_DISABLED: NodeError = module_error(
    IDENTITY_CODESPACE,
    9,
    "identity disabled",
    GrpcCode::FailedPrecondition,
);
pub const IDENTITY_DENOM_NOT_ACCEPTED: NodeError = module_error(
    IDENTITY_CODESPACE,
    32,
    "denomination not accepted",
    GrpcCode::InvalidArgument,
);
pub const IDENTITY_DELETED: NodeError = module_error(
    IDENTITY_CODESPACE,
    11,
    "identity deleted",
    GrpcCode::FailedPrecondition,
);

/// Refuses a coin of a denomination other than the two of the hosting account `account`, with
/// the chain's text.
fn accept_denominations(account: &str, denoms: &[&str]) -> Result<(), NodeRefusal> {
    match denoms.iter().find(|denom| !HOSTING_DENOMS.contains(denom)) {
        Some(foreign) => Err(IDENTITY_DENOM_NOT_ACCEPTED.wrap(format!(
            "the hosting account {account} holds only {SETTLEMENT_DENOM} and {DENOM}, not {foreign}"
        ))),
        None => Ok(()),
    }
}

/// The errors of the service module the substitute refuses with.
pub const SERVICE_NOT_FOUND: NodeError = NodeError {
    registered: x_ports::chain::service::SERVICE_NOT_FOUND,
    grpc: GrpcCode::NotFound,
};
pub const SERVICE_INVALID_NAME: NodeError = module_error(
    SERVICE_CODESPACE,
    3,
    "invalid service name or address",
    GrpcCode::InvalidArgument,
);
pub const SERVICE_NAME_TAKEN: NodeError = module_error(
    SERVICE_CODESPACE,
    4,
    "service name taken",
    GrpcCode::AlreadyExists,
);
pub const SERVICE_INVALID_KIND: NodeError = module_error(
    SERVICE_CODESPACE,
    5,
    "invalid service kind",
    GrpcCode::InvalidArgument,
);
pub const SERVICE_INVALID_CAPABILITIES_HASH: NodeError = module_error(
    SERVICE_CODESPACE,
    6,
    "invalid capabilities hash",
    GrpcCode::InvalidArgument,
);

/// The kinds of a public service (SV-33), in byte order.
pub const SERVICE_KINDS: [&str; 4] = ["xagent", "xautomation", "xmcp", "xserver"];

const IDENTITIES_BY_CONTROL_KEY: QueryMethod<
    identity::QueryIdentitiesByControlKeyRequest,
    identity::QueryIdentitiesByControlKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentitiesByControlKey");
const NAME_PRICE: QueryMethod<identity::QueryNamePriceRequest, identity::QueryNamePriceResponse> =
    QueryMethod::new("/aura.identity.v1.Query/NamePrice");
const SERVICE_PARAMS: QueryMethod<service::QueryParamsRequest, service::QueryParamsResponse> =
    QueryMethod::new("/aura.service.v1.Query/Params");

/// The denomination of every price and deposit.
pub const DENOM: &str = "uakt";

/// The settlement denomination, `settlement_denom` of the pricing module (aura-spec PR-4): with
/// [`DENOM`], the staking denomination, the only two denominations a hosting account holds and
/// sends (ID-73).
pub const SETTLEMENT_DENOM: &str = "uact";

/// The denominations of a hosting account (ID-73), the two that count for its balance in ID-35
/// and ID-71.
pub const HOSTING_DENOMS: [&str; 2] = [SETTLEMENT_DENOM, DENOM];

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
pub(crate) struct Registry {
    identities: Vec<identity::Identity>,
    services: Vec<service::Service>,
    /// A binding and whether it is live.
    bindings: Vec<(service::Binding, bool)>,
    /// An attestation and whether it is valid.
    attestations: Vec<(identity::Attestation, bool)>,
}

impl Registry {
    /// The top-level identity whose hosting account `address` is, a tombstone included (ID-73:
    /// the chain knows the account by the entry `0x0F` of its state, which only a top-level
    /// identity has), `None` for any other address.
    fn hosting_identity(&self, address: &str) -> Option<&identity::Identity> {
        self.identities.iter().find(|identity| {
            identity.owner_id == 0
                && x_ports::chain::identity::hosting_account(identity.id).as_str() == address
        })
    }

    /// The send restriction of ID-73, in the order of `HostingRestriction.SendRestriction`: a
    /// hosting account, alive or a tombstone, sends the two denominations only; the module
    /// account exemption comes next, which the substitute does not need (it has no module
    /// account as a sender); a send to the account of a tombstone is `ErrIdentityDeleted`
    /// whatever it carries; any other send to a hosting account carries the two denominations
    /// only.
    fn restrict_send(&self, from: &str, to: &str, denoms: &[&str]) -> Result<(), NodeRefusal> {
        if self.hosting_identity(from).is_some() {
            accept_denominations(from, denoms)?;
        }
        let Some(recipient) = self.hosting_identity(to) else {
            return Ok(());
        };
        if recipient.status == identity::IdentityStatus::Deleted as i32 {
            return Err(IDENTITY_DELETED.wrap(format!(
                "the hosting account {to} belongs to the deleted identity {}",
                recipient.id
            )));
        }

        accept_denominations(to, denoms)
    }

    /// The identity `id`, a tombstone included (`Identity`).
    pub(crate) fn identity_by_id(&self, id: u64) -> Option<&identity::Identity> {
        self.identities.iter().find(|identity| identity.id == id)
    }

    /// The top-level identity of the namespace of `identity`: itself when it is one, its owner
    /// otherwise (`organization`).
    pub(crate) fn organization_of<'a>(
        &'a self,
        identity: &'a identity::Identity,
    ) -> Option<&'a identity::Identity> {
        match identity.owner_id {
            0 => Some(identity),
            owner_id => self.identity_by_id(owner_id),
        }
    }

    /// The control counter of the organization of `identity` (`ControlEpoch`).
    pub(crate) fn control_epoch_of(&self, identity: &identity::Identity) -> u64 {
        self.organization_of(identity)
            .map_or(0, |organization| organization.control_epoch)
    }

    /// The identity whose active key is `address`, enabled (`IdentityByActiveKey`): none is
    /// `ErrIdentityNotFound`, a disabled one `ErrIdentityDisabled`.
    pub(crate) fn identity_by_active_key(
        &self,
        address: &str,
    ) -> Result<&identity::Identity, NodeRefusal> {
        let found = self.identity_acting_as(address)?;
        if found.status == identity::IdentityStatus::Disabled as i32 {
            return Err(IDENTITY_DISABLED.wrap(format!("identity {}", found.id)));
        }

        Ok(found)
    }

    /// The identity called `name`, a tombstone included (`IdentityByName`).
    pub(crate) fn identity_by_name(&self, name: &str) -> Option<&identity::Identity> {
        self.identity_named(name)
    }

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

/// The address of a query of the identity module (`queryAddress`): a bad one is
/// `InvalidArgument` with the text of `ErrInvalidAddress`.
fn query_address(address: &str) -> Result<String, NodeRefusal> {
    sdk_address(address).map_err(|reason| SDK_INVALID_ADDRESS.wrap(reason).input_error())
}

/// The two modules, mounted on one node.
#[derive(Clone, Default)]
pub struct SubstituteAura {
    registry: Rc<RefCell<Registry>>,
    hosted: Hosted,
    holders: Holders,
}

/// Whether a module holds something of an identity (`Holder`, ID-35): the identity's number and
/// the control counter of its organization, which a module that keeps its records by counter
/// reads.
type Holder = Rc<dyn Fn(u64, u64) -> bool>;

/// The modules whose holdings block the deletion of an identity.
#[derive(Clone, Default)]
struct Holders(Rc<RefCell<Vec<Holder>>>);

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
        aura.mount_send_restriction(node);

        aura
    }

    /// The send restriction of `x/bank` of `aura-node` for the hosting accounts (ID-73,
    /// `restrict_send`), for a `MsgSend` and for the `MsgSend` of a `MsgHostingExec`. The
    /// substitute pays a price only in a `WHOLE` acceptance, in `uakt` only (`checked_price`
    /// refuses another denomination with `ErrInvalidTransferTerms`), and the restriction never
    /// refuses a coin of that denomination, so the acceptance does not run it. A refund address
    /// that is the hosting account of a tombstone, which the chain refuses with
    /// `ErrIdentityDeleted` (identity 11) when the price goes there, is not modelled either.
    ///
    /// Not modelled: the payouts of module accounts to a hosting account, which the chain always
    /// lets through, a tombstone's account included (a refusal would halt the chain). The
    /// substitute has no module account as a sender, and what it pays from its modules (the
    /// refund of a deposit, `Bank::pay`) goes to the signer of a message, a key, never to a
    /// hosting account. The sends of the IBC transfer module, which the chain restricts like a
    /// user's, are not modelled either.
    fn mount_send_restriction(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.restrict_sends(move |from, to, denoms| {
            registry.borrow().restrict_send(from, to, denoms)
        });
    }

    /// The identities, for a module mounted on the same node.
    pub(crate) fn registry(&self) -> Rc<RefCell<Registry>> {
        self.registry.clone()
    }

    /// The messages a module runs for `MsgHostingExec`, for a module mounted on the same node.
    pub(crate) fn hosted(&self) -> &Hosted {
        &self.hosted
    }

    /// Makes the response of the message `M` that runs inside a `MsgHostingExec` unreadable to
    /// a decoder of its type: the message does what it does, and its result cannot be read.
    ///
    /// # Errors
    ///
    /// [`NoModuleRuns`] when the module of `M` is not mounted with its messages in the hosting
    /// router.
    pub fn garble_hosted_response<M: prost::Name>(&self) -> Result<(), NoModuleRuns> {
        self.hosted.garble_response(&M::type_url())
    }

    /// Makes the response of the message `M` that runs inside a `MsgHostingExec` empty: the
    /// message does what it does, and a decoder of its type reads every field as its default.
    ///
    /// # Errors
    ///
    /// [`NoModuleRuns`] when the module of `M` is not mounted with its messages in the hosting
    /// router.
    pub fn empty_hosted_response<M: prost::Name>(&self) -> Result<(), NoModuleRuns> {
        self.hosted.empty_response(&M::type_url())
    }

    /// Makes `holds` a holder of ID-35 (`AddHolder`): an identity that it says holds something
    /// is not deleted (`ErrIdentityHoldsObjects`).
    pub(crate) fn add_holder(&self, holds: impl Fn(u64, u64) -> bool + 'static) {
        self.holders.0.borrow_mut().push(Rc::new(holds));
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
            control_epoch: 1,
            ..Default::default()
        });

        id
    }

    /// Adds an identity of the space of the identity `owner`, as if its owner's active key had
    /// created it: enabled, with no control key, its active key accepted.
    pub fn add_owned_identity(&self, name: &str, owner: &str, active_key: &Address) -> u64 {
        let mut registry = self.registry.borrow_mut();
        let (owner_id, owner_control_epoch) = registry
            .identity_named(owner)
            .map(|owner| (owner.id, owner.control_epoch))
            .expect("an owned identity's owner exists");
        let id = registry.identities.len() as u64 + 1;

        registry.identities.push(identity::Identity {
            id,
            name: name.to_owned(),
            owner_id,
            owner_control_epoch,
            active_key: active_key.as_str().to_owned(),
            status: identity::IdentityStatus::Enabled as i32,
            deposit: Some(coin(0)),
            ..Default::default()
        });

        id
    }

    /// Offers `key` the active role of the identity `name`, as its control key does with
    /// `MsgOfferKey`: the offer's issuer is the identity's control key, and an active offer has
    /// no transfer mode, price or refund address (ID-68).
    pub fn offer_active_key(&self, name: &str, key: &Address) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("a key is offered by an identity that exists");
        found.pending_active_issuer = found.control_key.clone();
        found.pending_active_key = key.as_str().to_owned();
    }

    /// Offers `key` the control role of the identity `name` in the transfer mode `mode`, with the
    /// refund address and the price of the offer (ID-68, ID-81), as its control key does with
    /// `MsgOfferKey`.
    ///
    /// # Panics
    ///
    /// When `mode` is `UNSPECIFIED`.
    pub fn offer_control_key(
        &self,
        name: &str,
        key: &Address,
        mode: identity::TransferMode,
        refund_address: Option<&Address>,
        price: Option<ChainCoin>,
    ) {
        assert_ne!(
            mode,
            identity::TransferMode::Unspecified,
            "a control offer has a mode"
        );
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("a key is offered by an identity that exists");
        found.pending_control_issuer = found.control_key.clone();
        found.pending_control_key = key.as_str().to_owned();
        found.pending_control_mode = mode as i32;
        found.pending_control_refund = refund_address
            .map(|address| address.as_str().to_owned())
            .unwrap_or_default();
        found.pending_control_price = price;
    }

    /// The identity `name` as the registry holds it.
    pub fn identity(&self, name: &str) -> Option<identity::Identity> {
        self.registry.borrow().identity_named(name).cloned()
    }

    /// Deletes the identity `name`, as its controller does with `MsgDeleteIdentity` when the
    /// identity holds nothing: it keeps its name and number as a tombstone, with no keys, no
    /// offers and no deposit. It checks nothing and refunds nothing: a test sets the state up
    /// with it.
    pub fn delete_identity(&self, name: &str) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("an identity that exists is deleted");

        *found = tombstone_of(found);
    }

    /// Sets the `control_epoch` of the top-level identity `name`, as the `IDENTITY` takeover of
    /// its control key raises it (ID-69), which the node does not simulate: a test sets the state
    /// after one with it.
    pub fn set_control_epoch(&self, name: &str, control_epoch: u64) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name && identity.owner_id == 0)
            .expect("a top-level identity that exists gets a counter");

        found.control_epoch = control_epoch;
    }

    /// Disables the identity `name`, as its owner does: it keeps its keys and cannot sign.
    pub fn disable_identity(&self, name: &str) {
        let mut registry = self.registry.borrow_mut();
        let found = registry
            .identities
            .iter_mut()
            .find(|identity| identity.name == name)
            .expect("an identity that exists is disabled");

        found.status = identity::IdentityStatus::Disabled as i32;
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

    /// Adds a live, confirmed binding of the service `service_id` to `lease` (SV-14), as the
    /// provider of the lease confirms it: the lease the service runs in.
    pub fn add_binding(&self, service_id: u64, lease: service::LeaseId) {
        self.push_binding(service_id, lease, true);
    }

    /// Adds a binding of the service `service_id` that is not live: declared and not confirmed, or
    /// one the organization's control key outlived (SV-14, SV-48), which `Bindings` answers with
    /// `live: false`.
    pub fn add_dead_binding(&self, service_id: u64, lease: service::LeaseId) {
        self.push_binding(service_id, lease, false);
    }

    fn push_binding(&self, service_id: u64, lease: service::LeaseId, live: bool) {
        self.registry.borrow_mut().bindings.push((
            service::Binding {
                service_id,
                lease: Some(lease),
                status: if live {
                    service::BindingStatus::Confirmed as i32
                } else {
                    service::BindingStatus::Declared as i32
                },
                control_key: String::new(),
                control_epoch: 0,
            },
            live,
        ));
    }

    /// Adds a valid attestation of `kind`, e.g. `security.assisted` (ID-53), of the identity
    /// `identity_name`, as if a verifier had issued it.
    pub fn add_attestation(&self, identity_name: &str, kind: &str) {
        self.push_attestation(identity_name, kind, true);
    }

    /// Adds an attestation that is no longer valid (the issuer revoked it, or the subject's
    /// organization changed its keys, ID-70), which `AttestationsBySubject` answers with
    /// `valid: false`.
    pub fn add_invalid_attestation(&self, identity_name: &str, kind: &str) {
        self.push_attestation(identity_name, kind, false);
    }

    fn push_attestation(&self, identity_name: &str, kind: &str, valid: bool) {
        let mut registry = self.registry.borrow_mut();
        let subject_id = registry
            .identity_named(identity_name)
            .map(|identity| identity.id)
            .expect("an attestation is added to an identity that exists");

        registry.attestations.push((
            identity::Attestation {
                subject_id,
                kind: kind.to_owned(),
                ..Default::default()
            },
            valid,
        ));
    }

    fn mount_identity(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.answer_query(IDENTITY_BY_ID, move |request| {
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
            let address = query_address(&request.address)?;
            let registry = registry.borrow();
            let found = registry.identity_acting_as(&address)?.clone();

            Ok(identity::QueryIdentityByActiveKeyResponse {
                identity: Some(found),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(IDENTITIES_BY_CONTROL_KEY, move |request| {
            let address = query_address(&request.address)?;
            let identities: Vec<_> = registry
                .borrow()
                .identities
                .iter()
                .filter(|identity| identity.control_key == address)
                .cloned()
                .collect();
            let (identities, page) = paginate(&identities, request.pagination.as_ref())?;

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
                    control_epoch: 1,
                    ..Default::default()
                });

                Ok(identity::MsgCreateIdentityResponse { identity_id: id })
            },
        );

        // ID-74, as `MsgHostingExec.ValidateBasic` and the keeper's `HostingExec` check it, in the
        // chain's order: 1 to 16 messages, none nested; each type on the application's list and
        // each message's only signer the hosting account (`ErrInvalidHostingMsg`); the signer the
        // active key of an enabled identity (`ErrIdentityDisabled`), the one `identity_id`
        // (`ErrNotAllowed`), a top-level identity (`ErrNotTopLevel`). Then it executes the
        // messages in order with the hosting account as their signer, and an error of any
        // reverts the whole message. The substitute executes `MsgSend` through the bank
        // (`hosting::execute`, which makes the bank's checks of the message too) and the messages
        // the modules mounted on the node host (`hosting::Hosted`: `MsgCreateBucket` of `xs3`, the
        // swaps of `bme`), and refuses every other type of the list as `invalid request`, as it
        // does the `IDENTITY` acceptance: it has no deployments, leases or escrows. The response
        // holds the response of each message, in order.
        // What its `authz` checks is the grant (ID-80, module `chain_node::authz`).
        let registry = self.registry.clone();
        let hosted = self.hosted.clone();
        node.answer_message(
            |message: &identity::MsgHostingExec| message.signer.clone(),
            |message: &identity::MsgHostingExec| {
                if !(1..=16).contains(&message.msgs.len()) {
                    return Err(IDENTITY_INVALID_HOSTING_MSG
                        .wrap(format!("{} messages, want 1 to 16", message.msgs.len())));
                }
                match message
                    .msgs
                    .iter()
                    .find(|inner| inner.type_url == identity::MsgHostingExec::type_url())
                {
                    Some(nested) => Err(IDENTITY_INVALID_HOSTING_MSG
                        .wrap(format!("{} inside a MsgHostingExec", nested.type_url))),
                    None => Ok(()),
                }
            },
            move |signer: &Address, bank: &Bank<'_>, message: identity::MsgHostingExec| {
                let account = x_ports::chain::identity::hosting_account(message.identity_id);
                for (index, inner) in message.msgs.iter().enumerate() {
                    hosting::check(inner, &account).map_err(|problem| {
                        IDENTITY_INVALID_HOSTING_MSG.wrap(format!("message {index}: {problem}"))
                    })?;
                }
                let registry = registry.borrow();
                let identity = registry.identity_acting_as(signer.as_str())?;
                if identity.status == identity::IdentityStatus::Disabled as i32 {
                    return Err(IDENTITY_DISABLED.wrap(format!("identity {}", identity.id)));
                }
                if identity.id != message.identity_id {
                    return Err(IDENTITY_NOT_ALLOWED.wrap(format!(
                        "{signer} is the active key of identity {}, not of {}",
                        identity.id, message.identity_id
                    )));
                }
                if identity.owner_id != 0 {
                    return Err(IDENTITY_NOT_TOP_LEVEL.wrap(format!("identity {}", identity.id)));
                }
                let mut results = Vec::new();
                for (index, inner) in message.msgs.iter().enumerate() {
                    // BU-30: a swap spends AKT, a coin of no budget, and the chain reverts a
                    // `MsgHostingExec` that spends it when it runs inside a `MsgExec`, of a grant
                    // or of a delegated key (aura-node `app/budget_charge.go`): only the active
                    // key swaps, and directly.
                    if bank.inside_authz() && hosting::burns_unbudgeted_coin(inner) {
                        return Err(BUDGET_UNBUDGETED_SPEND.wrap(format!(
                            "message {index} of the hosting account spent AKT of the organization \
                             through a grant (BU-30)"
                        )));
                    }
                    let result = hosting::execute(inner, &account, bank, &hosted).map_err(
                        |mut refusal| {
                            refusal.message = format!(
                                "message {index} of the hosting account: {}",
                                refusal.message
                            );
                            refusal
                        },
                    )?;
                    results.push(result);
                }

                Ok(identity::MsgHostingExecResponse { results })
            },
        );

        // `DeleteIdentity` (ID-12, ID-35): a live identity its controller deletes when it holds
        // nothing, `ErrIdentityHoldsObjects` otherwise, and the deposit goes back to the signer
        // (ID-28). Of what holds an identity (ID-35) the substitute knows the identities in its
        // space, its services and the balance of the hosting account of a top-level identity;
        // attestations, verifiers and deployments do not exist on it, and the buckets of `xs3`
        // are what the modules mounted as holders say.
        let registry = self.registry.clone();
        let holders = self.holders.clone();
        node.answer_message(
            |message: &identity::MsgDeleteIdentity| message.signer.clone(),
            |message: &identity::MsgDeleteIdentity| {
                Address::parse(&message.signer)
                    .map(|_| ())
                    .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("signer: {reason}")))
            },
            move |signer: &Address, bank: &Bank<'_>, message: identity::MsgDeleteIdentity| {
                let mut registry = registry.borrow_mut();
                let found = registry
                    .identities
                    .iter()
                    .find(|identity| identity.id == message.identity_id)
                    .cloned()
                    .ok_or_else(|| {
                        IDENTITY_NOT_FOUND.wrap(format!("identity {}", message.identity_id))
                    })?;
                if found.status == identity::IdentityStatus::Deleted as i32 {
                    return Err(IDENTITY_DELETED.wrap(format!("identity {}", found.id)));
                }
                if registry.controller_of(&found) != signer.as_str() {
                    return Err(IDENTITY_NOT_ALLOWED
                        .wrap(format!("{signer} does not control identity {}", found.id)));
                }
                let lives_in_its_space = registry.identities.iter().any(|other| {
                    other.owner_id == found.id
                        && other.status != identity::IdentityStatus::Deleted as i32
                });
                let has_services = registry
                    .services
                    .iter()
                    .any(|service| service.identity_id == found.id);
                // An owned identity has no hosting account: a balance at the address of its
                // identifier belongs to nobody (ID-73).
                let hosting_holds = found.owner_id == 0
                    && bank.holds_any_of(&organization_hosting_account(&found), &HOSTING_DENOMS);
                let control_epoch = registry.control_epoch_of(&found);
                let held_by_a_module = holders
                    .0
                    .borrow()
                    .iter()
                    .any(|holds| holds(found.id, control_epoch));
                if lives_in_its_space || has_services || hosting_holds || held_by_a_module {
                    return Err(IDENTITY_HOLDS_OBJECTS.wrap(format!("identity {}", found.id)));
                }

                let refund = price_of(found.deposit.as_ref()).map_or(0, |(_, amount)| amount);
                bank.pay(signer.as_str(), DENOM, refund);
                if let Some(slot) = registry
                    .identities
                    .iter_mut()
                    .find(|identity| identity.id == found.id)
                {
                    *slot = tombstone_of(&found);
                }

                Ok(identity::MsgDeleteIdentityResponse {})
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
                        offered.pending_control_mode = identity::TransferMode::Unspecified as i32;
                        offered.pending_control_refund.clear();
                        offered.pending_control_price = None;
                    }
                    (_, false) => {
                        offered.pending_control_key = message.key;
                        offered.pending_control_issuer = signer.to_string();
                        offered.pending_control_mode = message.transfer_mode;
                        offered.pending_control_refund = message.refund_address;
                        offered.pending_control_price =
                            price_of(message.price.as_ref()).map(|(denom, amount)| ChainCoin {
                                denom,
                                amount: amount.to_string(),
                            });
                    }
                }

                Ok(identity::MsgOfferKeyResponse {})
            },
        );

        let registry = self.registry.clone();
        node.answer_message(
            |message: &identity::MsgAcceptKey| message.key.clone(),
            validate_accept_key,
            move |_signer: &Address, bank: &Bank<'_>, message: identity::MsgAcceptKey| {
                // ID-81, the first condition: `expected_balance` is in the denominations of the
                // hosting account (the handler checks it, since the module knows none, ID-40).
                if let Some(coin) = message
                    .expected_balance
                    .iter()
                    .find(|coin| !HOSTING_DENOMS.contains(&coin.denom.as_str()))
                {
                    return Err(IDENTITY_INVALID_TRANSFER_TERMS.wrap(format!(
                        "expected_balance is in {}, the hosting account holds {SETTLEMENT_DENOM} \
                         and {DENOM} only",
                        coin.denom
                    )));
                }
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
                // ID-68, ID-81: in the control role the acceptance repeats the offer's mode,
                // refund address and price, the price compared by value; `ErrNoKeyOffer` is for
                // this comparison only, the shape was checked before.
                let offered_price = price_of(found.pending_control_price.as_ref());
                let accepted_price = price_of(message.price.as_ref());
                let control = role == identity::KeyRole::Control;
                if control
                    && (message.transfer_mode != found.pending_control_mode
                        || message.refund_address != found.pending_control_refund
                        || accepted_price != offered_price)
                {
                    return Err(IDENTITY_NO_KEY_OFFER.wrap(format!(
                        "the control offer of identity {} has the transfer mode {}, the refund \
                         address {:?} and the price {offered_price:?}; the acceptance has {}, \
                         {:?} and {accepted_price:?}",
                        found.id,
                        identity::TransferMode::try_from(found.pending_control_mode)
                            .unwrap_or_default()
                            .as_str_name(),
                        found.pending_control_refund,
                        identity::TransferMode::try_from(message.transfer_mode)
                            .unwrap_or_default()
                            .as_str_name(),
                        message.refund_address,
                    )));
                }
                if is_in_use {
                    return Err(IDENTITY_KEY_IN_USE.wrap(format!("{} is an active key", message.key)));
                }

                // ID-69, ID-70, ID-71: the `IDENTITY` transfer raises the counter, turns what the
                // seller's organization held into tombstones and certificates that lapse, and asks
                // the transfer guards. The guard of a counted balance on the hosting account
                // (`ErrTransferBlocked`) is checked first, as the keeper does; the rest is not
                // simulated, so the acceptance is refused rather than half done.
                let identity_transfer = found.pending_control_mode
                    == identity::TransferMode::Identity as i32;
                if control
                    && identity_transfer
                    && bank.holds_any_of(&organization_hosting_account(found), &HOSTING_DENOMS)
                {
                    return Err(IDENTITY_TRANSFER_BLOCKED.wrap(format!(
                        "the hosting account of identity {} has a counted balance",
                        found.id
                    )));
                }
                if control && identity_transfer {
                    return Err(SDK_INVALID_REQUEST.wrap(format!(
                        "the substitute node does not simulate the IDENTITY acceptance of identity \
                         {}: the control_epoch (ID-69), the tombstones and lapsed certificates \
                         (ID-70) and the transfer guards (ID-71) are the chain's",
                        found.id
                    )));
                }
                // ID-81: the price goes from the signer to the refund address in the same
                // message, when it is above 0. The conditions of `WHOLE` (`expected_balance`,
                // `expected_funds`) and the guards are not simulated.
                if let (true, Some((denom, amount))) =
                    (control, accepted_price.filter(|(_, amount)| *amount > 0))
                {
                    let from = Address::parse(&message.key).expect("the key was checked");
                    bank.send(&from, &message.refund_address, &denom, amount)?;
                }
                match role {
                    identity::KeyRole::Active => {
                        found.active_key = message.key;
                        found.pending_active_key.clear();
                        found.pending_active_issuer.clear();
                    }
                    _ => {
                        let mode = identity::TransferMode::try_from(found.pending_control_mode)
                            .unwrap_or_default();
                        found.control_key = message.key;
                        // ID-68: `WHOLE` (and `IDENTITY`, refused above) writes the time of the
                        // block to `taken_over_at`; `ROTATE` leaves it as it was. An identity in
                        // a space has no control key to accept, so it never gets one.
                        if mode == identity::TransferMode::Whole {
                            let now = bank.block_time();
                            found.taken_over_at = Some(Timestamp {
                                seconds: now.seconds,
                                nanos: i32::try_from(now.nanoseconds).unwrap_or(0),
                            });
                        }
                        found.pending_control_key.clear();
                        found.pending_control_issuer.clear();
                        found.pending_control_mode = identity::TransferMode::Unspecified as i32;
                        found.pending_control_refund.clear();
                        found.pending_control_price = None;
                        // ID-70: the active key of the previous owner and its offer go with
                        // `WHOLE`.
                        if mode == identity::TransferMode::Whole {
                            found.active_key.clear();
                            found.pending_active_key.clear();
                            found.pending_active_issuer.clear();
                        }
                    }
                }

                Ok(identity::MsgAcceptKeyResponse {})
            },
        );
    }

    fn mount_service(&self, node: &SubstituteNode) {
        let registry = self.registry.clone();
        node.answer_query(SERVICE_BY_ID, move |request| {
            registry
                .borrow()
                .services
                .iter()
                .find(|service| service.id == request.service_id)
                .cloned()
                .map(|found| service::QueryServiceResponse {
                    service: Some(found),
                })
                .ok_or_else(|| SERVICE_NOT_FOUND.wrap(format!("service {}", request.service_id)))
        });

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
            let (services, page) = paginate(&services, request.pagination.as_ref())?;

            Ok(service::QueryServicesByIdentityResponse {
                services,
                pagination: Some(page),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(BINDINGS, move |request| {
            let entries: Vec<_> = registry
                .borrow()
                .bindings
                .iter()
                .filter(|(binding, _)| binding.service_id == request.service_id)
                .map(|(binding, live)| service::BindingEntry {
                    binding: Some(binding.clone()),
                    live: *live,
                })
                .collect();
            let (entries, page) = paginate(&entries, request.pagination.as_ref())?;

            Ok(service::QueryBindingsResponse {
                entries,
                pagination: Some(page),
            })
        });

        let registry = self.registry.clone();
        node.answer_query(ATTESTATIONS_BY_SUBJECT, move |request| {
            let entries: Vec<_> = registry
                .borrow()
                .attestations
                .iter()
                .filter(|(attestation, _)| attestation.subject_id == request.subject_id)
                .map(|(attestation, valid)| identity::AttestationEntry {
                    attestation: Some(attestation.clone()),
                    valid: *valid,
                })
                .collect();
            let (entries, page) = paginate(&entries, request.pagination.as_ref())?;

            Ok(identity::QueryAttestationsBySubjectResponse {
                entries,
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
                let hosting = organization_hosting_account(identity);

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
                // SV-9: the deposit comes from the hosting account of the organization, not from
                // the signer, who pays the fee only.
                bank.take(&hosting, DENOM, SERVICE_DEPOSIT)?;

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

/// The tombstone `identity` leaves when it is deleted: its name and number, its owner, its
/// control counters, the time of its last takeover (`taken_over_at`, which the keeper's
/// `DeleteIdentity` keeps, ID-68) and the status, with no keys, no offers and no deposit.
fn tombstone_of(identity: &identity::Identity) -> identity::Identity {
    identity::Identity {
        id: identity.id,
        name: identity.name.clone(),
        owner_id: identity.owner_id,
        control_epoch: identity.control_epoch,
        owner_control_epoch: identity.owner_control_epoch,
        taken_over_at: identity.taken_over_at,
        status: identity::IdentityStatus::Deleted as i32,
        deposit: Some(coin(0)),
        ..Default::default()
    }
}

/// The price of an offer or an acceptance: `None` for an empty one, absent or present with no
/// denomination and the amount `0` (or none), which is how Go writes it (`price` is
/// `nullable = false`), else the denomination and the amount; a zero price of `WHOLE` or
/// `IDENTITY` is no empty price.
/// `Err` for a coin that is no price in `uakt`.
fn checked_price(price: Option<&ChainCoin>) -> Result<Option<(String, u128)>, String> {
    let Some(coin) = price else {
        return Ok(None);
    };
    if coin.denom.is_empty() && (coin.amount.is_empty() || coin.amount == "0") {
        return Ok(None);
    }
    if coin.denom != "uakt" {
        return Err(format!("the price is in {:?}, not in uakt", coin.denom));
    }
    let amount = coin
        .amount
        .parse::<u128>()
        .map_err(|_| format!("{:?} is no amount", coin.amount))?;

    Ok(Some((coin.denom.clone(), amount)))
}

/// [`checked_price`] of a price whose shape the check has passed.
fn price_of(price: Option<&ChainCoin>) -> Option<(String, u128)> {
    checked_price(price).ok().flatten()
}

/// The shape of a key offer or its acceptance (aura-spec, `MsgOfferKey` and `MsgAcceptKey`), in
/// the spec's order: the role, the transfer mode (24), the price (29), the refund address (28).
fn validate_offer_shape(
    role: i32,
    transfer_mode: i32,
    price: Option<&ChainCoin>,
    refund_address: &str,
) -> Result<(), NodeRefusal> {
    let key_role = identity::KeyRole::try_from(role).unwrap_or(identity::KeyRole::Unspecified);
    if key_role == identity::KeyRole::Unspecified {
        return Err(IDENTITY_INVALID_KEY_ROLE.wrap(format!("role {role}")));
    }
    let role = key_role;
    // The raw value decides: in the active role any mode but 0 is invalid, in the control role any
    // value that is no mode of the enumeration, 0 included.
    let control = role == identity::KeyRole::Control;
    let valid_mode = if control {
        (1..=3).contains(&transfer_mode)
    } else {
        transfer_mode == 0
    };
    if !valid_mode {
        return Err(IDENTITY_INVALID_TRANSFER_MODE.wrap(format!(
            "transfer_mode {transfer_mode} in the {} role",
            role.as_str_name()
        )));
    }
    let mode = identity::TransferMode::try_from(transfer_mode)
        .unwrap_or(identity::TransferMode::Unspecified);
    let price =
        checked_price(price).map_err(|reason| IDENTITY_INVALID_TRANSFER_TERMS.wrap(reason))?;
    let rotating = !control || mode == identity::TransferMode::Rotate;
    if rotating && price.is_some() {
        return Err(IDENTITY_INVALID_TRANSFER_TERMS.wrap(format!(
            "an offer in the {} role in the {} mode has no price",
            role.as_str_name(),
            mode.as_str_name()
        )));
    }
    if !refund_address.is_empty() {
        Address::parse(refund_address).map_err(|reason| {
            IDENTITY_INVALID_REFUND_ADDRESS.wrap(format!("refund_address: {reason}"))
        })?;
    }
    let needed = match mode {
        identity::TransferMode::Identity => true,
        identity::TransferMode::Whole => price.is_some_and(|(_, amount)| amount > 0),
        _ => false,
    };
    if (rotating && !refund_address.is_empty()) || (needed && refund_address.is_empty()) {
        return Err(IDENTITY_INVALID_REFUND_ADDRESS.wrap(format!(
            "refund_address {refund_address:?} in the {} role in the {} mode",
            role.as_str_name(),
            mode.as_str_name()
        )));
    }

    Ok(())
}

/// `ValidateBasic` of `MsgOfferKey`: two addresses and the shape of the offer.
fn validate_offer_key(message: &identity::MsgOfferKey) -> Result<(), NodeRefusal> {
    Address::parse(&message.signer)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("signer: {reason}")))?;
    Address::parse(&message.key)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("key: {reason}")))?;

    validate_offer_shape(
        message.role,
        message.transfer_mode,
        message.price.as_ref(),
        &message.refund_address,
    )
}

/// `ValidateBasic` of `MsgAcceptKey`: an address, a name, the shape of an offer, and conditions
/// of at most 2 (`expected_balance`) and 8 (`expected_funds`) denominations, for the control role
/// in the `WHOLE` mode only (29).
fn validate_accept_key(message: &identity::MsgAcceptKey) -> Result<(), NodeRefusal> {
    Address::parse(&message.key)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("key: {reason}")))?;
    if message.name.is_empty() {
        return Err(IDENTITY_INVALID_NAME.wrap("the name is empty"));
    }
    validate_offer_shape(
        message.role,
        message.transfer_mode,
        message.price.as_ref(),
        &message.refund_address,
    )?;
    let whole = message.role == identity::KeyRole::Control as i32
        && message.transfer_mode == identity::TransferMode::Whole as i32;
    // ID-81: at most 2 denominations of `expected_balance`, 8 of `expected_funds`.
    for (name, coins, most) in [
        ("expected_balance", &message.expected_balance, 2),
        ("expected_funds", &message.expected_funds, 8),
    ] {
        if !coins.is_empty() && !whole {
            return Err(IDENTITY_INVALID_TRANSFER_TERMS.wrap(
                "expected_balance and expected_funds are for the control role in the WHOLE mode",
            ));
        }
        if coins.len() > most || !are_valid_coins(coins) {
            return Err(IDENTITY_INVALID_TRANSFER_TERMS.wrap(format!(
                "{} coins of {name}: at most {most} coins of valid denominations, positive \
                 amounts, sorted by denomination without repeats",
                coins.len()
            )));
        }
    }

    Ok(())
}

/// Whether `coins` are valid as the SDK's `Coins.Validate` has it: each denomination of 3 to 128
/// characters, a letter first, then letters, digits and `/ : . _ -`; each amount a positive
/// integer; strictly sorted by denomination, so without repeats.
pub(crate) fn are_valid_coins(coins: &[ChainCoin]) -> bool {
    let denom_is_valid = |denom: &str| {
        (3..=128).contains(&denom.len())
            && denom.starts_with(|first: char| first.is_ascii_alphabetic())
            && denom
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/:._-".contains(c))
    };
    coins.iter().all(|coin| {
        denom_is_valid(&coin.denom) && coin.amount.parse::<u128>().is_ok_and(|amount| amount > 0)
    }) && coins.windows(2).all(|pair| pair[0].denom < pair[1].denom)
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
