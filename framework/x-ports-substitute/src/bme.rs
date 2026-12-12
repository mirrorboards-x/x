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
//! A request in progress with the hosting account as its source holds the account's identity
//! (ID-35): `MsgDeleteIdentity` refuses it with `ErrIdentityHoldsObjects`, whatever the account's
//! balance, until the swap settles. The transfer guard of ID-71 for it is not modelled, since the
//! node refuses the `IDENTITY` takeover.
//!
//! Not modelled: the oracle and its health, the collateral ratio and the circuit breaker, the
//! two epochs (burn and mint) the module keeps, which here are one, the `max_endblocker_records`
//! and `max_pending_attempts` limits and the retries of a swap that failed to settle, the
//! supply check of a burn of `uact`, the ledger, its queries and the cancelled records it keeps,
//! the events, and the send restriction of `uact` (a payout from a module account always passes
//! it). The prices are what a test sets, in millionths of a dollar: `uact` is always 1 dollar.

use std::cell::RefCell;
use std::rc::Rc;

use aura_chain_sdk::aura::bme::v1::{
    LedgerRecordId, MsgBurnAct, MsgBurnActResponse, MsgBurnMint, MsgBurnMintResponse, MsgMintAct,
    MsgMintActResponse,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use x_core::Address;
use x_ports::chain::identity::hosting_account;

use crate::aura::{DENOM, SETTLEMENT_DENOM, SubstituteAura, module_error};
use crate::chain_node::{
    Bank, GrpcCode, NodeError, NodeRefusal, RestoreState, SDK_INVALID_ADDRESS, SDK_INVALID_COINS,
    SubstituteNode,
};
use crate::hosting::mount_message;

const BME: &str = "bme";

pub const UNAUTHORIZED: NodeError = module_error(BME, 3, "unauthorized", GrpcCode::Unauthenticated);
pub const INVALID_AMOUNT: NodeError =
    module_error(BME, 8, "invalid amount", GrpcCode::InvalidArgument);
pub const INVALID_DENOM: NodeError =
    module_error(BME, 9, "invalid denomination", GrpcCode::InvalidArgument);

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
    /// The blocks between two epochs.
    epoch_blocks: u64,
    /// The height of the next epoch block: the first is `epoch_blocks` after the height the
    /// module was mounted at, as `InitGenesis` sets both epochs.
    next_epoch: u64,
    pending: Vec<Pending>,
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
                epoch_blocks: 10,
                next_epoch: node.height() + 10,
                pending: Vec::new(),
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
    if route != (DENOM, SETTLEMENT_DENOM) && route != (SETTLEMENT_DENOM, DENOM) {
        return Err(
            INVALID_DENOM.wrap(format!("invalid swap route {} -> {mint_denom}", burn.denom))
        );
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
            continue;
        }

        let bps = if pending.burn.denom == DENOM {
            mint_spread_bps
        } else {
            settle_spread_bps
        };
        let spread = numerator * u128::from(bps) / (denominator * BASIS_POINTS);
        bank.pay(&pending.to, &pending.mint_denom, minted - spread);
    }
}
