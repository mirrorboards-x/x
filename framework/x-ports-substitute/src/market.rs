//! The deployments, bids and leases of Aura on the substitute node, in memory, as far as the
//! replicas of `x s3 mb` need them (XS-12, XS-13): `x/deployment` (`MsgCreateDeployment`,
//! `MsgCloseDeployment`, the params), `x/market` (bids, `MsgCreateLease`, `MsgCloseBid`, the bids
//! query, the params) and `x/provider` (a provider's attributes), run through `MsgHostingExec`
//! (ID-74) or plainly.
//!
//! A deployment is checked as `aura-node` checks it: `ValidateBasic` of the message (the owner,
//! the sequence, a hash of 32 bytes, the groups, a deposit in the price's denomination) and then
//! the handler (a deployment that exists, the deposit not below the params' minimum for its
//! denomination and not in `uakt`, the reclamation window within the market params' bounds, the
//! groups, a price in `uact`), and it takes the deposit from the owner into its escrow. A bid
//! is made by a scripted provider ([`SubstituteMarket::script_bid`]) in the end of a block, at
//! least one block after the order, as a provider's transaction would be: with a price above
//! zero and not above the order's, a provider whose attributes match the group's, and a
//! reclamation window the order's minimum and the market's bounds allow; a bid the chain would
//! refuse is not made. A lease takes an open bid of an open order, and the other open bids of
//! the order are lost. A provider withdraws an open bid with `MsgCloseBid`. A closed deployment
//! returns the deposit to its owner and closes its order, every bid (a lease's too) and so
//! the lease, and no provider bids on the order after it.
//!
//! A lease closes the other open bids of its order and a close of the deployment closes all its
//! open ones and its lease's, each refunding its bid's deposit to its provider (the deposit is 0
//! until a test sets it, and its provider's balance pays it). An order refuses a bid once it has
//! `OrderMaxBids` (default 20), as `aura-node` does since 78a30611. The bids query gives the
//! bids as the chain's store does: by the order, then by the provider's address.
//!
//! Drift from `aura-node`: no payment per block, so a lease costs nothing and the whole deposit
//! comes back on a close (the chain pays the provider what the lease ran first); no escrow
//! account of a bid; a deposit comes only from the owner's balance (no grant); no
//! `MsgUpdateDeployment`, groups, `MsgCloseLease` or reclamation, and `MsgCloseBid` closes only
//! an open bid (the chain also closes a lease of a bid with no reclamation window; the
//! substitute refuses that, and one with a window as the chain does, `reclamation not started`);
//! an invalid group is `GroupSpec invalid` (the chain returns an unregistered error); a
//! deployment's sequence of 0 is `invalid request`; one group per deployment; the market's
//! bounds of a reclamation window are the SDK's defaults, 1 hour to 30 days, until a test sets
//! them; a bid counts toward `OrderMaxBids` while it is lost too (the chain counts open, active
//! and closed bids); the node's `block.max_gas` is -1 until a test sets it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use aura_chain_sdk::aura::base::attributes::v1::Attribute;
use aura_chain_sdk::aura::base::resources::v1beta4::ResourceValue;
use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::{
    GroupSpec, MsgCloseDeployment, MsgCloseDeploymentResponse, MsgCreateDeployment,
    MsgCreateDeploymentResponse, Params as DeploymentParams, QueryParamsResponse,
};
use aura_chain_sdk::aura::market::v1::BidId;
use aura_chain_sdk::aura::market::v1beta5::{
    Bid, MsgCloseBid, MsgCloseBidResponse, MsgCreateLease, MsgCreateLeaseResponse,
    Params as MarketParams, QueryBidResponse, QueryBidsResponse,
    QueryParamsResponse as MarketParamsResponse, bid,
};
use aura_chain_sdk::aura::provider::v1beta4::{Provider, QueryProviderResponse};
use aura_chain_sdk::cosmos::base::v1beta1::{Coin, DecCoin};
use pbjson_types::Duration as ChainDuration;
use x_core::Address;
use x_ports::chain::deployment::PARAMS;
use x_ports::chain::market::{BIDS, PARAMS as MARKET_PARAMS};
use x_ports::chain::provider::PROVIDER;

use crate::aura::{SETTLEMENT_DENOM, SubstituteAura, module_error};
use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SDK_INVALID_REQUEST,
    SubstituteNode, paginate, sdk_address,
};
use crate::hosting::mount_message;

const DEPLOYMENT: &str = "deployment";
const MARKET: &str = "market";

pub const DEPLOYMENT_EXISTS: NodeError =
    module_error(DEPLOYMENT, 3, "Deployment exists", GrpcCode::AlreadyExists);
pub const DEPLOYMENT_NOT_FOUND: NodeError =
    module_error(DEPLOYMENT, 4, "Deployment not found", GrpcCode::NotFound);
pub const DEPLOYMENT_CLOSED: NodeError = module_error(
    DEPLOYMENT,
    5,
    "Deployment closed",
    GrpcCode::FailedPrecondition,
);
pub const INVALID_GROUPS: NodeError =
    module_error(DEPLOYMENT, 7, "Invalid groups", GrpcCode::InvalidArgument);
pub const EMPTY_HASH: NodeError = module_error(
    DEPLOYMENT,
    9,
    "Invalid: empty hash",
    GrpcCode::InvalidArgument,
);
pub const INVALID_HASH: NodeError = module_error(
    DEPLOYMENT,
    10,
    "Invalid: deployment hash",
    GrpcCode::InvalidArgument,
);
pub const GROUP_SPEC_INVALID: NodeError = module_error(
    DEPLOYMENT,
    19,
    "GroupSpec invalid",
    GrpcCode::InvalidArgument,
);
pub const INVALID_DEPOSIT: NodeError =
    module_error(DEPLOYMENT, 20, "Deposit invalid", GrpcCode::InvalidArgument);
pub const INVALID_PRICE: NodeError =
    module_error(DEPLOYMENT, 24, "invalid price", GrpcCode::InvalidArgument);
pub const INVALID_RECLAMATION: NodeError = module_error(
    DEPLOYMENT,
    26,
    "invalid reclamation configuration",
    GrpcCode::InvalidArgument,
);
pub const BID_NOT_OPEN: NodeError =
    module_error(MARKET, 12, "bid not open", GrpcCode::FailedPrecondition);
pub const ORDER_NOT_OPEN: NodeError = module_error(
    MARKET,
    13,
    "bid: order not open",
    GrpcCode::FailedPrecondition,
);
pub const UNKNOWN_BID: NodeError = module_error(MARKET, 6, "unknown bid", GrpcCode::NotFound);
pub const UNKNOWN_LEASE_FOR_BID: NodeError =
    module_error(MARKET, 8, "unknown lease for bid", GrpcCode::NotFound);
pub const UNKNOWN_ORDER_FOR_BID: NodeError =
    module_error(MARKET, 9, "unknown order for bid", GrpcCode::NotFound);
pub const BID_NOT_FOUND: NodeError =
    module_error(MARKET, 18, "invalid bid: bid not found", GrpcCode::NotFound);
pub const INVALID_LEASE_CLOSED_REASON: NodeError = module_error(
    MARKET,
    33,
    "invalid lease closed reason",
    GrpcCode::InvalidArgument,
);
pub const RECLAMATION_NOT_STARTED: NodeError = module_error(
    MARKET,
    37,
    "reclamation not started; call MsgLeaseStartReclaim first",
    GrpcCode::FailedPrecondition,
);

/// The most a unit may cost per block, in `uact` (`maxUnitPrice` of the SDK's validation).
const MAX_UNIT_PRICE: u128 = 10_000_000;
/// The atoms of a decimal: 18 places.
const ATOMS: u128 = 1_000_000_000_000_000_000;
const MIN_CPU: u128 = 10;
const MAX_CPU: u128 = 384_000;
const MIN_MEMORY: u128 = 1 << 20;
const MAX_MEMORY: u128 = 2 << 40;
const MIN_STORAGE: u128 = 5 << 20;
const MAX_STORAGE: u128 = 32 << 40;
const MAX_GPU: u128 = 24;
const HASH_LENGTH: usize = 32;
/// The market's bounds of a reclamation window, the SDK's defaults.
const MIN_WINDOW: Duration = Duration::from_secs(60 * 60);
const MAX_WINDOW: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// What a deployment's deposit is not below, as the params of the genesis give it.
pub const MIN_DEPOSIT: u128 = 5_000_000;

/// What a scripted provider does with an order it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptedBid {
    /// The price of the bid in `uact` a block, a whole number.
    pub price: u128,
    /// What the price has besides its whole `uact`, in atoms (18 places, so under 10^18): the
    /// provider's price is `price` and this many atoms, the way a provider bids a fraction of a
    /// `uact`. 0 for a whole price.
    pub fraction: u128,
    /// The reclamation window offered; none offers none.
    pub window: Option<Duration>,
    /// How many blocks after the order the provider bids, at least 1 (a provider bids in a block
    /// after the order's: 0 is taken as 1); `None` never bids.
    pub after_blocks: Option<u64>,
}

impl ScriptedBid {
    /// The price of the bid in atoms of a `uact` (18 places).
    fn atoms(&self) -> u128 {
        self.price * ATOMS + self.fraction
    }
}

/// What `xs3`'s keeper reads of a lease (`ReplicaLease`, `aura-node/app/types/xs3.go`): the lease,
/// its deployment's hash and its group, copied as the adapter copies them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReplicaLease {
    /// The lease exists.
    pub found: bool,
    /// The lease is active (or reclaiming), so it lasts.
    pub lasts: bool,
    /// The reclamation of the lease has begun: the substitute models none.
    pub reclaiming: bool,
    /// The reclamation window of the lease; 0 without one.
    pub reclaim_window: Duration,
    /// The hash of the deployment (XS-8).
    pub deployment_hash: Vec<u8>,
    /// The attributes of the group's placement requirements.
    pub requirements: Vec<(String, String)>,
    /// The resource units of the group: the count and the volumes of each.
    pub resources: Vec<(u32, Vec<ReplicaVolume>)>,
    /// The price of the lease a block, in atoms (18 places) and its denomination.
    pub price: (String, u128),
}

/// A volume of a unit of the group, as `xs3` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReplicaVolume {
    pub class: String,
    pub persistent: bool,
    /// The size in bytes; `u64::MAX` for a size that is no `uint64`.
    pub size: u64,
}

/// A deployment as the chain holds it, for a test to read.
#[derive(Debug, Clone)]
pub struct StoredDeployment {
    pub owner: String,
    pub dseq: u64,
    pub hash: Vec<u8>,
    pub group: GroupSpec,
    pub reclamation_min_window: Option<Duration>,
    /// What its escrow holds in `uact`: 0 once it is closed.
    pub escrow: u128,
    pub open: bool,
    /// The height of the block that made it.
    pub created_at: u64,
    order: OrderState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrderState {
    Open,
    Matched,
    Closed,
}

#[derive(Clone)]
struct State {
    min_deposit: u128,
    providers: BTreeMap<String, Vec<Attribute>>,
    scripts: BTreeMap<String, ScriptedBid>,
    deployments: Vec<StoredDeployment>,
    bids: Vec<Bid>,
    /// `OrderMaxBids`: an order refuses a bid once it has this many (`CreateBid`, aura-node
    /// 78a30611).
    order_max_bids: u32,
    /// The market's bounds of a reclamation window.
    min_window: Duration,
    max_window: Duration,
    /// The deposit of a bid in `uact`, which a provider pays and a lost or closed bid gets back.
    bid_deposit: u128,
    /// The deposit each bid holds, by owner, sequence and provider.
    held_deposits: BTreeMap<(String, u64, String), u128>,
}

/// The modules `deployment`, `market` and `provider`, mounted on one node.
#[derive(Clone)]
pub struct SubstituteMarket {
    state: Rc<RefCell<State>>,
}

impl SubstituteMarket {
    /// The modules with no provider and no deployment, answering on `node`, with the messages of
    /// a hosting account running inside `MsgHostingExec`.
    pub fn mount_on(node: &SubstituteNode, aura: &SubstituteAura) -> Self {
        let market = Self {
            state: Rc::new(RefCell::new(State {
                min_deposit: MIN_DEPOSIT,
                providers: BTreeMap::new(),
                scripts: BTreeMap::new(),
                deployments: Vec::new(),
                bids: Vec::new(),
                order_max_bids: 20,
                min_window: MIN_WINDOW,
                max_window: MAX_WINDOW,
                bid_deposit: 0,
                held_deposits: BTreeMap::new(),
            })),
        };

        let state = market.state.clone();
        node.keep_module_state(move || -> RestoreState {
            let saved = state.borrow().clone();
            let state = state.clone();

            Box::new(move || *state.borrow_mut() = saved)
        });
        let state = market.state.clone();
        node.on_end_block(move |height, bank| {
            place_scripted_bids(&mut state.borrow_mut(), height, bank)
        });
        let state = market.state.clone();
        node.commit_blocks_while(move |height| bids_are_due(&state.borrow(), height));
        let state = market.state.clone();
        node.answer_query(MARKET_PARAMS, move |_request| {
            let state = state.borrow();

            Ok(MarketParamsResponse {
                params: Some(MarketParams {
                    order_max_bids: state.order_max_bids,
                    min_reclamation_window: Some(chain_duration(state.min_window)),
                    max_reclamation_window: Some(chain_duration(state.max_window)),
                    ..Default::default()
                }),
            })
        });

        let state = market.state.clone();
        node.answer_query(PARAMS, move |_request| {
            Ok(QueryParamsResponse {
                params: Some(DeploymentParams {
                    min_deposits: vec![Coin {
                        denom: SETTLEMENT_DENOM.to_owned(),
                        amount: state.borrow().min_deposit.to_string(),
                    }],
                }),
            })
        });
        let state = market.state.clone();
        node.answer_query(PROVIDER, move |request| {
            let owner = sdk_address(&request.owner)
                .map_err(|reason| SDK_INVALID_ADDRESS.wrap(reason).input_error())?;
            let state = state.borrow();
            let attributes = state.providers.get(&owner).ok_or_else(|| {
                NodeRefusal::status(GrpcCode::NotFound, format!("provider {owner} not found"))
            })?;

            Ok(QueryProviderResponse {
                provider: Some(Provider {
                    owner,
                    attributes: attributes.clone(),
                    ..Default::default()
                }),
            })
        });
        let state = market.state.clone();
        node.answer_query(BIDS, move |request| {
            let filters = request.filters.clone().unwrap_or_default();
            // The chain's store is keyed by the order and then the provider's address.
            let mut stored = state.borrow().bids.clone();
            stored.sort_by_key(|held| {
                let id = held.id.clone().unwrap_or_default();

                (id.owner, id.dseq, id.gseq, id.oseq, id.provider, id.bseq)
            });
            let found: Vec<QueryBidResponse> = stored
                .iter()
                .filter(|held| {
                    let id = held.id.clone().unwrap_or_default();
                    let named = filters.state.to_ascii_lowercase();
                    (filters.owner.is_empty() || filters.owner == id.owner)
                        && (filters.dseq == 0 || filters.dseq == id.dseq)
                        && (filters.provider.is_empty() || filters.provider == id.provider)
                        && (named.is_empty()
                            || bid::State::try_from(held.state)
                                .is_ok_and(|held| held.as_str_name() == named))
                })
                .map(|held| QueryBidResponse {
                    bid: Some(held.clone()),
                    escrow_account: None,
                })
                .collect();
            let (bids, page) = paginate(&found, request.pagination.as_ref())?;

            Ok(QueryBidsResponse {
                bids,
                pagination: Some(page),
            })
        });

        mount_message(
            node,
            Some(aura.hosted()),
            &market.state,
            |message: &MsgCreateDeployment| message.id.clone().unwrap_or_default().owner,
            validate_creation,
            create_deployment,
        );
        mount_message(
            node,
            Some(aura.hosted()),
            &market.state,
            |message: &MsgCloseDeployment| message.id.clone().unwrap_or_default().owner,
            |message| check_id(message.id.as_ref()).map(|_| ()),
            close_deployment,
        );
        mount_message(
            node,
            Some(aura.hosted()),
            &market.state,
            |message: &MsgCreateLease| message.bid_id.clone().unwrap_or_default().owner,
            |message| check_owner(&message.bid_id.clone().unwrap_or_default().owner),
            create_lease,
        );

        mount_message(
            node,
            None,
            &market.state,
            |message: &MsgCloseBid| message.id.clone().unwrap_or_default().provider,
            validate_close_bid,
            close_bid,
        );

        market
    }

    /// Registers `provider` in `x/provider` with `attributes`.
    pub fn add_provider(&self, provider: &Address, attributes: &[(&str, &str)]) {
        self.state.borrow_mut().providers.insert(
            provider.to_string(),
            attributes
                .iter()
                .map(|(key, value)| Attribute {
                    key: (*key).to_owned(),
                    value: (*value).to_owned(),
                })
                .collect(),
        );
    }

    /// Makes `provider` bid on every order that matches it, as `bid` says; a second call replaces
    /// the first. A provider bids in a later block than its order's, as it does on a chain, so a
    /// bid scripted for 0 blocks after the order is placed 1 block after it.
    pub fn script_bid(&self, provider: &Address, bid: ScriptedBid) {
        self.state.borrow_mut().scripts.insert(
            provider.to_string(),
            ScriptedBid {
                after_blocks: bid.after_blocks.map(|blocks| blocks.max(1)),
                ..bid
            },
        );
    }

    /// A provider's `MsgCloseBid` for its open bid on the deployment `dseq` of the hosting
    /// account, run by a hook of the node's end of block (see
    /// [`SubstituteNode::on_end_block`]): a bid is withdrawn at a moment a test chooses, with no
    /// transaction of the provider to sign.
    pub fn withdraw_bid(
        &self,
        bank: &Bank<'_>,
        provider: &Address,
        owner: &str,
        dseq: u64,
    ) -> Result<(), NodeRefusal> {
        close_bid(
            &self.state,
            provider,
            bank,
            MsgCloseBid {
                id: Some(BidId {
                    owner: owner.to_owned(),
                    dseq,
                    gseq: 1,
                    oseq: 1,
                    provider: provider.to_string(),
                    bseq: 0,
                }),
                reason: 10_002,
            },
        )
        .map(|_| ())
    }

    /// Sets `OrderMaxBids`, as a governance proposal does.
    pub fn set_order_max_bids(&self, most: u32) {
        self.state.borrow_mut().order_max_bids = most;
    }

    /// Sets the market's bounds of a reclamation window, as a governance proposal does.
    pub fn set_reclamation_bounds(&self, min: Duration, max: Duration) {
        let mut state = self.state.borrow_mut();
        state.min_window = min;
        state.max_window = max;
    }

    /// Sets the deposit a bid holds in `uact`, which its provider pays when it bids.
    pub fn set_bid_deposit(&self, amount: u128) {
        self.state.borrow_mut().bid_deposit = amount;
    }

    /// Sets the least deposit of a deployment in `uact`, as a governance proposal does.
    pub fn set_min_deposit(&self, amount: u128) {
        self.state.borrow_mut().min_deposit = amount;
    }

    /// Another deployment of the hosting account `owner`, made at the block `height` with the
    /// sequence `dseq` (for the case of two `mb` of one organization that read the same latest
    /// height and so make the same sequences): it is open and has no escrow, order or bids, and
    /// only the sequence it takes is of the market's concern.
    pub fn add_foreign_deployment(&self, owner: &str, dseq: u64, height: u64) {
        self.state.borrow_mut().deployments.push(StoredDeployment {
            owner: owner.to_owned(),
            dseq,
            hash: Vec::new(),
            group: GroupSpec::default(),
            reclamation_min_window: None,
            escrow: 0,
            open: true,
            created_at: height,
            order: OrderState::Closed,
        });
    }

    /// Every deployment, in the order they were made.
    pub fn deployments(&self) -> Vec<StoredDeployment> {
        self.state.borrow().deployments.clone()
    }

    /// The lease `id` as `xs3`'s keeper reads it: found when a bid of it is active, with its
    /// deployment's hash, its group and its price (`ReplicaLease`).
    pub(crate) fn replica_lease(
        &self,
        id: &aura_chain_sdk::aura::xs3::v1::LeaseId,
    ) -> ReplicaLease {
        let state = self.state.borrow();
        let Some(lease) = state.bids.iter().find(|held| {
            held.state == bid::State::Active as i32
                && held.id.as_ref().is_some_and(|bid| {
                    (
                        bid.owner.as_str(),
                        bid.dseq,
                        bid.gseq,
                        bid.oseq,
                        bid.provider.as_str(),
                        bid.bseq,
                    ) == (
                        id.owner.as_str(),
                        id.dseq,
                        id.gseq,
                        id.oseq,
                        id.provider.as_str(),
                        id.bseq,
                    )
                })
        }) else {
            return ReplicaLease::default();
        };
        let mut info = ReplicaLease {
            found: true,
            lasts: true,
            reclaim_window: window_of(&lease.reclamation_window).unwrap_or_default(),
            price: lease.price.as_ref().map_or_else(Default::default, |price| {
                (price.denom.clone(), price.amount.parse().unwrap_or(0))
            }),
            ..ReplicaLease::default()
        };
        let Some(deployment) = state
            .deployments
            .iter()
            .find(|held| held.owner == id.owner && held.dseq == id.dseq)
        else {
            return info;
        };
        info.deployment_hash.clone_from(&deployment.hash);
        info.requirements = deployment
            .group
            .requirements
            .iter()
            .flat_map(|requirements| &requirements.attributes)
            .map(|attribute| (attribute.key.clone(), attribute.value.clone()))
            .collect();
        info.resources = deployment
            .group
            .resources
            .iter()
            .map(|unit| {
                let volumes = unit
                    .resource
                    .iter()
                    .flat_map(|resources| &resources.storage)
                    .map(|storage| {
                        let find = |key: &str| {
                            storage
                                .attributes
                                .iter()
                                .find(|attribute| attribute.key == key)
                                .map(|attribute| attribute.value.as_str())
                        };

                        ReplicaVolume {
                            class: find("class").unwrap_or_default().to_owned(),
                            persistent: find("persistent") == Some("true"),
                            size: value_of(storage.quantity.as_ref())
                                .and_then(|size| u64::try_from(size).ok())
                                .unwrap_or(u64::MAX),
                        }
                    })
                    .collect();

                (unit.count, volumes)
            })
            .collect();

        info
    }

    /// The bids on the deployment `dseq`, in the order they were made.
    pub fn bids_on(&self, dseq: u64) -> Vec<Bid> {
        let state = self.state.borrow();

        state
            .bids
            .iter()
            .filter(|held| held.id.as_ref().is_some_and(|id| id.dseq == dseq))
            .cloned()
            .collect()
    }
}

fn check_owner(owner: &str) -> Result<(), NodeRefusal> {
    sdk_address(owner).map(|_| ()).map_err(|reason| {
        SDK_INVALID_ADDRESS.wrap(format!("DeploymentID: Invalid Owner Address: {reason}"))
    })
}

fn check_id(id: Option<&DeploymentId>) -> Result<DeploymentId, NodeRefusal> {
    let id = id.cloned().unwrap_or_default();
    check_owner(&id.owner)?;
    if id.dseq == 0 {
        return Err(SDK_INVALID_REQUEST.wrap("DeploymentID: Invalid Deployment Sequence"));
    }

    Ok(id)
}

/// The number a `ResourceValue` holds: the digits of a `sdkmath.Int`.
fn value_of(value: Option<&ResourceValue>) -> Option<u128> {
    std::str::from_utf8(&value?.val).ok()?.parse().ok()
}

fn atoms_of(price: Option<&DecCoin>) -> Option<u128> {
    price?.amount.parse().ok()
}

/// What the group says wrong by the SDK's `GroupSpec.ValidateBasic` and the sum limits of its
/// units, or none.
fn group_problem(group: &GroupSpec) -> Option<String> {
    if group.name.is_empty() {
        return Some("empty group spec name".to_owned());
    }
    let (mut cpu, mut memory) = (0, 0);
    for unit in &group.resources {
        let Some(resources) = &unit.resource else {
            return Some("no resources".to_owned());
        };
        let within =
            |value: Option<u128>, least, most| value.is_some_and(|v| (least..=most).contains(&v));
        let gpu = resources
            .gpu
            .as_ref()
            .map(|gpu| (value_of(gpu.units.as_ref()), gpu.attributes.len()));
        let ok = resources.id != 0
            && within(
                resources
                    .cpu
                    .as_ref()
                    .and_then(|cpu| value_of(cpu.units.as_ref())),
                MIN_CPU,
                MAX_CPU,
            )
            && within(
                resources
                    .memory
                    .as_ref()
                    .and_then(|memory| value_of(memory.quantity.as_ref())),
                MIN_MEMORY,
                MAX_MEMORY,
            )
            && resources
                .storage
                .iter()
                .all(|volume| within(value_of(volume.quantity.as_ref()), MIN_STORAGE, MAX_STORAGE))
            && matches!(gpu, Some((Some(units), attributes)) if units <= MAX_GPU && (units > 0 || attributes == 0));
        if !ok {
            return Some(format!("invalid resources {}", resources.id));
        }
        let price = unit.price.as_ref();
        if !price.is_some_and(|price| !price.denom.is_empty())
            || atoms_of(price).is_none_or(|atoms| atoms > MAX_UNIT_PRICE * ATOMS)
        {
            return Some("invalid price object".to_owned());
        }
        cpu += value_of(resources.cpu.as_ref().and_then(|cpu| cpu.units.as_ref())).unwrap_or(0)
            * u128::from(unit.count);
        memory += value_of(
            resources
                .memory
                .as_ref()
                .and_then(|memory| memory.quantity.as_ref()),
        )
        .unwrap_or(0)
            * u128::from(unit.count);
    }
    (group.resources.is_empty() || cpu == 0 || memory == 0)
        .then(|| "invalid total resources".to_owned())
}

fn price_of(group: &GroupSpec) -> (String, u128) {
    let denom = group
        .resources
        .first()
        .and_then(|unit| unit.price.as_ref())
        .map(|price| price.denom.clone())
        .unwrap_or_default();
    let atoms = group
        .resources
        .iter()
        .map(|unit| atoms_of(unit.price.as_ref()).unwrap_or(0) * u128::from(unit.count))
        .sum();

    (denom, atoms)
}

/// `MsgCreateDeployment.ValidateBasic`.
fn validate_creation(message: &MsgCreateDeployment) -> Result<(), NodeRefusal> {
    check_id(message.id.as_ref())?;
    let deposit = message
        .deposit
        .clone()
        .unwrap_or_default()
        .amount
        .unwrap_or_default();
    if deposit.denom.is_empty() || deposit.amount.parse::<u128>().is_err() {
        return Err(INVALID_DEPOSIT.wrap("deposit is no coin"));
    }
    if message.groups.is_empty() {
        return Err(INVALID_GROUPS.wrap(""));
    }
    match message.hash.len() {
        0 => return Err(EMPTY_HASH.wrap("")),
        HASH_LENGTH => {}
        _ => return Err(INVALID_HASH.wrap("")),
    }
    for group in &message.groups {
        if let Some(problem) = group_problem(group) {
            return Err(GROUP_SPEC_INVALID.wrap(problem));
        }
        let (denom, _) = price_of(group);
        if deposit.amount != "0" && denom != deposit.denom {
            return Err(INVALID_DEPOSIT.wrap(format!(
                "Mismatched denominations ({} != {denom})",
                deposit.denom
            )));
        }
    }

    Ok(())
}

fn chain_duration(window: Duration) -> ChainDuration {
    ChainDuration {
        seconds: i64::try_from(window.as_secs()).unwrap_or(i64::MAX),
        nanos: 0,
    }
}

fn window_of(window: &Option<ChainDuration>) -> Option<Duration> {
    let window = window.as_ref()?;

    Some(Duration::new(
        u64::try_from(window.seconds).ok()?,
        u32::try_from(window.nanos).ok()?,
    ))
}

/// `msgServer.CreateDeployment`: the owner is the signer, the hosting account.
fn create_deployment(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgCreateDeployment,
) -> Result<MsgCreateDeploymentResponse, NodeRefusal> {
    let id = message.id.clone().unwrap_or_default();
    let mut state = state.borrow_mut();
    if state
        .deployments
        .iter()
        .any(|held| held.owner == id.owner && held.dseq == id.dseq)
    {
        return Err(DEPLOYMENT_EXISTS.wrap(""));
    }
    let deposit = message
        .deposit
        .clone()
        .unwrap_or_default()
        .amount
        .unwrap_or_default();
    let amount: u128 = deposit.amount.parse().unwrap_or(0);
    if deposit.denom != SETTLEMENT_DENOM || amount < state.min_deposit {
        return Err(INVALID_DEPOSIT.wrap(format!(
            "Deposit too low - {amount} < {} {SETTLEMENT_DENOM}",
            state.min_deposit
        )));
    }
    let reclamation = message
        .reclamation
        .as_ref()
        .map(|required| window_of(&required.min_window));
    if let Some(window) = reclamation {
        match window {
            Some(window) if (state.min_window..=state.max_window).contains(&window) => {}
            _ => return Err(INVALID_RECLAMATION.wrap("min_window outside the governance bounds")),
        }
    }
    if message.groups.len() != 1 {
        return Err(INVALID_GROUPS.wrap("the substitute models one group"));
    }
    if price_of(&message.groups[0]).0 != SETTLEMENT_DENOM {
        return Err(INVALID_PRICE.wrap("unsupported denomination"));
    }
    let owner = Address::parse(&id.owner).map_err(|reason| SDK_INVALID_ADDRESS.wrap(reason))?;
    bank.take(&owner, &deposit.denom, amount)?;

    state.deployments.push(StoredDeployment {
        owner: id.owner,
        dseq: id.dseq,
        hash: message.hash.to_vec(),
        group: message.groups[0].clone(),
        reclamation_min_window: reclamation.flatten(),
        escrow: amount,
        open: true,
        created_at: bank.height(),
        order: OrderState::Open,
    });

    Ok(MsgCreateDeploymentResponse {})
}

/// Gives the provider of `bid` its deposit back, as closing a bid's escrow account does.
fn refund(held: &mut BTreeMap<(String, u64, String), u128>, bank: &Bank<'_>, bid: &Bid) {
    let id = bid.id.clone().unwrap_or_default();
    if let Some(amount) = held.remove(&(id.owner, id.dseq, id.provider.clone())) {
        bank.pay(&id.provider, SETTLEMENT_DENOM, amount);
    }
}

/// `msgServer.CloseDeployment`: the escrow's deposit goes back to the owner, and the order, its
/// bids and its lease close.
fn close_deployment(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgCloseDeployment,
) -> Result<MsgCloseDeploymentResponse, NodeRefusal> {
    let id = message.id.unwrap_or_default();
    let mut state = state.borrow_mut();
    let held = state
        .deployments
        .iter_mut()
        .find(|held| held.owner == id.owner && held.dseq == id.dseq)
        .ok_or_else(|| DEPLOYMENT_NOT_FOUND.wrap(""))?;
    if !held.open {
        return Err(DEPLOYMENT_CLOSED.wrap(""));
    }
    bank.pay(&id.owner, SETTLEMENT_DENOM, held.escrow);
    held.escrow = 0;
    held.open = false;
    held.order = OrderState::Closed;
    let State {
        bids,
        held_deposits,
        ..
    } = &mut *state;
    for each in bids.iter_mut().filter(|each| {
        each.id
            .as_ref()
            .is_some_and(|bid| bid.owner == id.owner && bid.dseq == id.dseq)
    }) {
        // `OnBidClosed` closes the escrow account of an open bid and of the lease's alike.
        if each.state == bid::State::Open as i32 || each.state == bid::State::Active as i32 {
            refund(held_deposits, bank, each);
            each.state = bid::State::Closed as i32;
        }
    }

    Ok(MsgCloseDeploymentResponse {})
}

/// `msgServer.CreateLease`: the bid wins, the order is matched, and the other open bids of the
/// order are lost.
fn create_lease(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgCreateLease,
) -> Result<MsgCreateLeaseResponse, NodeRefusal> {
    let id = message.bid_id.unwrap_or_default();
    let mut state = state.borrow_mut();
    let same_order = |other: &BidId| {
        other.owner == id.owner
            && other.dseq == id.dseq
            && other.gseq == id.gseq
            && other.oseq == id.oseq
    };
    let won = state
        .bids
        .iter()
        .position(|held| held.id.as_ref() == Some(&id))
        .ok_or_else(|| BID_NOT_FOUND.wrap(""))?;
    if state.bids[won].state != bid::State::Open as i32 {
        return Err(BID_NOT_OPEN.wrap(""));
    }
    let deployment = state
        .deployments
        .iter_mut()
        .find(|held| held.owner == id.owner && held.dseq == id.dseq)
        .filter(|held| held.order == OrderState::Open)
        .ok_or_else(|| ORDER_NOT_OPEN.wrap(""))?;
    deployment.order = OrderState::Matched;
    let State {
        bids,
        held_deposits,
        ..
    } = &mut *state;
    for (index, each) in bids.iter_mut().enumerate() {
        if !each.id.as_ref().is_some_and(same_order) || each.state != bid::State::Open as i32 {
            continue;
        }
        if index != won {
            refund(held_deposits, bank, each);
        }
        each.state = if index == won {
            bid::State::Active
        } else {
            bid::State::Lost
        } as i32;
    }

    Ok(MsgCreateLeaseResponse {})
}

/// `MsgCloseBid.ValidateBasic`: the id, and a reason in the providers' range (10000..19999).
fn validate_close_bid(message: &MsgCloseBid) -> Result<(), NodeRefusal> {
    check_owner(&message.id.clone().unwrap_or_default().owner)?;
    if !(10_000..20_000).contains(&message.reason) {
        return Err(INVALID_LEASE_CLOSED_REASON
            .wrap(format!("value \"{}\" range 10000..19999", message.reason)));
    }

    Ok(())
}

/// `msgServer.CloseBid` for an open bid, the provider's withdrawal: the bid closes and its
/// deposit goes back to the provider. A bid that is not open has a lease to close or none
/// (`ErrUnknownLeaseForBid`); the substitute models only the lease of a bid with a reclamation
/// window, which the provider must start to reclaim first.
fn close_bid(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgCloseBid,
) -> Result<MsgCloseBidResponse, NodeRefusal> {
    let id = message.id.unwrap_or_default();
    let mut state = state.borrow_mut();
    let found = state
        .bids
        .iter()
        .position(|held| held.id.as_ref() == Some(&id))
        .ok_or_else(|| UNKNOWN_BID.wrap(""))?;
    if !state
        .deployments
        .iter()
        .any(|held| held.owner == id.owner && held.dseq == id.dseq)
    {
        return Err(UNKNOWN_ORDER_FOR_BID.wrap(""));
    }
    let State {
        bids,
        held_deposits,
        ..
    } = &mut *state;
    let held = &mut bids[found];
    match held.state {
        open if open == bid::State::Open as i32 => {
            refund(held_deposits, bank, held);
            held.state = bid::State::Closed as i32;

            Ok(MsgCloseBidResponse {})
        }
        active if active == bid::State::Active as i32 && held.reclamation_window.is_some() => {
            Err(RECLAMATION_NOT_STARTED.wrap(""))
        }
        active if active == bid::State::Active as i32 => Err(SDK_INVALID_REQUEST
            .wrap("the substitute closes no lease of a bid without a reclamation window")),
        _ => Err(UNKNOWN_LEASE_FOR_BID.wrap("")),
    }
}

/// Whether the attributes of a provider fit a group: every required attribute is the
/// provider's, and each volume's attributes are those of one of its `capabilities/storage/<n>`
/// groups (`MatchRequirements`, `MatchResourcesRequirements`).
fn provider_fits(attributes: &[Attribute], group: &GroupSpec) -> bool {
    let has = |key: &str, value: &str| {
        attributes
            .iter()
            .any(|held| held.key == key && held.value == value)
    };
    let required = group
        .requirements
        .iter()
        .flat_map(|requirements| &requirements.attributes);
    let volumes = group
        .resources
        .iter()
        .filter_map(|unit| unit.resource.as_ref())
        .flat_map(|resources| &resources.storage);

    required
        .into_iter()
        .all(|attribute| has(&attribute.key, &attribute.value))
        && volumes.into_iter().all(|volume| {
            let groups = attributes.iter().filter_map(|held| {
                held.key
                    .strip_prefix("capabilities/storage/")?
                    .split('/')
                    .next()
            });
            groups.into_iter().any(|number| {
                volume.attributes.iter().all(|attribute| {
                    has(
                        &format!("capabilities/storage/{number}/{}", attribute.key),
                        &attribute.value,
                    )
                })
            })
        })
}

/// The block from which `provider` bids on the order of `deployment`: `None` when it never will,
/// because its script says so, it has bid already, the order is full, or the order, the provider
/// and the script do not fit (a price of zero or above the order's, attributes or a window the
/// order does not take). `placed_here` counts the bids of the order made in this very block.
fn bid_from(
    state: &State,
    deployment: &StoredDeployment,
    provider: &str,
    script: &ScriptedBid,
    placed_here: usize,
) -> Option<u64> {
    let after = script.after_blocks?;
    let attributes = state.providers.get(provider)?;
    let (_, order_price) = price_of(&deployment.group);
    let on_this_order = |held: &&Bid| {
        held.id
            .as_ref()
            .is_some_and(|id| id.owner == deployment.owner && id.dseq == deployment.dseq)
    };
    let made = state
        .bids
        .iter()
        .filter(on_this_order)
        .any(|held| held.id.as_ref().is_some_and(|id| id.provider == provider));
    let on_order = state.bids.iter().filter(on_this_order).count() + placed_here;
    let window_allowed = script
        .window
        .is_none_or(|window| (state.min_window..=state.max_window).contains(&window))
        && deployment
            .reclamation_min_window
            .is_none_or(|least| script.window.is_some_and(|window| window >= least));

    (!made
        && script.price != 0
        && on_order < state.order_max_bids as usize
        && script.atoms() <= order_price
        && provider_fits(attributes, &deployment.group)
        && window_allowed)
        .then_some(deployment.created_at + after)
}

/// Whether a scripted provider has yet to bid on an open order after the block at `height`: the
/// node commits the blocks of the seconds a caller waits while it does, as a chain's blocks come.
fn bids_are_due(state: &State, height: u64) -> bool {
    state
        .deployments
        .iter()
        .filter(|held| held.order == OrderState::Open)
        .any(|deployment| {
            state.scripts.iter().any(|(provider, script)| {
                bid_from(state, deployment, provider, script, 0).is_some_and(|from| height < from)
            })
        })
}

/// What the scripted providers do at the end of a block: each bids on an open order its script
/// says it bids on by now.
fn place_scripted_bids(state: &mut State, height: u64, bank: &Bank<'_>) {
    let mut placed = Vec::new();
    for deployment in state
        .deployments
        .iter()
        .filter(|held| held.order == OrderState::Open)
    {
        let mut placed_here = 0;
        for (provider, script) in &state.scripts {
            let Some(from) = bid_from(state, deployment, provider, script, placed_here) else {
                continue;
            };
            if height < from {
                continue;
            }
            let id = BidId {
                owner: deployment.owner.clone(),
                dseq: deployment.dseq,
                gseq: 1,
                oseq: 1,
                provider: provider.clone(),
                bseq: 0,
            };
            // The provider pays the deposit of its bid; one that cannot does not bid.
            let deposit = state.bid_deposit;
            let paid = Address::parse(provider)
                .ok()
                .is_some_and(|account| bank.take(&account, SETTLEMENT_DENOM, deposit).is_ok());
            if !paid {
                continue;
            }
            state
                .held_deposits
                .insert((id.owner.clone(), id.dseq, provider.clone()), deposit);
            placed_here += 1;
            placed.push(Bid {
                id: Some(id),
                state: bid::State::Open as i32,
                price: Some(DecCoin {
                    denom: SETTLEMENT_DENOM.to_owned(),
                    amount: script.atoms().to_string(),
                }),
                created_at: i64::try_from(height).unwrap_or(i64::MAX),
                resources_offer: Vec::new(),
                reclamation_window: script.window.map(chain_duration),
            });
        }
    }
    state.bids.extend(placed);
}
