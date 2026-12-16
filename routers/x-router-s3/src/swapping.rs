//! The swap of AKT for ACT that `mb` and `bucket fund` make before they pay what the hosting
//! account lacks in ACT: what the plan shows of it (the shortfall, the ceiling of the burn at a
//! price at most 1% below the oracle's, the swaps an earlier call left pending), how it is sized
//! as the module `bme` computes a mint, and how the command sends it and waits for it (x-spec
//! X-48, decision B of `lead`, the owner's decision H1). Its gas is the bound of the step,
//! [`MINT_ACT_GAS`], and it signs the gas of its simulation times the adjustment, not more (G2).

use aura_chain_sdk::aura::bme::v1::{MsgMintAct, MsgMintActResponse};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, Coin, DecimalString, Failure, KeyLabel, Transaction};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::bme::{PendingSwap, Settlement, params as bme_params, pending_swaps};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::oracle::akt_twap;
use x_ports::chain::{ChainError, ChainRead, TxMessage};

use crate::bucket::coin_of;
use crate::gas::MINT_ACT_GAS;
use crate::hosting::Hosting;
use crate::made::{shown, unknown_with_its_hash};
use crate::ports::S3Ports;
use crate::routes::_command::mb::decode;
use crate::steps::{Unsigned, estimate_to_sign};
use crate::swap::{ACT, AKT, Burn, PRICE_THRESHOLD_BPS, Rule, parse_price};

/// What the hosting account pays in ACT, what it holds, and the swap of AKT that makes up the
/// shortfall (ID-71, XS-59). The fees of the transactions are the acting key's and are no part of
/// it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Funding)]
pub struct Funding {
    /// What the steps take from the hosting account in ACT: the deposit of each replica's
    /// deployment and the ceiling of each replica's reserve, the price of its group times
    /// `grace_reserve_blocks` (XS-15), less what the close of a paused deployment returns, plus
    /// the top-ups of the escrows a repeat holds. The bucket's deposit is in AKT (C-3) and is no
    /// part of it.
    pub act_needed: DecimalString,
    /// What the hosting account can spend in ACT now.
    pub act_held: DecimalString,
    /// The ACT that swaps already sent and not settled yet will deliver, at the oracle's price of
    /// the moment: counted as held, so that the plan never swaps again for ACT a swap that waits
    /// will give. 0 without such a swap.
    pub act_incoming: DecimalString,
    /// The swaps of AKT for ACT of the hosting account that wait for the module's epoch block, as
    /// an earlier call left them, which the command waits for first; empty when the account holds
    /// the ACT it needs, since none is waited for then.
    pub pending_swaps: Vec<PendingSwapPlan>,
    /// What it lacks, after what it holds and what is incoming: the amount the plan binds.
    pub act_shortfall: DecimalString,
    /// The swap that closes the shortfall; `null` when the account holds enough ACT.
    pub swap: Option<SwapPlan>,
}

/// A swap that waits for its epoch block.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbPendingSwap)]
pub struct PendingSwapPlan {
    /// The AKT it burns.
    pub burn: Coin,
    /// The ACT it gives the hosting account at the oracle's price of the moment, the module's
    /// spread taken; 0 for one the module would cancel, a mint below its minimum.
    pub act_incoming: DecimalString,
}

/// The swap of AKT for ACT as the plan binds it (decision H1 of the owner): the shortfall and the
/// most AKT the swap may burn, which is the burn at a price lowered by the threshold. The exact
/// price and the exact burn are not here, since they move with the oracle: the command computes
/// the burn at the price of its moment and refuses `swap_price_moved` when it would exceed the
/// ceiling.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbSwapPlan)]
pub struct SwapPlan {
    /// The most AKT the swap burns.
    pub burn_ceiling: Coin,
    /// The price of one AKT in dollars the ceiling is computed at: the oracle's price lowered by
    /// half of `price_threshold_bps` and brought down to a grid whose step is the other half, so
    /// that it is at most `price_threshold_bps` below the oracle's price and moves only when the
    /// oracle's price crosses a point of the grid.
    pub price_bound: String,
    /// How far the price may fall before the ceiling no longer holds: 1% (owner's decision H1).
    pub price_threshold_bps: u32,
    /// The module's spread of a mint, in basis points.
    pub mint_spread_bps: u32,
    /// The least ACT the module mints; a smaller mint is cancelled.
    pub min_mint: DecimalString,
    /// Whether the shortfall is below the module's minimum, so that the swap is the one that
    /// mints the minimum and ACT is left over.
    pub raised_to_min_mint: bool,
}

impl SwapPlan {
    /// The swap as the plan binds it, from the quote.
    pub(crate) fn of(quote: &Quote) -> Result<Self, Failure> {
        Ok(Self {
            burn_ceiling: coin_of(Some(akt_coin(quote.ceiling.amount)))?,
            price_bound: quote.bound.price_text(),
            price_threshold_bps: PRICE_THRESHOLD_BPS,
            mint_spread_bps: quote.rule.mint_spread_bps,
            min_mint: decimal_of(quote.rule.min_mint)?,
            raised_to_min_mint: quote.ceiling.raised_to_min_mint,
        })
    }
}

/// What the hosting account holds of the ACT the steps take, the swaps an earlier call left
/// pending, and what is still lacking.
pub(crate) struct Covered {
    pub act_held: u128,
    /// The swaps of the ledger that wait for their epoch block, which the command waits for first;
    /// read only when the account does not hold what the steps take.
    pub pending: Vec<PendingSwap>,
    /// The AKT each burns and the ACT it gives at the oracle's price of the moment.
    pub incoming: Vec<(ChainCoin, u128)>,
    pub act_incoming: u128,
    /// What it lacks after what it holds and what is incoming.
    pub shortfall: u128,
}

impl Covered {
    pub fn pending_plans(&self) -> Result<Vec<PendingSwapPlan>, Failure> {
        self.incoming
            .iter()
            .map(|(burn, act)| {
                Ok(PendingSwapPlan {
                    burn: coin_of(Some(burn.clone()))?,
                    act_incoming: decimal_of(*act)?,
                })
            })
            .collect()
    }
}

/// What the account `hosting` lacks of `act_needed`: the swaps an earlier call sent and the module
/// has not settled are counted as held, so that no swap burns AKT twice for the same ACT.
///
/// The balance that is counted is read after the ledger. A swap that settles between the two reads
/// is then in both, counted twice, which makes the plan swap too little and never too much; read
/// the other way round it would be in neither, and a command sent without a digest would burn AKT
/// again for ACT that is on its way. The ledger is read only when the first read of the balance
/// says the account lacks ACT.
///
/// What a swap that waits gives is counted at the oracle's price of the moment, as a mint is
/// computed now, and not at the price bound the plan gives a swap of its own: the gap between the
/// two, up to 1%, would leave a shortfall that binds a swap the command almost never sends, a swap
/// raised to the module's minimum among them, and refuse a key that may not swap and an account
/// that holds only the AKT the first plan asked. The cost is that the digest follows the oracle's
/// price while a swap waits, until its epoch block; a `plan_changed` then is true, for the ACT
/// that is incoming did change.
pub(crate) async fn cover(
    chain: &ChainRead,
    hosting: &Address,
    act_needed: u128,
) -> Result<Covered, Failed> {
    let mut act_held = spendable_balance(chain, hosting, ACT).await?;
    let mut pending: Vec<PendingSwap> = Vec::new();
    if act_needed > act_held {
        pending = pending_swaps(chain, hosting, AKT, ACT)
            .await
            .map_err(Failure::from)?
            .into_iter()
            .filter(|swap| swap.record.to == hosting.as_str())
            .collect();
        act_held = spendable_balance(chain, hosting, ACT).await?;
        // A swap that settled in between gave the account what the steps take: none is waited for.
        if act_needed <= act_held {
            pending.clear();
        }
    }
    let mut incoming = Vec::new();
    if !pending.is_empty() {
        let (rule, _) = rule_of_the_moment(chain).await?;
        for swap in &pending {
            incoming.push(act_of_a_pending_swap(&rule, swap)?);
        }
    }
    let act_incoming: u128 = incoming.iter().map(|(_, act)| *act).sum();

    Ok(Covered {
        act_held,
        shortfall: act_needed.saturating_sub(act_held.saturating_add(act_incoming)),
        pending,
        incoming,
        act_incoming,
    })
}

/// What the oracle and the module `bme` say of a swap now: the burn at the price of this moment,
/// and the ceiling the plan binds.
pub(crate) struct Quote {
    /// The least burn at the current price.
    pub burn: Burn,
    /// The burn at the bound price: the most the plan allows.
    pub ceiling: Burn,
    pub rule: Rule,
    pub bound: Rule,
}

/// The swap that gives the hosting account the `shortfall` of ACT it lacks, as the chain's `bme`
/// computes a mint: the module's spread and minimum and the oracle's price of AKT are read from
/// the chain, the burn is the least that leaves the account at least the shortfall after the
/// spread with a mint that reaches the minimum, and the ceiling is the same at the price lowered
/// by [`PRICE_THRESHOLD_BPS`].
pub(crate) async fn quote(chain: &ChainRead, shortfall: u128) -> Result<Quote, Failed> {
    let unavailable = |reason: String| Failed::Unavailable { reason };
    let (rule, twap) = rule_of_the_moment(chain).await?;
    let sized = |rule: &Rule| {
        rule.least_burn(shortfall).ok_or_else(|| {
            unavailable(format!(
                "no swap of AKT gives {shortfall} {ACT} at the price {twap} and the spread of {} \
                 basis points",
                rule.mint_spread_bps
            ))
        })
    };
    let bound = rule.bound(PRICE_THRESHOLD_BPS).ok_or_else(|| {
        unavailable(format!(
            "the price {twap} of AKT is too low to bind a swap to"
        ))
    })?;

    Ok(Quote {
        burn: sized(&rule)?,
        ceiling: sized(&bound)?,
        rule,
        bound,
    })
}

/// What the module's parameters and the oracle's price of AKT make of a burn now, and the price as
/// the oracle writes it.
pub(crate) async fn rule_of_the_moment(chain: &ChainRead) -> Result<(Rule, String), Failed> {
    let unavailable = |reason: String| Failed::Unavailable { reason };
    let bme = bme_params(chain).await.map_err(Failure::from)?;
    let (twap, healthy) = akt_twap(chain).await.map_err(Failure::from)?;
    if !healthy {
        return Err(unavailable(format!(
            "the oracle's feed of the price of AKT is not healthy (TWAP {twap}), and the module \
             refuses a swap at such a price"
        )));
    }
    let price = parse_price(&twap).map_err(unavailable)?;
    let min_mint = match bme.min_mint.iter().find(|coin| coin.denom == ACT) {
        Some(coin) => coin.amount.parse::<u128>().map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the minimum mint {:?} of {ACT}, which is no amount",
                coin.amount
            ))
        })?,
        None => 0,
    };

    Ok((
        Rule {
            price,
            mint_spread_bps: bme.mint_spread_bps,
            min_mint,
        },
        twap,
    ))
}

/// The AKT a swap of the ledger that waits burns and the ACT it gives at the price of `rule`:
/// the mint less the spread, or nothing for a mint below the module's minimum, which the module
/// cancels.
pub(crate) fn act_of_a_pending_swap(
    rule: &Rule,
    swap: &PendingSwap,
) -> Result<(ChainCoin, u128), Failure> {
    let burn = swap.record.coins_to_burn.clone().ok_or_else(|| {
        NODE_ANSWER_UNREADABLE.failure("a pending swap of the ledger burns no coin")
    })?;
    let amount = burn.amount.parse::<u128>().map_err(|_| {
        NODE_ANSWER_UNREADABLE.failure(format!(
            "a pending swap of the ledger burns {:?}, which is no amount",
            burn.amount
        ))
    })?;
    let act = match rule.mint_of(amount) {
        Some(mint) if mint.minted >= rule.min_mint.max(1) => mint.received(),
        _ => 0,
    };

    Ok((burn, act))
}

pub(crate) fn decimal_of(amount: u128) -> Result<DecimalString, Failure> {
    u64::try_from(amount)
        .map(DecimalString::from)
        .map_err(|_| NODE_ANSWER_UNREADABLE.failure(format!("{amount} is too large to show")))
}

pub(crate) fn akt_coin(amount: u128) -> ChainCoin {
    ChainCoin {
        denom: AKT.to_owned(),
        amount: amount.to_string(),
    }
}

/// What the swap of AKT for ACT came to.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3MbSwapDone)]
pub struct SwapDone {
    /// What was burned, e.g. `20050125 uakt`: the least that gave the shortfall at the price of
    /// the moment.
    pub amount: Coin,
    pub transaction: Transaction,
}

/// Why a swap did not go through.
#[derive(Debug)]
pub(crate) enum Failed {
    /// The burn at the price of this moment is over the ceiling the plan bound.
    PriceMoved { burn: u128, ceiling: u128 },
    /// The module cancelled the swap, and the coins are back.
    Cancelled { amount: String, reason: String },
    /// The swap settled and the account holds less than the steps take.
    FellShort { held: u128, needed: u128 },
    /// The simulation of the swap used more gas than its bound ([`MINT_ACT_GAS`]): nothing was
    /// signed.
    GasOverExpected { gas: u64, expected: u64 },
    /// The oracle's price of AKT cannot be used, so the swap cannot be sized.
    Unavailable { reason: String },
    /// Any other failure of the swap or of a read.
    Other(Failure),
}

impl From<Failure> for Failed {
    fn from(failure: Failure) -> Self {
        Self::Other(failure)
    }
}

impl From<ChainError> for Failed {
    fn from(error: ChainError) -> Self {
        Self::Other(Failure::from(error))
    }
}

/// A swap that did not go through: why, whether it had been broadcast, and the swap itself when
/// the chain settled it.
#[derive(Debug)]
pub(crate) struct Stop {
    pub failed: Failed,
    /// The transaction was sent to the node: what the chain holds of it is not nothing, so a
    /// command that has made something already answers, and does not fail (D1).
    pub after_broadcast: bool,
    pub settled: Option<Box<SwapDone>>,
    /// The swap settled and is on the chain, but its answer cannot be shown (a number over 2^53):
    /// the failure names its transaction, which `settled` cannot.
    pub unshown: Option<Box<Failure>>,
}

impl<E: Into<Failed>> From<E> for Stop {
    fn from(error: E) -> Self {
        Self {
            failed: error.into(),
            after_broadcast: false,
            settled: None,
            unshown: None,
        }
    }
}

/// `failure` of a step after the swap was taken by a block, with the transaction named: the swap
/// is on the chain whatever the step then found.
fn landed(hash: &str, failure: Failure) -> Failure {
    Failure {
        message: format!("{} (the swap is the transaction {hash})", failure.message),
        ..failure
    }
}

impl Stop {
    /// A failure after the swap was broadcast.
    pub fn after(error: impl Into<Failed>) -> Self {
        Self {
            after_broadcast: true,
            ..Self::from(error)
        }
    }
}

/// Waits until the module settles each of the swaps an earlier call left `pending`, as the swap of
/// this call is waited for: one it cancels is `Failed::Cancelled`, and when it settled and the
/// account holds less than the steps take and no swap of this call follows to make it up,
/// `Failed::FellShort`. Every stop is after a broadcast, since the swap was sent before.
pub(crate) async fn wait_for_pending_swaps(
    reading: &ChainRead,
    funding: &Funding,
    hosting: &Hosting,
    pending: &[PendingSwap],
    swap_follows: bool,
) -> Result<(), Stop> {
    for swap in pending {
        match reading
            .wait_for_settlement(&swap.id)
            .await
            .map_err(Stop::after)?
        {
            Settlement::Executed => {}
            Settlement::Canceled(reason) => {
                let burned = coin_of(swap.record.coins_to_burn.clone()).map_err(Stop::after)?;

                return Err(Stop::after(Failed::Cancelled {
                    amount: format!("{} {}", burned.amount, burned.denom),
                    reason: reason.describe(),
                }));
            }
            Settlement::Pending => {
                return Err(Stop::after(
                    NODE_ANSWER_UNREADABLE
                        .failure("the wait for a swap ended on a swap that is pending"),
                ));
            }
        }
    }
    if swap_follows {
        return Ok(());
    }

    check_funds_after(reading, funding, hosting).await
}

/// What arrived against what the steps take: a price that fell before the epoch block gave less
/// than the plan counted.
async fn check_funds_after(
    reading: &ChainRead,
    funding: &Funding,
    hosting: &Hosting,
) -> Result<(), Stop> {
    let needed = funding
        .act_needed
        .as_str()
        .parse::<u128>()
        .map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the ACT needed {:?} is no amount",
                funding.act_needed.as_str()
            ))
        })
        .map_err(Stop::after)?;
    let account = Address::parse(&hosting.account)
        .map_err(|problem| {
            NODE_ANSWER_UNREADABLE.failure(format!("the hosting account: {problem}"))
        })
        .map_err(Stop::after)?;
    let held = spendable_balance(reading, &account, ACT)
        .await
        .map_err(Stop::after)?;
    if held < needed {
        return Err(Stop::after(Failed::FellShort { held, needed }));
    }

    Ok(())
}

/// What the swap needs.
pub(crate) struct Swapping<'a> {
    pub ports: &'a S3Ports,
    pub reading: &'a ChainRead,
    pub funding: &'a Funding,
    pub hosting: &'a Hosting,
    pub signers: &'a [KeyLabel],
    /// The plan's message, whose burn the command replaces with the burn of its moment.
    pub swap: MsgMintAct,
    pub ceiling: &'a Coin,
    /// Whether swaps an earlier call left were waited for first: the account then holds what they
    /// gave, so the swap is sized by what it lacks of what the steps take now, and not sent when
    /// it lacks nothing.
    pub after_pending: bool,
}

impl Swapping<'_> {
    /// The swap of AKT for ACT: the burn at the price of this moment, which the plan allows up to
    /// its ceiling, sent directly by the organization's active key (BU-30) with the gas of its
    /// simulation times the adjustment, at most [`MINT_ACT_GAS`] (G2), and waited for until the
    /// module settles it, at an epoch block. After swaps that waited it is sized by what the
    /// account lacks of the ACT the steps take once they settled, and `None` when it lacks
    /// nothing: they gave all of it.
    pub async fn run(&self) -> Result<Option<SwapDone>, Stop> {
        let Self {
            ports,
            reading,
            funding,
            hosting,
            signers,
            swap,
            ceiling,
            after_pending,
        } = self;
        let mut shortfall = funding
            .act_shortfall
            .as_str()
            .parse::<u128>()
            .map_err(|_| {
                NODE_ANSWER_UNREADABLE.failure(format!(
                    "the shortfall {:?} is no amount",
                    funding.act_shortfall.as_str()
                ))
            })?;
        if *after_pending {
            let needed = funding.act_needed.as_str().parse::<u128>().map_err(|_| {
                NODE_ANSWER_UNREADABLE.failure(format!(
                    "the ACT needed {:?} is no amount",
                    funding.act_needed.as_str()
                ))
            })?;
            let account = Address::parse(&hosting.account).map_err(|problem| {
                NODE_ANSWER_UNREADABLE.failure(format!("the hosting account: {problem}"))
            })?;
            let held = spendable_balance(reading, &account, ACT).await?;
            shortfall = needed.saturating_sub(held);
            if shortfall == 0 {
                return Ok(None);
            }
        }
        let ceiling = ceiling.amount.as_str().parse::<u128>().map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the ceiling {:?} is no amount",
                ceiling.amount.as_str()
            ))
        })?;
        let now = quote(reading, shortfall).await?;
        if now.burn.amount > ceiling {
            return Err(Failed::PriceMoved {
                burn: now.burn.amount,
                ceiling,
            }
            .into());
        }
        let mint = MsgMintAct {
            coins_to_burn: Some(akt_coin(now.burn.amount)),
            ..swap.clone()
        };
        let amount = coin_of(mint.coins_to_burn.clone())?;
        // A swap goes directly, never through a grant (BU-30); the plan refused anyone else.
        let swap_message = hosting.direct(&[TxMessage::of(&mint)]);
        let to_sign = match estimate_to_sign(reading, signers, MINT_ACT_GAS, &swap_message).await {
            Ok(estimate) => estimate,
            Err(Unsigned::Refused(error)) => return Err(Failed::from(error).into()),
            Err(Unsigned::OverExpected { gas, expected }) => {
                return Err(Failed::GasOverExpected { gas, expected }.into());
            }
        };
        let submitted = ports
            .chain
            .submit(signers, vec![swap_message], &to_sign)
            .await
            .map_err(|error| Stop {
                // A swap a block refused with the fee taken is on the chain too: the fee and the
                // step of the key's sequence stay. An outcome that is unknown may be on it.
                after_broadcast: matches!(
                    error,
                    ChainError::OutcomeUnknown { .. }
                        | ChainError::RefusedInBlock {
                            fee_taken: true,
                            ..
                        }
                ),
                failed: Failed::Other(unknown_with_its_hash(error)),
                settled: None,
                unshown: None,
            })?;
        let hash = submitted.hash.as_str();
        let results = hosting
            .results(&submitted, 0)
            .map_err(|failure| Stop::after(landed(hash, failure)))?;
        let minted: MsgMintActResponse =
            decode(&results, 0).map_err(|failure| Stop::after(landed(hash, failure)))?;
        let id = minted.id.ok_or_else(|| {
            Stop::after(landed(
                hash,
                NODE_ANSWER_UNREADABLE.failure("the chain answered a swap without its identifier"),
            ))
        })?;

        match reading
            .wait_for_settlement(&id)
            .await
            .map_err(|error| Stop::after(landed(hash, error)))?
        {
            Settlement::Executed => {}
            Settlement::Canceled(reason) => {
                return Err(Stop::after(Failed::Cancelled {
                    amount: format!("{} {}", amount.amount, amount.denom),
                    reason: format!("{} (the swap is the transaction {hash})", reason.describe()),
                }));
            }
            Settlement::Pending => {
                return Err(Stop::after(landed(
                    hash,
                    NODE_ANSWER_UNREADABLE
                        .failure("the wait for a swap ended on a swap that is pending"),
                )));
            }
        }
        let done = |transaction| SwapDone {
            amount: amount.clone(),
            transaction,
        };
        if let Err(stop) = check_funds_after(reading, funding, hosting).await {
            let (settled, unshown) = match shown(&submitted, "the swap") {
                Ok(transaction) => (Some(Box::new(done(transaction))), None),
                Err(unreadable) => (None, Some(Box::new(unreadable))),
            };

            return Err(Stop {
                settled,
                unshown,
                ..stop
            });
        }

        Ok(Some(done(
            shown(&submitted, "the swap").map_err(Stop::after)?,
        )))
    }
}
