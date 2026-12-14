//! The swap of the `bme` module of `aura-node` on the substitute node, in memory (aura-spec ID-71
//! and `x/bme`: `MsgBurnMint`, `MsgMintACT` and `MsgBurnACT`), as far as `x s3 mb` needs it: the
//! hosting account of an organization swaps `uakt` for the `uact` that a replica's reserve is
//! paid in (XS-59), through `MsgHostingExec`.
//!
//! A request is what `RequestBurnMint` does: the checks of the message, the route (`uakt` to
//! `uact` or back, `ErrInvalidDenom`), the coins taken from the account (the bank's
//! `insufficient funds`) and a record queued under an identifier of the denominations, the
//! source, the height and the number of the request in its block, which counts from 1 in each
//! block. The `EndBlocker` settles at epoch blocks only: the first is `min_epoch_blocks` (10) after
//! the height the module is mounted at (the substitute's convention for the height of the
//! genesis, from which `InitGenesis` sets both epochs to 10), and each next one that many after the
//! block it settled in; a request in an epoch block settles in its own block,
//! since the `EndBlocker` runs after the transactions. A settlement computes the result exactly,
//! `amount * price of the burned / price of the minted`, and then: a result that truncates to
//! zero is cancelled (`ErrEpsilon`), a mint of `uact` below `min_mint` (10 ACT) is cancelled
//! (`ErrMinimumMint`), and a cancelled swap gives the burned coins back to the owner. Otherwise
//! the spread, `mint_spread_bps` (25) for a mint of ACT and `settle_spread_bps` (0) for a burn of
//! it, is taken from the exact result before it is rounded, and the owner gets the truncated
//! result less the truncated spread. The params are the genesis defaults of the SDK's
//! `DefaultParams`; a test sets them ([`SubstituteBme::set_mint_spread`],
//! [`SubstituteBme::set_settle_spread`], [`SubstituteBme::set_min_mint`]) and the price of `uakt`.
//!
//! The ledger answers `LedgerRecords` (the filters `source`, `denom`, `to_denom` and `status`),
//! with a record for every request: pending until it settles, then executed with what was burned
//! and minted, or cancelled with its reason (`ErrEpsilon` or `ErrMinimumMint`).
//!
//! A request in progress with the hosting account as its source holds the account's identity
//! (ID-35): `MsgDeleteIdentity` refuses it with `ErrIdentityHoldsObjects`, whatever the account's
//! balance, until the swap settles. The transfer guard of ID-71 for it is not modelled, since the
//! node refuses the `IDENTITY` takeover.
//!
//! Not modelled: the oracle beyond the one price of `akt` and its health flag, the collateral
//! ratio and the circuit breaker, the two epochs (burn and mint) the module keeps, which here are
//! one, the `max_endblocker_records` and `max_pending_attempts` limits and the retries of a swap
//! that failed to settle, the supply check of a burn of `uact`, the events, and the send
//! restriction of `uact` (a payout from a module account always passes it). The prices are what a
//! test sets, in millionths of a dollar: `uact` is always 1 dollar. `Params` and the oracle's
//! `AggregatedPrice` answer what a caller needs to compute a swap: the spread, the minimum of a
//! mint and the price of `akt`.

use std::cell::RefCell;
use std::rc::Rc;

use aura_chain_sdk::aura::bme::v1::{
    CoinPrice, LedgerCanceledRecord, LedgerPendingRecord, LedgerRecord, LedgerRecordId,
    LedgerRecordStatus, MsgBurnAct, MsgBurnActResponse, MsgBurnMint, MsgBurnMintResponse,
    MsgMintAct, MsgMintActResponse, Params, QueryLedgerRecordEntry, QueryLedgerRecordsResponse,
    QueryParamsResponse, ledger_canceled_record::BmCancelReason, query_ledger_record_entry::Record,
};
use aura_chain_sdk::aura::oracle::v1::{
    AggregatedPrice, PriceHealth, QueryAggregatedPriceResponse,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use x_core::Address;
use x_ports::chain::bme::{LEDGER_RECORDS, PARAMS};
use x_ports::chain::identity::hosting_account;
use x_ports::chain::oracle::{AGGREGATED_PRICE, AKT};

use crate::aura::{DENOM, SETTLEMENT_DENOM, SubstituteAura, module_error};
use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INSUFFICIENT_FUNDS,
    SDK_INVALID_ADDRESS, SDK_INVALID_COINS, SDK_INVALID_REQUEST, SubstituteNode, paginate,
};
use crate::hosting::mount_message;

const BME: &str = "bme";

pub const UNAUTHORIZED: NodeError = module_error(BME, 3, "unauthorized", GrpcCode::Unauthenticated);
pub const INVALID_AMOUNT: NodeError =
    module_error(BME, 8, "invalid amount", GrpcCode::InvalidArgument);
pub const INVALID_DENOM: NodeError =
    module_error(BME, 9, "invalid denomination", GrpcCode::InvalidArgument);

/// The oracle's refusal of a price its feed does not stand behind.
pub const ORACLE_PRICE_STALLED: NodeError =
    module_error("oracle", 4, "price stalled", GrpcCode::Unknown);

/// The price of one `uakt` in millionths of a dollar until a test sets another: a dollar.
pub const AKT_PRICE: u128 = 1_000_000;

/// The price of `uact`, always a dollar, in millionths.
const ACT_PRICE: u128 = 1_000_000;

/// The most basis points a spread may be.
const BASIS_POINTS: u128 = 10_000;

/// A request that waits for its settlement (`LedgerPendingRecord` under its identifier).
#[derive(Clone)]
struct Pending {
    id: LedgerRecordId,
    owner: String,
    to: String,
    burn: Coin,
    mint_denom: String,
}

/// A request that settled: what became of it.
#[derive(Clone)]
struct Settled {
    pending: Pending,
    /// The reason it was cancelled, or what was minted and kept back as the spread.
    outcome: Result<(u128, u128), BmCancelReason>,
}

#[derive(Clone)]
struct State {
    /// The price of `uakt`, in millionths of a dollar.
    akt_price: u128,
    /// The spread of a mint of ACT in basis points: what stays in the module of what is minted.
    mint_spread_bps: u32,
    /// The spread of a burn of ACT.
    settle_spread_bps: u32,
    /// The least a mint of `uact` may be.
    min_mint: u128,
    /// Whether the oracle's feed of the price of `akt` is healthy.
    price_healthy: bool,
    /// The blocks between two epochs.
    epoch_blocks: u64,
    /// The height of the next epoch block: the first is `epoch_blocks` after the height the
    /// module was mounted at, as `InitGenesis` sets both epochs.
    next_epoch: u64,
    pending: Vec<Pending>,
    settled: Vec<Settled>,
    /// The height above which the account's coins are gone before a swap's request: another
    /// transaction of the same block took them ([`SubstituteBme::spend_before_blocks_above`]).
    spent_above: Option<u64>,
    /// The height of the block that took the last request, and how many that block took.
    last_request: (i64, i64),
}

/// The `bme` module, mounted on one node.
#[derive(Clone)]
pub struct SubstituteBme {
    state: Rc<RefCell<State>>,
}

impl SubstituteBme {
    /// The module with no swap and `uakt` at a dollar, answering on `node`; the swaps of the hosting
    /// accounts of `aura` run inside a `MsgHostingExec` too.
    pub fn mount_on(node: &SubstituteNode, aura: &SubstituteAura) -> Self {
        let bme = Self {
            state: Rc::new(RefCell::new(State {
                akt_price: AKT_PRICE,
                mint_spread_bps: 25,
                settle_spread_bps: 0,
                min_mint: 10_000_000,
                price_healthy: true,
                epoch_blocks: 10,
                next_epoch: node.height() + 10,
                pending: Vec::new(),
                settled: Vec::new(),
                spent_above: None,
                last_request: (0, 0),
            })),
        };

        let state = bme.state.clone();
        node.keep_module_state(move || -> RestoreState {
            let saved = state.borrow().clone();
            let state = state.clone();

            Box::new(move || *state.borrow_mut() = saved)
        });
        let state = bme.state.clone();
        node.on_end_block(move |height, bank| settle(&state, height, bank));
        // A swap in progress with the hosting account as its source holds its identity (ID-35,
        // `hostingSwaps`): the identity is not deleted until the swap settles.
        let state = bme.state.clone();
        aura.add_holder(move |identity_id, _control_epoch| {
            let account = hosting_account(identity_id);

            state
                .borrow()
                .pending
                .iter()
                .any(|pending| pending.id.source == account.as_str())
        });

        let state = bme.state.clone();
        node.answer_query(PARAMS, move |_request| {
            let state = state.borrow();

            Ok(QueryParamsResponse {
                params: Some(Params {
                    min_epoch_blocks: i64::try_from(state.epoch_blocks).unwrap_or(i64::MAX),
                    mint_spread_bps: state.mint_spread_bps,
                    settle_spread_bps: state.settle_spread_bps,
                    min_mint: vec![Coin {
                        denom: SETTLEMENT_DENOM.to_owned(),
                        amount: state.min_mint.to_string(),
                    }],
                    ..Default::default()
                }),
            })
        });
        // The oracle's price of AKT, which is the price a test sets, as the chain writes a
        // decimal: 18 digits after the point.
        let state = bme.state.clone();
        node.answer_query(AGGREGATED_PRICE, move |request| {
            if request.denom != AKT {
                return Err(SDK_INVALID_REQUEST.wrap(format!("no price of {:?}", request.denom)));
            }
            let state = state.borrow();
            let price = state.akt_price;

            Ok(QueryAggregatedPriceResponse {
                aggregated_price: Some(AggregatedPrice {
                    denom: AKT.to_owned(),
                    twap: format!("{}.{:06}000000000000", price / 1_000_000, price % 1_000_000),
                    ..Default::default()
                }),
                price_health: Some(PriceHealth {
                    denom: AKT.to_owned(),
                    is_healthy: state.price_healthy,
                    ..Default::default()
                }),
            })
        });

        let state = bme.state.clone();
        node.answer_query(LEDGER_RECORDS, move |request| {
            let filters = request.filters.clone().unwrap_or_default();
            let wanted = |text: &str, held: &str| text.is_empty() || text == held;
            let found: Vec<_> = entries(&state.borrow())
                .into_iter()
                .filter(|entry| {
                    let id = entry.id.clone().unwrap_or_default();
                    let status = LedgerRecordStatus::try_from(entry.status)
                        .map(|status| status.as_str_name().to_owned())
                        .unwrap_or_default();

                    // The status filter names one status, as the enum's name or its last word:
                    // `ledger_record_status_pending` or `pending`, and never a part of one.
                    let named = filters.status.to_ascii_lowercase();
                    let status_matches = named.is_empty()
                        || status == named
                        || status.strip_prefix("ledger_record_status_") == Some(named.as_str());

                    wanted(&filters.source, &id.source)
                        && wanted(&filters.denom, &id.denom)
                        && wanted(&filters.to_denom, &id.to_denom)
                        && status_matches
                })
                .collect();
            let (records, page) = paginate(&found, request.pagination.as_ref())?;

            Ok(QueryLedgerRecordsResponse {
                records,
                pagination: Some(page),
            })
        });

        mount_message(
            node,
            Some(aura.hosted()),
            &bme.state,
            |message: &MsgBurnMint| message.owner.clone(),
            |message| {
                validate_swap(&message.owner, &message.to, message.coins_to_burn.as_ref())?;
                check_denom(&message.denom_to_mint)
            },
            |state, _signer, bank, message| {
                let id = request(
                    state,
                    bank,
                    &message.owner,
                    &message.to,
                    message.coins_to_burn.unwrap_or_default(),
                    &message.denom_to_mint,
                )?;

                Ok(MsgBurnMintResponse {
                    id: Some(id),
                    ..Default::default()
                })
            },
        );
        mount_message(
            node,
            Some(aura.hosted()),
            &bme.state,
            |message: &MsgMintAct| message.owner.clone(),
            |message| validate_swap(&message.owner, &message.to, message.coins_to_burn.as_ref()),
            |state, _signer, bank, message| {
                let id = request(
                    state,
                    bank,
                    &message.owner,
                    &message.to,
                    message.coins_to_burn.unwrap_or_default(),
                    SETTLEMENT_DENOM,
                )?;

                Ok(MsgMintActResponse {
                    id: Some(id),
                    ..Default::default()
                })
            },
        );
        mount_message(
            node,
            Some(aura.hosted()),
            &bme.state,
            |message: &MsgBurnAct| message.owner.clone(),
            |message| validate_swap(&message.owner, &message.to, message.coins_to_burn.as_ref()),
            |state, _signer, bank, message| {
                let id = request(
                    state,
                    bank,
                    &message.owner,
                    &message.to,
                    message.coins_to_burn.unwrap_or_default(),
                    DENOM,
                )?;

                Ok(MsgBurnActResponse {
                    id: Some(id),
                    ..Default::default()
                })
            },
        );

        bme
    }

    /// Sets the price of one `uakt` in millionths of a dollar, from the next request's
    /// settlement on.
    pub fn set_akt_price(&self, micro_usd: u128) {
        self.state.borrow_mut().akt_price = micro_usd;
    }

    /// Sets the spread of a mint of ACT in basis points, from the next settlement on.
    ///
    /// # Panics
    ///
    /// When it is more than 10000.
    pub fn set_mint_spread(&self, bps: u32) {
        assert!(
            u128::from(bps) <= BASIS_POINTS,
            "a spread of {bps} basis points"
        );
        self.state.borrow_mut().mint_spread_bps = bps;
    }

    /// Sets the spread of a burn of ACT in basis points, from the next settlement on.
    ///
    /// # Panics
    ///
    /// When it is more than 10000.
    pub fn set_settle_spread(&self, bps: u32) {
        assert!(
            u128::from(bps) <= BASIS_POINTS,
            "a spread of {bps} basis points"
        );
        self.state.borrow_mut().settle_spread_bps = bps;
    }

    /// Makes the oracle's feed of the price of `akt` healthy or not: the chain's `bme` refuses
    /// a swap at a price that is not healthy.
    pub fn set_price_healthy(&self, healthy: bool) {
        self.state.borrow_mut().price_healthy = healthy;
    }

    /// The coins of the account that asks for a swap are gone by the time its request runs in a
    /// block above `height`, as when another transaction of the same block took them: the request
    /// is refused as insufficient funds in that block, though a simulation, which runs at the last
    /// block, passes. `None` ends it.
    pub fn spend_before_blocks_above(&self, height: Option<u64>) {
        self.state.borrow_mut().spent_above = height;
    }

    /// Sets the least a mint of `uact` may be, in `uact`.
    pub fn set_min_mint(&self, uact: u128) {
        self.state.borrow_mut().min_mint = uact;
    }

    /// The height of the next epoch block, at the end of which the swaps settle.
    pub fn next_epoch(&self) -> u64 {
        self.state.borrow().next_epoch
    }

    /// How many requests wait for their settlement.
    pub fn pending(&self) -> usize {
        self.state.borrow().pending.len()
    }
}

/// `ValidateBasic` of the three messages, in the SDK's order: the owner and `to` are addresses and
/// one (`unauthorized` otherwise), the coin is valid and not zero.
fn validate_swap(owner: &str, to: &str, coin: Option<&Coin>) -> Result<(), NodeRefusal> {
    Address::parse(owner)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("invalid owner address: {reason}")))?;
    Address::parse(to)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("invalid to address: {reason}")))?;
    if owner != to {
        return Err(UNAUTHORIZED.wrap("owner and to addresses must match"));
    }

    let coin = coin.filter(|coin| coin_is_valid(coin)).ok_or_else(|| {
        SDK_INVALID_COINS.wrap(format!(
            "invalid coins: {:?}",
            coin.cloned().unwrap_or_default()
        ))
    })?;
    if coin.amount.parse::<u128>() == Ok(0) {
        return Err(INVALID_AMOUNT.wrap("amount must not be 0"));
    }

    Ok(())
}

/// `Coin.Validate`: a denomination of the SDK's pattern, an amount that is not negative.
fn coin_is_valid(coin: &Coin) -> bool {
    coin.amount.parse::<u128>().is_ok() && denom_is_valid(&coin.denom)
}

/// `sdk.ValidateDenom`: 3 to 128 characters, a letter first, then letters, digits and `/:._-`.
fn denom_is_valid(denom: &str) -> bool {
    let bytes = denom.as_bytes();

    (3..=128).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/:._-".contains(byte))
}

fn check_denom(denom: &str) -> Result<(), NodeRefusal> {
    if denom_is_valid(denom) {
        return Ok(());
    }

    Err(INVALID_DENOM.wrap(format!("invalid denom to mint: {denom:?}")))
}

/// `RequestBurnMint`: the route, the coins taken from the owner, the record queued.
fn request(
    state: &Rc<RefCell<State>>,
    bank: &Bank<'_>,
    owner: &str,
    to: &str,
    burn: Coin,
    mint_denom: &str,
) -> Result<LedgerRecordId, NodeRefusal> {
    let route = (burn.denom.as_str(), mint_denom);
    // The price of AKT comes from the oracle, whose feed must be healthy
    // (`GetAggregatedPrice`: `ErrPriceStalled`).
    if (burn.denom == DENOM || mint_denom == DENOM) && !state.borrow().price_healthy {
        return Err(ORACLE_PRICE_STALLED.wrap("the price of akt is stalled"));
    }
    if route != (DENOM, SETTLEMENT_DENOM) && route != (SETTLEMENT_DENOM, DENOM) {
        return Err(
            INVALID_DENOM.wrap(format!("invalid swap route {} -> {mint_denom}", burn.denom))
        );
    }

    // The coins another transaction of the block took first: gone by the time the request runs.
    if state
        .borrow()
        .spent_above
        .is_some_and(|above| bank.height() > above)
    {
        return Err(SDK_INSUFFICIENT_FUNDS.wrap("the coins were spent earlier in the block"));
    }
    let height = i64::try_from(bank.height()).unwrap_or(i64::MAX);
    let mut state = state.borrow_mut();
    // The number of a request counts from 1 in each block (`nextLedgerSeq`).
    let sequence = if state.last_request.0 == height {
        state.last_request.1 + 1
    } else {
        1
    };

    let amount = burn
        .amount
        .parse::<u128>()
        .expect("the message was checked");
    bank.take(
        &Address::parse(owner).expect("the message was checked"),
        &burn.denom,
        amount,
    )?;

    state.last_request = (height, sequence);
    let id = LedgerRecordId {
        denom: burn.denom.clone(),
        to_denom: mint_denom.to_owned(),
        source: owner.to_owned(),
        height,
        sequence,
    };
    state.pending.push(Pending {
        id: id.clone(),
        owner: owner.to_owned(),
        to: to.to_owned(),
        burn,
        mint_denom: mint_denom.to_owned(),
    });

    Ok(id)
}

/// The `EndBlocker`: at an epoch block every request of that block and of the blocks before it
/// settles, in the order the requests came.
fn settle(state: &Rc<RefCell<State>>, height: u64, bank: &Bank<'_>) {
    let (due, prices, params) = {
        let mut state = state.borrow_mut();
        if height < state.next_epoch {
            return;
        }
        state.next_epoch = height + state.epoch_blocks;
        let height = i64::try_from(height).unwrap_or(i64::MAX);
        let (due, waiting): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut state.pending)
            .into_iter()
            .partition(|pending| pending.id.height <= height);
        state.pending = waiting;

        (
            due,
            state.akt_price,
            (
                state.mint_spread_bps,
                state.settle_spread_bps,
                state.min_mint,
            ),
        )
    };
    let (mint_spread_bps, settle_spread_bps, min_mint) = params;

    let price_of = |denom: &str| if denom == DENOM { prices } else { ACT_PRICE };
    for pending in due {
        let amount = pending
            .burn
            .amount
            .parse::<u128>()
            .expect("the request was checked");
        // The exact result is `numerator / denominator`.
        let numerator = amount * price_of(&pending.burn.denom);
        let denominator = price_of(&pending.mint_denom);
        let minted = numerator / denominator;
        // `ErrEpsilon`, then `ErrMinimumMint`: the swap is cancelled and the coins go back.
        let too_small = pending.mint_denom == SETTLEMENT_DENOM && minted < min_mint;
        if minted == 0 || too_small {
            bank.pay(&pending.owner, &pending.burn.denom, amount);
            let reason = if minted == 0 {
                BmCancelReason::Epsilon
            } else {
                BmCancelReason::MinimumMint
            };
            state.borrow_mut().settled.push(Settled {
                pending,
                outcome: Err(reason),
            });
            continue;
        }

        let bps = if pending.burn.denom == DENOM {
            mint_spread_bps
        } else {
            settle_spread_bps
        };
        let spread = numerator * u128::from(bps) / (denominator * BASIS_POINTS);
        bank.pay(&pending.to, &pending.mint_denom, minted - spread);
        state.borrow_mut().settled.push(Settled {
            pending,
            outcome: Ok((minted - spread, spread)),
        });
    }
}

/// The ledger's entry of a request, by its status.
fn entries(state: &State) -> Vec<QueryLedgerRecordEntry> {
    let pending = state.pending.iter().map(|pending| QueryLedgerRecordEntry {
        id: Some(pending.id.clone()),
        status: LedgerRecordStatus::Pending as i32,
        record: Some(Record::PendingRecord(LedgerPendingRecord {
            owner: pending.owner.clone(),
            to: pending.to.clone(),
            coins_to_burn: Some(pending.burn.clone()),
            denom_to_mint: pending.mint_denom.clone(),
            attempts: 0,
        })),
    });
    let settled = state.settled.iter().map(|settled| {
        let pending = &settled.pending;
        match settled.outcome {
            Ok((minted, spread)) => QueryLedgerRecordEntry {
                id: Some(pending.id.clone()),
                status: LedgerRecordStatus::Executed as i32,
                record: Some(Record::ExecutedRecord(LedgerRecord {
                    burned_from: pending.owner.clone(),
                    minted_to: pending.to.clone(),
                    burned: Some(CoinPrice {
                        coin: Some(pending.burn.clone()),
                        price: String::new(),
                    }),
                    minted: Some(CoinPrice {
                        coin: Some(Coin {
                            denom: pending.mint_denom.clone(),
                            amount: minted.to_string(),
                        }),
                        price: String::new(),
                    }),
                    spread: Some(Coin {
                        denom: pending.mint_denom.clone(),
                        amount: spread.to_string(),
                    }),
                    ..Default::default()
                })),
            },
            Err(reason) => QueryLedgerRecordEntry {
                id: Some(pending.id.clone()),
                status: LedgerRecordStatus::Canceled as i32,
                record: Some(Record::CanceledRecord(LedgerCanceledRecord {
                    owner: pending.owner.clone(),
                    cancel_reason: reason as i32,
                    to: pending.to.clone(),
                    coins_to_burn: Some(pending.burn.clone()),
                    denom_to_mint: pending.mint_denom.clone(),
                })),
            },
        }
    });

    pending.chain(settled).collect()
}
