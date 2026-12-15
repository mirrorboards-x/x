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
//! settles its escrow (the lease's draws go to its provider, each entry goes back to its
//! depositor) and closes its order, every bid (a lease's too) and so the lease, and no provider
//! bids on the order after it.
//!
//! A lease closes the other open bids of its order and a close of the deployment closes all its
//! open ones and its lease's, each refunding its bid's deposit to its provider (the deposit is 0
//! until a test sets it, and its provider's balance pays it). An order refuses a bid once it has
//! `OrderMaxBids` (default 20), as `aura-node` does since 78a30611. The bids query gives the
//! bids as the chain's store does: by the order, then by the provider's address.
//!
//! The deployments query gives an owner's deployments by state (`active`, `closed`, both without
//! one) with their groups and in pages, and the leases query the leases of an owner and a
//! deployment in every state: a lease is made by `MsgCreateLease` and closed with its deployment
//! (`Querier.Deployments`, `Querier.Leases`). Their drift: both walk the stored list by owner and
//! sequence, whatever the filters (the chain walks the state index when it has no owner). A
//! deployment's escrow account is [`crate::escrow::EscrowAccount`], and `MsgAccountDeposit` merges
//! into the entry of its depositor, source and denomination, or adds one, as the keeper does
//! (`AccountDeposit`, `keeper.go:479` of aed68a15).
//!
//! A lease holds the reclamation window of its bid. A provider starts the reclamation
//! (`MsgLeaseStartReclaim`: the lease is `reclaiming`, with a deadline of the block's time and the
//! window) and, once the deadline has passed, closes the lease with `MsgCloseBid`, which closes
//! the bid and the order and pauses the deployment's group: the deployment stays active with a
//! closed lease and no order. The escrow of a deployment that runs out
//! ([`SubstituteMarket::run_out_escrow`]) closes the lease as `insufficient_funds`, then the
//! deployment and its group; what the escrow held is spent (the provider is paid it). The escrow's
//! hook tells the module `xs3` of each lease that closes (`OnLeaseClosed`, see
//! [`SubstituteMarket::on_lease_closed`]), whichever way it closes, and the replica at it leaves
//! there.
//!
//! Drift from `aura-node`: no escrow account of a bid; a deposit comes only from the signer's
//! balance, since the node models no `DepositAuthorization` (a grant source gives nothing); the
//! escrow's own drift, the run-out hook's debt included, is in [`crate::escrow`]; no
//! `MsgUpdateDeployment`, groups or `MsgCloseLease`; an invalid group is `GroupSpec invalid` (the
//! chain returns an unregistered error); a deployment's sequence of 0 is `invalid request`; one
//! group per deployment; the market's bounds of a reclamation window are the SDK's defaults, 1
//! hour to 30 days, until a test sets them; a bid counts toward `OrderMaxBids` while it is lost
//! too (the chain counts open, active and closed bids); the node's `block.max_gas` is -1 until a
//! test sets it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use aura_chain_sdk::aura::base::attributes::v1::Attribute;
use aura_chain_sdk::aura::base::resources::v1beta4::ResourceValue;
use aura_chain_sdk::aura::deployment::v1::{Deployment, DeploymentId, GroupId, deployment};
use aura_chain_sdk::aura::deployment::v1beta4::{
    Group, GroupSpec, MsgCloseDeployment, MsgCloseDeploymentResponse, MsgCreateDeployment,
    MsgCreateDeploymentResponse, Params as DeploymentParams, QueryDeploymentResponse,
    QueryDeploymentsResponse, QueryParamsResponse, group,
};
use aura_chain_sdk::aura::escrow::id::v1::Scope;
use aura_chain_sdk::aura::escrow::v1::{MsgAccountDeposit, MsgAccountDepositResponse};
use aura_chain_sdk::aura::market::v1::{
    BidId, Lease, LeaseClosedReason, LeaseId, Reclamation, lease,
};
use aura_chain_sdk::aura::market::v1beta5::{
    Bid, MsgCloseBid, MsgCloseBidResponse, MsgCreateLease, MsgCreateLeaseResponse,
    MsgLeaseStartReclaim, MsgLeaseStartReclaimResponse, MsgWithdrawLease, MsgWithdrawLeaseResponse,
    Params as MarketParams, QueryBidResponse, QueryBidsResponse, QueryLeaseResponse,
    QueryLeasesResponse, QueryParamsResponse as MarketParamsResponse, bid,
};
use aura_chain_sdk::aura::provider::v1beta4::{Provider, QueryProviderResponse};
use aura_chain_sdk::aura::xs3::v1::LeaseId as XsLeaseId;
use aura_chain_sdk::cosmos::base::v1beta1::{Coin, DecCoin};
use pbjson_types::Duration as ChainDuration;
use x_core::Address;
use x_ports::chain::deployment::{DEPLOYMENTS, PARAMS};
use x_ports::chain::market::{BIDS, LEASES, PARAMS as MARKET_PARAMS};
use x_ports::chain::provider::PROVIDER;

use crate::aura::{DENOM, SETTLEMENT_DENOM, SubstituteAura, module_error};
use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SDK_INVALID_REQUEST,
    SubstituteNode, paginate, sdk_address,
};
use crate::escrow::{EscrowAccount, EscrowEntry, EscrowState, PaymentClosed, PaymentRefused};
use crate::hosting::mount_message;

const DEPLOYMENT: &str = "deployment";
const ESCROW: &str = "escrow";
const MARKET: &str = "market";

pub const ESCROW_ACCOUNT_CLOSED: NodeError =
    module_error(ESCROW, 2, "account closed", GrpcCode::FailedPrecondition);
/// `ErrAccountOverdrawn` of `x/escrow`.
pub const ESCROW_ACCOUNT_OVERDRAWN: NodeError =
    module_error(ESCROW, 4, "account overdrawn", GrpcCode::FailedPrecondition);
pub const ESCROW_ACCOUNT_NOT_FOUND: NodeError =
    module_error(ESCROW, 3, "account not found", GrpcCode::NotFound);
/// `ErrPaymentClosed` of `x/escrow`.
pub const ESCROW_PAYMENT_CLOSED: NodeError =
    module_error(ESCROW, 7, "payment closed", GrpcCode::FailedPrecondition);
pub const ESCROW_INVALID_ID: NodeError =
    module_error(ESCROW, 12, "invalid ID", GrpcCode::InvalidArgument);
pub const ESCROW_INVALID_DEPOSIT: NodeError =
    module_error(ESCROW, 16, "invalid deposit", GrpcCode::InvalidArgument);
/// `deposit.ErrInvalidDepositSource`, registered under the codespace `aura`.
pub const INVALID_DEPOSIT_SOURCE: NodeError = module_error(
    "aura",
    4,
    "invalid deposit source",
    GrpcCode::InvalidArgument,
);
/// `mv1.ErrInvalidDeposit`, which `AuthorizeDeposits` returns when the sources cannot pay.
pub const MARKET_INVALID_DEPOSIT: NodeError =
    module_error(MARKET, 28, "deposit invalid", GrpcCode::InvalidArgument);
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
pub const UNKNOWN_LEASE: NodeError = module_error(MARKET, 7, "unknown lease", GrpcCode::NotFound);
pub const LEASE_NOT_ACTIVE: NodeError =
    module_error(MARKET, 10, "lease not active", GrpcCode::FailedPrecondition);
pub const BID_NOT_ACTIVE: NodeError =
    module_error(MARKET, 11, "bid not active", GrpcCode::FailedPrecondition);
pub const LEASE_NOT_RECLAMABLE: NodeError = module_error(
    MARKET,
    35,
    "lease does not have reclamation configured",
    GrpcCode::FailedPrecondition,
);
pub const LEASE_ALREADY_RECLAIMING: NodeError = module_error(
    MARKET,
    36,
    "reclamation already in progress",
    GrpcCode::FailedPrecondition,
);
pub const RECLAMATION_WINDOW_NOT_ELAPSED: NodeError = module_error(
    MARKET,
    38,
    "reclamation window has not elapsed",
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
/// What a deployment's deposit in `uact` is not below, as the params of the genesis give it.
pub const MIN_DEPOSIT: u128 = 500_000;
/// The same in `uakt`: `MinDeposits` of `DefaultParams` of the SDK's deployment module, which the
/// genesis of aura-node aed68a15 takes (`x/deployment/genesis.go`) and aura-ax does not override.
pub const MIN_DEPOSIT_AKT: u128 = 500_000;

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
    /// The reclamation of the lease has begun (`LeaseStartReclaim`).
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
    /// Its escrow account: the entries of its depositors, what its lease draws, its state.
    pub account: EscrowAccount,
    pub open: bool,
    /// The height of the block that made it.
    pub created_at: u64,
    order: OrderState,
    /// The state of its group: open, paused when a provider closed the lease of its bid, closed,
    /// or closed for want of funds.
    group_state: group::State,
}

impl StoredDeployment {
    /// What its escrow holds in whole `uact`, as of its last settlement: 0 once it is closed.
    pub fn escrow(&self) -> u128 {
        self.account.whole()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrderState {
    Open,
    Matched,
    Closed,
}

#[derive(Clone)]
struct State {
    /// `MinDeposits` of the deployment params, in `uact` and in `uakt`.
    min_deposit: u128,
    min_deposit_akt: u128,
    providers: BTreeMap<String, Vec<Attribute>>,
    scripts: BTreeMap<String, ScriptedBid>,
    deployments: Vec<StoredDeployment>,
    bids: Vec<Bid>,
    /// The leases `MsgCreateLease` made, in the order they were made: one stays, closed, when its
    /// deployment closes.
    leases: Vec<Lease>,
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
    /// What runs when a lease closes, whatever closes it (`OnEscrowPaymentClosed` calls the hook of
    /// the `xs3` module through the application's adapter).
    lease_hooks: Rc<RefCell<Vec<LeaseClosedHook>>>,
}

/// A hook of a closed lease: it gets the bank and the lease in the form of `xs3`, whose `bseq` is
/// 0.
pub(crate) type LeaseClosedHook = Rc<dyn Fn(&Bank<'_>, &XsLeaseId)>;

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
                min_deposit_akt: MIN_DEPOSIT_AKT,
                providers: BTreeMap::new(),
                scripts: BTreeMap::new(),
                deployments: Vec::new(),
                bids: Vec::new(),
                leases: Vec::new(),
                order_max_bids: 20,
                min_window: MIN_WINDOW,
                max_window: MAX_WINDOW,
                bid_deposit: 0,
                held_deposits: BTreeMap::new(),
                lease_hooks: Rc::new(RefCell::new(Vec::new())),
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
                    // In the order of the genesis: `uakt`, then `uact`.
                    min_deposits: vec![
                        Coin {
                            denom: DENOM.to_owned(),
                            amount: state.borrow().min_deposit_akt.to_string(),
                        },
                        Coin {
                            denom: SETTLEMENT_DENOM.to_owned(),
                            amount: state.borrow().min_deposit.to_string(),
                        },
                    ],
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
        node.answer_query(DEPLOYMENTS, move |request| {
            let filters = request.filters.clone().unwrap_or_default();
            let wanted: Vec<deployment::State> = match filters.state.as_str() {
                "" => vec![deployment::State::Active, deployment::State::Closed],
                named => match deployment::State::from_str_name(named) {
                    Some(deployment::State::Invalid) | None => {
                        return Err(NodeRefusal::status(
                            GrpcCode::InvalidArgument,
                            "invalid state value",
                        ));
                    }
                    Some(found) => vec![found],
                },
            };
            // The chain walks the owner's deployments by sequence, or the index of each state.
            let mut stored = state.borrow().deployments.clone();
            stored.sort_by_key(|held| (held.owner.clone(), held.dseq));
            let found: Vec<QueryDeploymentResponse> = stored
                .iter()
                .filter(|held| {
                    let held_state = if held.open {
                        deployment::State::Active
                    } else {
                        deployment::State::Closed
                    };
                    (filters.owner.is_empty() || filters.owner == held.owner)
                        && (filters.dseq == 0 || filters.dseq == held.dseq)
                        && wanted.contains(&held_state)
                })
                .map(deployment_response)
                .collect();
            let (deployments, page) = paginate(&found, request.pagination.as_ref())?;

            Ok(QueryDeploymentsResponse {
                deployments,
                pagination: Some(page),
            })
        });
        let state = market.state.clone();
        node.answer_query(LEASES, move |request| {
            let filters = request.filters.clone().unwrap_or_default();
            let wanted: Vec<lease::State> = match filters.state.as_str() {
                "" => vec![
                    lease::State::Active,
                    lease::State::InsufficientFunds,
                    lease::State::Closed,
                    lease::State::Reclaiming,
                ],
                named => match lease::State::from_str_name(named) {
                    Some(lease::State::Invalid) | None => {
                        return Err(NodeRefusal::status(
                            GrpcCode::InvalidArgument,
                            "invalid state value",
                        ));
                    }
                    Some(found) => vec![found],
                },
            };
            let mut stored = state.borrow().leases.clone();
            stored.sort_by_key(|held| {
                let id = held.id.clone().unwrap_or_default();

                (id.owner, id.dseq, id.gseq, id.oseq, id.provider, id.bseq)
            });
            let found: Vec<QueryLeaseResponse> = stored
                .into_iter()
                .filter(|held| {
                    let id = held.id.clone().unwrap_or_default();
                    (filters.owner.is_empty() || filters.owner == id.owner)
                        && (filters.dseq == 0 || filters.dseq == id.dseq)
                        && (filters.gseq == 0 || filters.gseq == id.gseq)
                        && (filters.oseq == 0 || filters.oseq == id.oseq)
                        && (filters.provider.is_empty() || filters.provider == id.provider)
                        && lease::State::try_from(held.state).is_ok_and(|s| wanted.contains(&s))
                })
                .map(|held| QueryLeaseResponse {
                    lease: Some(held),
                    escrow_payment: None,
                })
                .collect();
            let (leases, page) = paginate(&found, request.pagination.as_ref())?;

            Ok(QueryLeasesResponse {
                leases,
                pagination: Some(page),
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
            Some(aura.hosted()),
            &market.state,
            |message: &MsgAccountDeposit| message.signer.clone(),
            validate_account_deposit,
            account_deposit,
        );

        mount_message(
            node,
            None,
            &market.state,
            |message: &MsgCloseBid| message.id.clone().unwrap_or_default().provider,
            validate_close_bid,
            close_bid,
        );
        mount_message(
            node,
            None,
            &market.state,
            |message: &MsgWithdrawLease| message.id.clone().unwrap_or_default().provider,
            |message| check_owner(&message.id.clone().unwrap_or_default().owner),
            withdraw_lease,
        );
        mount_message(
            node,
            None,
            &market.state,
            |message: &MsgLeaseStartReclaim| message.id.clone().unwrap_or_default().provider,
            validate_start_reclaim,
            start_reclaim,
        );

        market
    }

    /// Runs `hook` for every lease that closes, in the block's message that closes it, as the
    /// application's payment hook calls the `xs3` module (`OnLeaseClosed`): a deployment's close,
    /// a provider's close of a lease after its reclamation, and the escrow running out.
    pub(crate) fn on_lease_closed(&self, hook: impl Fn(&Bank<'_>, &XsLeaseId) + 'static) {
        self.state
            .borrow()
            .lease_hooks
            .borrow_mut()
            .push(Rc::new(hook));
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

    /// A provider's `MsgCloseBid` for its bid on the deployment `dseq` of the hosting account,
    /// run by a hook of the node's end of block (see [`SubstituteNode::on_end_block`]): a bid is
    /// withdrawn, or the lease of a bid closed once its reclamation has run, at a moment a test
    /// chooses, with no transaction of the provider to sign.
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

    /// A provider's `MsgWithdrawLease` of its lease at the deployment `dseq` of `owner`, run by a
    /// hook of the node's end of block, as [`SubstituteMarket::withdraw_bid`] is: the account
    /// settles to this block and the provider is paid what the lease has drawn.
    pub fn withdraw_lease(
        &self,
        bank: &Bank<'_>,
        provider: &Address,
        owner: &str,
        dseq: u64,
    ) -> Result<(), NodeRefusal> {
        withdraw_lease(
            &self.state,
            provider,
            bank,
            MsgWithdrawLease {
                id: Some(LeaseId {
                    owner: owner.to_owned(),
                    dseq,
                    gseq: 1,
                    oseq: 1,
                    provider: provider.to_string(),
                    bseq: 0,
                }),
            },
        )
        .map(|_| ())
    }

    /// Stores the state of the escrow of the deployment `dseq` of `owner` as it is, a state of
    /// the store the chain's handlers never leave an active deployment in (an account stored as
    /// overdrawn or closed), for the guards that read it. It is drift on purpose: the debt of such
    /// an account is 0 here, and a lease is refused on it as on the chain's overdrawn account.
    pub fn script_escrow_state(&self, owner: &str, dseq: u64, state: EscrowState) {
        let mut guard = self.state.borrow_mut();
        let held = guard
            .deployments
            .iter_mut()
            .find(|held| held.owner == owner && held.dseq == dseq)
            .expect("a state is scripted for a deployment that exists");
        held.account.state = state;
    }

    /// The escrow of the deployment `dseq` of `owner` runs out, run by a hook of the node's end of
    /// block (see [`SubstituteNode::on_end_block`]): the lease of the deployment is closed as
    /// `insufficient_funds`, and then the deployment and its group. A deployment with no lease
    /// pays nothing, so its escrow does not run out.
    pub fn run_out_escrow(
        &self,
        bank: &Bank<'_>,
        owner: &str,
        dseq: u64,
    ) -> Result<(), NodeRefusal> {
        run_out(&self.state, bank, owner, dseq)
    }

    /// A provider's `MsgLeaseStartReclaim` of its lease at the deployment `dseq` of `owner`, run by
    /// a hook of the node's end of block, as [`SubstituteMarket::withdraw_bid`] is.
    pub fn start_reclaim(
        &self,
        bank: &Bank<'_>,
        provider: &Address,
        owner: &str,
        dseq: u64,
    ) -> Result<(), NodeRefusal> {
        start_reclaim(
            &self.state,
            provider,
            bank,
            MsgLeaseStartReclaim {
                id: Some(LeaseId {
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

    /// Sets the least deposit in `uakt`, the other denomination of `MinDeposits`, which a third
    /// party's deposit into an escrow that holds `uakt` must reach.
    pub fn set_min_deposit_akt(&self, amount: u128) {
        self.state.borrow_mut().min_deposit_akt = amount;
    }

    /// Another deployment of the hosting account `owner`, made at the block `height` with the
    /// sequence `dseq` (for the case of two `mb` of one organization that read the same latest
    /// height and so make the same sequences): it is open and has no escrow, order or bids, and
    /// only the sequence it takes is of the market's concern.
    pub fn add_foreign_deployment(&self, owner: &str, dseq: u64, height: u64) {
        self.add_deployment_of(owner, dseq, height, Vec::new(), GroupSpec::default());
    }

    /// An open deployment of `owner` with the sequence `dseq`, the `hash` and the `group`, made at
    /// the block `height` and holding no escrow, order or bid: a deployment of a bucket's
    /// replica that a test places beside the ones `mb` made (a second one at a place, or one of
    /// another bucket under the same hosting account).
    pub fn add_deployment_of(
        &self,
        owner: &str,
        dseq: u64,
        height: u64,
        hash: Vec<u8>,
        group: GroupSpec,
    ) {
        self.state.borrow_mut().deployments.push(StoredDeployment {
            owner: owner.to_owned(),
            dseq,
            hash,
            group,
            reclamation_min_window: None,
            account: EscrowAccount::empty(owner, height),
            open: true,
            created_at: height,
            order: OrderState::Closed,
            group_state: group::State::Open,
        });
    }

    /// A deposit by anyone into the escrow account of the open deployment `dseq` of `owner`, as
    /// `MsgAccountDeposit` leaves it: it merges into the entry of its depositor, source and
    /// denomination or is one more, last, that the close pays back to its depositor. A test makes
    /// it without a transaction, so it moves no coins and meets only the rules of the entries (the
    /// merge and the cap of 16), not those of the message (the denomination, the minimum, the
    /// source of a third party); an entry from a grant is the owner's own K-59 deposit. It panics
    /// when the cap refuses the entry, since a test places only what the chain keeps.
    pub fn deposit_entry(&self, owner: &str, dseq: u64, entry: EscrowEntry) {
        let mut state = self.state.borrow_mut();
        let held = state
            .deployments
            .iter_mut()
            .find(|held| held.owner == owner && held.dseq == dseq && held.open)
            .expect("a deposit is for an open deployment");
        held.account
            .deposit(entry)
            .expect("a test places no more entries than the cap of the chain");
    }

    /// A lease as a test writes it, which no handler made: a state of the store the chain's own
    /// handlers never reach (two leases that last at one deployment), for the guards that read it.
    pub fn script_lease(&self, lease: Lease) {
        self.state.borrow_mut().leases.push(lease);
    }

    /// The price of the lease of the deployment `dseq` as a test writes it, `atoms` of `uact` a
    /// block: one that no bid of the deployment's group makes, a state of the store the chain's
    /// own handlers never reach, for the guards that read the price. The escrow is not settled
    /// at it until a block draws it, so a test that reads only keeps its funds.
    pub fn script_lease_price(&self, dseq: u64, atoms: u128) {
        for lease in self
            .state
            .borrow_mut()
            .leases
            .iter_mut()
            .filter(|lease| lease.id.as_ref().is_some_and(|id| id.dseq == dseq))
        {
            lease.price = Some(DecCoin {
                denom: SETTLEMENT_DENOM.to_owned(),
                amount: atoms.to_string(),
            });
        }
    }

    /// Every lease, in the order they were made, closed ones too: its price, the height it was
    /// made at and the height it closed at.
    pub fn leases(&self) -> Vec<Lease> {
        self.state.borrow().leases.clone()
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
        let reclaiming = state.leases.iter().any(|held| {
            held.state == lease::State::Reclaiming as i32
                && held.id.as_ref().is_some_and(|lease| {
                    (lease.owner.as_str(), lease.dseq, lease.gseq, lease.oseq)
                        == (id.owner.as_str(), id.dseq, id.gseq, id.oseq)
                        && (lease.provider.as_str(), lease.bseq) == (id.provider.as_str(), id.bseq)
                })
        });
        let mut info = ReplicaLease {
            found: true,
            lasts: true,
            reclaiming,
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

/// The lease of a bid, in the form of the market.
fn lease_id_of(id: &BidId) -> LeaseId {
    LeaseId {
        owner: id.owner.clone(),
        dseq: id.dseq,
        gseq: id.gseq,
        oseq: id.oseq,
        provider: id.provider.clone(),
        bseq: id.bseq,
    }
}

/// Calls the hooks of the leases that closed, each with the lease as `xs3` writes it.
fn lease_closed(hooks: &Rc<RefCell<Vec<LeaseClosedHook>>>, bank: &Bank<'_>, closed: &[LeaseId]) {
    let hooks: Vec<LeaseClosedHook> = hooks.borrow().clone();
    for lease in closed {
        let lease = XsLeaseId {
            owner: lease.owner.clone(),
            dseq: lease.dseq,
            gseq: lease.gseq,
            oseq: lease.oseq,
            provider: lease.provider.clone(),
            bseq: 0,
        };
        for hook in &hooks {
            hook(bank, &lease);
        }
    }
}

/// The escrow account of an open deployment as the chain's query shows it.
fn escrow_of(held: &StoredDeployment) -> Option<aura_chain_sdk::aura::escrow::types::v1::Account> {
    Some(aura_chain_sdk::aura::escrow::types::v1::Account {
        id: None,
        state: Some(held.account.as_state()),
    })
}

fn deployment_response(held: &StoredDeployment) -> QueryDeploymentResponse {
    QueryDeploymentResponse {
        deployment: Some(Deployment {
            id: Some(DeploymentId {
                owner: held.owner.clone(),
                dseq: held.dseq,
            }),
            state: if held.open {
                deployment::State::Active
            } else {
                deployment::State::Closed
            } as i32,
            hash: held.hash.clone().into(),
            created_at: i64::try_from(held.created_at).unwrap_or(i64::MAX),
            reclamation: held.reclamation_min_window.map(|window| {
                aura_chain_sdk::aura::deployment::v1::DeploymentReclamation {
                    min_window: Some(chain_duration(window)),
                }
            }),
        }),
        groups: vec![Group {
            id: Some(GroupId {
                owner: held.owner.clone(),
                dseq: held.dseq,
                gseq: 1,
            }),
            state: held.group_state as i32,
            group_spec: Some(held.group.clone()),
            created_at: i64::try_from(held.created_at).unwrap_or(i64::MAX),
        }],
        escrow_account: escrow_of(held),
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
        account: EscrowAccount::create(&id.owner, amount, bank.height()),
        owner: id.owner,
        dseq: id.dseq,
        hash: message.hash.to_vec(),
        group: message.groups[0].clone(),
        reclamation_min_window: reclamation.flatten(),
        open: true,
        created_at: bank.height(),
        order: OrderState::Open,
        group_state: group::State::Open,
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
    let hooks = state.borrow().lease_hooks.clone();
    let mut state = state.borrow_mut();
    let held = state
        .deployments
        .iter_mut()
        .find(|held| held.owner == id.owner && held.dseq == id.dseq)
        .ok_or_else(|| DEPLOYMENT_NOT_FOUND.wrap(""))?;
    if !held.open {
        return Err(DEPLOYMENT_CLOSED.wrap(""));
    }
    held.account.close(bank.height(), bank);
    // `OnEscrowAccountClosed` and `OnEscrowPaymentClosed`: an account the close overdrew closes
    // the lease and the group as `insufficient_funds`, any other as closed with the reason
    // `unspecified`.
    let overdrawn = held.account.state == EscrowState::Overdrawn;
    held.open = false;
    held.group_state = if overdrawn {
        group::State::InsufficientFunds
    } else {
        group::State::Closed
    };
    held.order = OrderState::Closed;
    let State {
        bids,
        held_deposits,
        leases,
        ..
    } = &mut *state;
    let mut closed = Vec::new();
    for each in leases.iter_mut().filter(|each| {
        (each.state == lease::State::Active as i32 || each.state == lease::State::Reclaiming as i32)
            && each
                .id
                .as_ref()
                .is_some_and(|lease| lease.owner == id.owner && lease.dseq == id.dseq)
    }) {
        each.state = if overdrawn {
            lease::State::InsufficientFunds
        } else {
            lease::State::Closed
        } as i32;
        each.closed_on = i64::try_from(bank.height()).unwrap_or(i64::MAX);
        each.reason = if overdrawn {
            LeaseClosedReason::InsufficientFunds
        } else {
            LeaseClosedReason::Unspecified
        } as i32;
        closed.push(each.id.clone().unwrap_or_default());
    }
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

    drop(state);
    lease_closed(&hooks, bank, &closed);

    Ok(MsgCloseDeploymentResponse {})
}

/// The deployment an escrow id names: `<owner>/<dseq>` in the scope of deployments.
fn deployment_of(id: &aura_chain_sdk::aura::escrow::id::v1::Account) -> Option<(String, u64)> {
    let (owner, dseq) = id.xid.split_once('/')?;
    if id.scope != Scope::Deployment as i32 {
        return None;
    }

    Some((owner.to_owned(), dseq.parse().ok()?))
}

/// `MsgAccountDeposit.ValidateBasic`: the signer, the id, a deposit that is not zero, and sources
/// that are a balance or a grant, each once and at least one.
fn validate_account_deposit(message: &MsgAccountDeposit) -> Result<(), NodeRefusal> {
    use aura_chain_sdk::aura::base::deposit::v1::Source;

    check_owner(&message.signer)?;
    let id = message.id.clone().unwrap_or_default();
    if deployment_of(&id).is_none() {
        return Err(ESCROW_INVALID_ID.wrap(format!("{:?}", id.xid)));
    }
    let deposit = message.deposit.clone().unwrap_or_default();
    let amount: u128 = deposit
        .amount
        .clone()
        .unwrap_or_default()
        .amount
        .parse()
        .unwrap_or(0);
    if amount == 0 {
        return Err(ESCROW_INVALID_DEPOSIT.wrap(""));
    }
    if deposit.sources.is_empty() {
        return Err(INVALID_DEPOSIT_SOURCE.wrap("empty deposit sources"));
    }
    for (index, source) in deposit.sources.iter().enumerate() {
        if *source != Source::Balance as i32 && *source != Source::Grant as i32 {
            return Err(INVALID_DEPOSIT_SOURCE.wrap(format!("empty deposit source type {source}")));
        }
        if deposit.sources[..index].contains(source) {
            return Err(
                INVALID_DEPOSIT_SOURCE.wrap(format!("duplicate deposit source type {source}"))
            );
        }
    }

    Ok(())
}

/// `msgServer.AccountDeposit`: `AuthorizeDeposits` first: it reads the account (one that is not
/// there is refused), checks the rules of the deposit (`checkDepositRules`, the escrow cut), and
/// each source in its order gives what it can toward the amount: the signer's spendable balance for
/// a balance; the node models no `DepositAuthorization`, so a grant gives nothing, drift; `market`
/// code 28 when they fall short. Then `keeper.AccountDeposit` (`keeper.go:479` of aed68a15): an
/// account stored as closed is refused; otherwise the signer's coins become an entry of the account, merged into
/// its depositor's and refused past the cap. An account stored as open takes the entry and settles
/// nothing, however long its funds have run dry, so the next settlement draws from all of them;
/// one stored as overdrawn settles, pays its debt and refunds what is left, and closes when the
/// debt is paid.
fn account_deposit(
    state: &Rc<RefCell<State>>,
    signer: &Address,
    bank: &Bank<'_>,
    message: MsgAccountDeposit,
) -> Result<MsgAccountDepositResponse, NodeRefusal> {
    use aura_chain_sdk::aura::base::deposit::v1::Source;

    let id = message.id.clone().unwrap_or_default();
    let (owner, dseq) = deployment_of(&id).ok_or_else(|| ESCROW_INVALID_ID.wrap(""))?;
    let deposit = message.deposit.clone().unwrap_or_default();
    let coin = deposit.amount.clone().unwrap_or_default();
    let amount: u128 = coin.amount.parse().unwrap_or(0);
    let mut state = state.borrow_mut();
    let minimum = if coin.denom == SETTLEMENT_DENOM {
        Some(state.min_deposit)
    } else if coin.denom == DENOM {
        Some(state.min_deposit_akt)
    } else {
        None
    };
    let held = state
        .deployments
        .iter_mut()
        .find(|held| held.owner == owner && held.dseq == dseq)
        .ok_or_else(|| ESCROW_ACCOUNT_NOT_FOUND.wrap(""))?;
    // `checkDepositRules`: the denominations of `MinDeposits` only, and a third party deposits
    // from its balance alone, in a denomination the account holds, at least the minimum.
    let Some(minimum) = minimum else {
        return Err(ESCROW_INVALID_DEPOSIT.wrap(format!(
            "{} is not a denomination of MinDeposits, which are the only ones the owner may \
             deposit and the third parties may deposit into",
            coin.denom
        )));
    };
    if signer.as_str() != held.account.owner {
        if deposit.sources != [Source::Balance as i32] {
            return Err(ESCROW_INVALID_DEPOSIT.wrap(format!(
                "a third-party deposit comes from the balance alone, not from {:?}",
                deposit.sources
            )));
        }
        if !held.account.holds(&coin.denom) {
            return Err(ESCROW_INVALID_DEPOSIT.wrap(format!(
                "the account holds no {}, a third party deposits only in denominations the \
                 account holds",
                coin.denom
            )));
        }
        if amount < minimum {
            return Err(ESCROW_INVALID_DEPOSIT.wrap(format!(
                "third-party deposit below the minimum {minimum}{}",
                coin.denom
            )));
        }
    }
    let mut remainder = amount;
    let mut entries = Vec::new();
    for source in &deposit.sources {
        if *source == Source::Balance as i32 {
            let taken = remainder.min(bank.balance(signer, &coin.denom));
            if taken > 0 {
                entries.push(EscrowEntry::of(
                    signer.as_str(),
                    Source::Balance,
                    &coin.denom,
                    taken,
                    bank.height(),
                ));
                remainder -= taken;
            }
        }
        if remainder == 0 {
            break;
        }
    }
    if remainder > 0 {
        return Err(MARKET_INVALID_DEPOSIT.wrap("insufficient balance"));
    }
    if held.account.state == EscrowState::Closed {
        return Err(ESCROW_ACCOUNT_CLOSED.wrap(""));
    }
    for entry in entries {
        let (taken, denom) = (entry.atoms / crate::escrow::ATOMS, entry.denom.clone());
        held.account.deposit(entry).map_err(|capped| {
            ESCROW_INVALID_DEPOSIT.wrap(format!(
                "the account holds {capped} entries outside the owner's balance \
                 (MaxDepositEntries)"
            ))
        })?;
        bank.take(signer, &denom, taken)?;
    }
    if held.account.state == EscrowState::Overdrawn {
        held.account.settle_debt(bank);
    }

    Ok(MsgAccountDepositResponse {})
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
    let rate: u128 = state.bids[won]
        .price
        .as_ref()
        .and_then(|price| price.amount.parse().ok())
        .unwrap_or(0);
    if state.bids[won].state != bid::State::Open as i32 {
        return Err(BID_NOT_OPEN.wrap(""));
    }
    let deployment = state
        .deployments
        .iter_mut()
        .find(|held| held.owner == id.owner && held.dseq == id.dseq)
        .filter(|held| held.order == OrderState::Open)
        .ok_or_else(|| ORDER_NOT_OPEN.wrap(""))?;
    // `PaymentCreate`: the account settles, and the lease draws its price a block from then on;
    // an account stored as closed or overdrawn, or overdrawn by the settlement, refuses it.
    deployment
        .account
        .start_payment(bank.height(), &id.provider, rate)
        .map_err(|refused| match refused {
            PaymentRefused::AccountClosed => ESCROW_ACCOUNT_CLOSED.wrap(""),
            PaymentRefused::AccountOverdrawn => ESCROW_ACCOUNT_OVERDRAWN.wrap(""),
        })?;
    deployment.order = OrderState::Matched;
    let State {
        bids,
        held_deposits,
        leases,
        ..
    } = &mut *state;
    leases.push(Lease {
        id: Some(LeaseId {
            owner: id.owner.clone(),
            dseq: id.dseq,
            gseq: id.gseq,
            oseq: id.oseq,
            provider: id.provider.clone(),
            bseq: id.bseq,
        }),
        state: lease::State::Active as i32,
        price: bids[won].price.clone(),
        created_at: i64::try_from(bank.height()).unwrap_or(i64::MAX),
        // The lease holds the window of its bid, and the reclamation has not begun.
        reclamation: bids[won].reclamation_window.map(|window| Reclamation {
            window: Some(window),
            ..Default::default()
        }),
        ..Default::default()
    });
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

/// `msgServer.CloseBid`, the provider's: an open bid is withdrawn, closed with its deposit going
/// back to the provider; the lease of an active bid is closed once the provider has started its
/// reclamation (`LeaseStartReclaim`) and the window has passed (`ErrReclamationNotStarted`,
/// `ErrReclamationWindowNotElapsed`, `ErrLeaseNotActive` for a lease in no state to close), which
/// closes the lease, the bid and the order and pauses the deployment's group, leaving the
/// deployment active with no order (`Deployment.OnBidClosed`).
fn close_bid(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgCloseBid,
) -> Result<MsgCloseBidResponse, NodeRefusal> {
    let id = message.id.unwrap_or_default();
    let hooks = state.borrow().lease_hooks.clone();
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
        leases,
        deployments,
        ..
    } = &mut *state;
    if bids[found].state == bid::State::Open as i32 {
        refund(held_deposits, bank, &bids[found]);
        bids[found].state = bid::State::Closed as i32;

        return Ok(MsgCloseBidResponse {});
    }

    let lease = leases
        .iter_mut()
        .find(|held| {
            held.id.as_ref().is_some_and(|lease| {
                (
                    &lease.owner,
                    lease.dseq,
                    lease.gseq,
                    lease.oseq,
                    &lease.provider,
                    lease.bseq,
                ) == (&id.owner, id.dseq, id.gseq, id.oseq, &id.provider, id.bseq)
            })
        })
        .ok_or_else(|| UNKNOWN_LEASE_FOR_BID.wrap(""))?;
    match lease.state {
        active if active == lease::State::Active as i32 => {
            if lease.reclamation.is_some() {
                return Err(RECLAMATION_NOT_STARTED.wrap(""));
            }
        }
        reclaiming if reclaiming == lease::State::Reclaiming as i32 => {
            let deadline = lease
                .reclamation
                .as_ref()
                .map_or(0, |reclamation| reclamation.deadline);
            if bank.block_time().seconds < deadline {
                return Err(RECLAMATION_WINDOW_NOT_ELAPSED.wrap(""));
            }
        }
        _ => return Err(LEASE_NOT_ACTIVE.wrap("")),
    }
    if bids[found].state != bid::State::Active as i32 {
        return Err(BID_NOT_ACTIVE.wrap(""));
    }
    if let Some(held) = deployments
        .iter_mut()
        .find(|held| held.owner == id.owner && held.dseq == id.dseq)
    {
        if held.group_state == group::State::Open {
            held.group_state = group::State::Paused;
        }
        held.order = OrderState::Closed;
        // `PaymentClose`: the account settles to this block, the provider is paid and the
        // payment closed, so the lease draws nothing after it.
        held.account.close_payment(bank.height(), bank);
        if held.account.state == EscrowState::Overdrawn {
            held.open = false;
            held.group_state = group::State::InsufficientFunds;
        }
    }
    lease.state = lease::State::Closed as i32;
    lease.closed_on = i64::try_from(bank.height()).unwrap_or(i64::MAX);
    lease.reason = message.reason;
    refund(held_deposits, bank, &bids[found]);
    bids[found].state = bid::State::Closed as i32;
    let closed = lease_id_of(&id);
    drop(state);
    lease_closed(&hooks, bank, &[closed]);

    Ok(MsgCloseBidResponse {})
}

/// `msgServer.WithdrawLease`, the provider's: a lease that is not closed is paid what it has
/// drawn (`PaymentWithdraw`: the account settles first); a lease whose account the settlement
/// overdraws is closed as `insufficient_funds` with its deployment, and a withdraw of such a
/// lease finds the payment of its account not open: `ErrPaymentClosed`, which the deployment's
/// being closed does not hide.
fn withdraw_lease(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgWithdrawLease,
) -> Result<MsgWithdrawLeaseResponse, NodeRefusal> {
    let id = message.id.unwrap_or_default();
    let overdrawn = {
        let mut guard = state.borrow_mut();
        let lease = guard
            .leases
            .iter()
            .find(|held| held.id.as_ref() == Some(&id))
            .ok_or_else(|| UNKNOWN_LEASE.wrap(""))?;
        if lease.state == lease::State::Closed as i32 {
            return Err(LEASE_NOT_ACTIVE.wrap(""));
        }
        let held = guard
            .deployments
            .iter_mut()
            .find(|held| held.owner == id.owner && held.dseq == id.dseq)
            .ok_or_else(|| DEPLOYMENT_NOT_FOUND.wrap(""))?;
        held.account
            .withdraw_payment(bank.height(), bank)
            .map_err(|PaymentClosed| ESCROW_PAYMENT_CLOSED.wrap(""))?;
        held.account.state == EscrowState::Overdrawn
    };
    if overdrawn {
        close_for_funds(state, bank, &id.owner, id.dseq, false)?;
    }

    Ok(MsgWithdrawLeaseResponse {})
}

/// `msgServer.LeaseStartReclaim`, the provider's: the lease of its bid, active and with a window,
/// becomes `reclaiming`, and its deadline is the block's time and the window.
fn start_reclaim(
    state: &Rc<RefCell<State>>,
    _signer: &Address,
    bank: &Bank<'_>,
    message: MsgLeaseStartReclaim,
) -> Result<MsgLeaseStartReclaimResponse, NodeRefusal> {
    let id = message.id.unwrap_or_default();
    let mut state = state.borrow_mut();
    let lease = state
        .leases
        .iter_mut()
        .find(|held| held.id.as_ref() == Some(&id))
        .ok_or_else(|| UNKNOWN_LEASE.wrap(""))?;
    if lease.state != lease::State::Active as i32 {
        return Err(LEASE_NOT_ACTIVE.wrap(""));
    }
    let reclamation = lease
        .reclamation
        .as_mut()
        .ok_or_else(|| LEASE_NOT_RECLAMABLE.wrap(""))?;
    if reclamation.started_at != 0 {
        return Err(LEASE_ALREADY_RECLAIMING.wrap(""));
    }
    let window = reclamation
        .window
        .as_ref()
        .map_or(0, |window| window.seconds);
    reclamation.started_at = i64::try_from(bank.height()).unwrap_or(i64::MAX);
    reclamation.deadline = bank.block_time().seconds.saturating_add(window);
    reclamation.reason = message.reason;
    lease.state = lease::State::Reclaiming as i32;

    Ok(MsgLeaseStartReclaimResponse {})
}

/// `MsgLeaseStartReclaim.ValidateBasic`: a reason in the providers' range, as `MsgCloseBid`'s.
fn validate_start_reclaim(message: &MsgLeaseStartReclaim) -> Result<(), NodeRefusal> {
    check_owner(&message.id.clone().unwrap_or_default().owner)?;
    if !(10_000..20_000).contains(&message.reason) {
        return Err(INVALID_LEASE_CLOSED_REASON
            .wrap(format!("value \"{}\" range 10000..19999", message.reason)));
    }

    Ok(())
}

/// The escrow of the deployment `dseq` of `owner` has run out: the payment of its lease is
/// overdrawn, so the lease, its bid and its order close (`OnEscrowPaymentClosed`: the lease is
/// `insufficient_funds`), and then the account is overdrawn too, which closes the deployment and
/// its group as `insufficient_funds` (`OnEscrowAccountClosed`). What the escrow held is spent.
fn run_out(
    state: &Rc<RefCell<State>>,
    bank: &Bank<'_>,
    owner: &str,
    dseq: u64,
) -> Result<(), NodeRefusal> {
    close_for_funds(state, bank, owner, dseq, true)
}

/// The lease of the deployment closes as `insufficient_funds`, and its bids, order, group and
/// deployment with it (`OnEscrowAccountClosed`, `OnEscrowPaymentClosed`); `spend_all` when the
/// escrow ran out by a hook and no settlement drew it.
fn close_for_funds(
    state: &Rc<RefCell<State>>,
    bank: &Bank<'_>,
    owner: &str,
    dseq: u64,
    spend_all: bool,
) -> Result<(), NodeRefusal> {
    let hooks = state.borrow().lease_hooks.clone();
    let mut state = state.borrow_mut();
    let State {
        bids,
        held_deposits,
        leases,
        deployments,
        ..
    } = &mut *state;
    let held = deployments
        .iter_mut()
        .find(|held| held.owner == owner && held.dseq == dseq)
        .ok_or_else(|| DEPLOYMENT_NOT_FOUND.wrap(""))?;
    if !held.open {
        return Err(DEPLOYMENT_CLOSED.wrap(""));
    }
    let mine: Vec<usize> = leases
        .iter()
        .enumerate()
        .filter(|(_, each)| {
            (each.state == lease::State::Active as i32
                || each.state == lease::State::Reclaiming as i32)
                && each
                    .id
                    .as_ref()
                    .is_some_and(|lease| lease.owner == owner && lease.dseq == dseq)
        })
        .map(|(index, _)| index)
        .collect();
    if mine.is_empty() {
        return Err(SDK_INVALID_REQUEST.wrap(
            "the escrow of a deployment with no lease pays nothing, so it does not run out",
        ));
    }
    let mut closed = Vec::new();
    for index in mine {
        closed.push(leases[index].id.clone().unwrap_or_default());
        leases[index].state = lease::State::InsufficientFunds as i32;
        leases[index].closed_on = i64::try_from(bank.height()).unwrap_or(i64::MAX);
        leases[index].reason = LeaseClosedReason::InsufficientFunds as i32;
    }
    for each in bids.iter_mut().filter(|each| {
        each.id
            .as_ref()
            .is_some_and(|bid| bid.owner == owner && bid.dseq == dseq)
    }) {
        if each.state == bid::State::Open as i32 || each.state == bid::State::Active as i32 {
            refund(held_deposits, bank, each);
            each.state = bid::State::Closed as i32;
        }
    }
    if spend_all {
        held.account.spend_all(bank);
    }
    held.open = false;
    held.order = OrderState::Closed;
    held.group_state = group::State::InsufficientFunds;
    drop(state);
    lease_closed(&hooks, bank, &closed);

    Ok(())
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
