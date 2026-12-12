//! What a swap of AKT for ACT gives, as the chain's `bme` module computes it, and the least AKT
//! that gives an amount of ACT. The rule is `prepareToBM` of `aura-node` `x/bme/keeper`
//! (`keeper.go`) and the price is the oracle's `GetAggregatedPrice` (`x/oracle/keeper`):
//!
//! - the mint is `burn * price`, truncated, where the price is the TWAP of `akt` in dollars and
//!   the price of ACT is always 1 (a swap of `uakt` for `uact` has the same units on both sides);
//! - a mint that truncates to 0 (`ErrEpsilon`) or is below the module's `min_mint` of `uact`
//!   (`ErrMinimumMint`) is cancelled when the swap settles, and the coins go back;
//! - the spread is `mint_spread_bps` of the exact product, truncated, and the account that asked
//!   gets the mint less the spread (`userCoin := mint.Coin.Sub(spread)`).
//!
//! The minimum is checked on the mint, before the spread, so a swap that gives the account its
//! `min_mint` in ACT is one whose mint is `min_mint`. Every number is an integer of `u128`: the
//! price is the chain's decimal with 18 digits after the point, read as an integer of 10^-18.

/// The denomination of AKT.
pub const AKT: &str = "uakt";

/// The denomination of ACT.
pub const ACT: &str = "uact";

/// One, as the chain's decimals write it: 10^18.
const SCALE: u128 = 1_000_000_000_000_000_000;

const BASIS_POINTS: u128 = 10_000;

/// How far the price may fall between the plan the person saw and the swap before the plan's
/// burn no longer holds, in basis points: the price the ceiling of the burn is computed at is never
/// more than this below the current one: 1%, "próg 1% (decyzja właściciela H1, 2026-12-12)",
/// x-spec X-48. Half of it is the lowering of the price and half the step of the grid under it.
pub const PRICE_THRESHOLD_BPS: u32 = 100;

/// The first point of the grid, 10^-12 dollars, in units of 10^-18.
const GRID_START: u128 = 1_000_000;

/// The most burns tried above the lower bound, whatever the price: a cap against a window too wide
/// to search.
const MAX_WINDOW: u128 = 2_000_000;

/// The price of AKT in dollars, read from the chain's decimal text, as an integer of 10^-18:
/// digits, and a point and up to 18 digits more.
pub fn parse_price(text: &str) -> Result<u128, String> {
    let bad = || format!("{text:?} is no price: write digits and at most 18 digits after a point");
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(fraction) || fraction.len() > 18 {
        return Err(bad());
    }
    let whole: u128 = whole.parse().map_err(|_| bad())?;
    let fraction = format!("{fraction:0<18}")
        .parse::<u128>()
        .map_err(|_| bad())?;

    whole
        .checked_mul(SCALE)
        .and_then(|scaled| scaled.checked_add(fraction))
        .ok_or_else(bad)
}

/// What the module's price and parameters make of a burn.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    /// The price of one AKT in dollars, in units of 10^-18.
    pub price: u128,
    pub mint_spread_bps: u32,
    /// The least mint of `uact`, 0 when the module sets none.
    pub min_mint: u128,
}

/// What a burn of `uakt` gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mint {
    /// What the module mints, before the spread.
    pub minted: u128,
    /// What stays in the module.
    pub spread: u128,
}

impl Mint {
    /// What the account gets.
    pub fn received(self) -> u128 {
        self.minted - self.spread
    }
}

/// The swap that gives an amount of ACT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Burn {
    /// The `uakt` to burn.
    pub amount: u128,
    pub mint: Mint,
    /// Whether the amount is more than the ACT wanted needs, because the module cancels a mint
    /// below its minimum.
    pub raised_to_min_mint: bool,
}

impl Rule {
    /// What a burn of `burn` `uakt` gives, as the chain computes it; `None` for a burn too large
    /// for the integers of this function or a price of zero.
    pub fn mint_of(&self, burn: u128) -> Option<Mint> {
        if self.price == 0 {
            return None;
        }
        let exact = burn.checked_mul(self.price)?;
        let spread = exact.checked_mul(u128::from(self.mint_spread_bps))? / (SCALE * BASIS_POINTS);

        Some(Mint {
            minted: exact / SCALE,
            spread,
        })
    }

    /// The least `uakt` to burn so that the account gets at least `wanted` `uact` and the mint
    /// reaches the module's minimum.
    ///
    /// `received = floor(x) - floor(r * x)` with `x = burn * price` and `r` the spread, so
    /// `received < x * (1 - r) + 1`: no burn at or below `floor((wanted - 1) * SCALE * BP /
    /// (price * kept))` gives `wanted`, and the search starts one above it. The mint reaches the
    /// minimum from `ceil(min_mint * SCALE / price)`. The net steps by one about every
    /// `SCALE / (price * kept)` burns, `kept` being the share the spread leaves, so the window is
    /// three of those steps and a few more, which holds the least burn for every spread up to the
    /// chain's cap of 10% (and any other below 100%); the first burn in it that gives enough is
    /// the least.
    pub fn least_burn(&self, wanted: u128) -> Option<Burn> {
        let kept = BASIS_POINTS.checked_sub(u128::from(self.mint_spread_bps))?;
        if kept == 0 || self.price == 0 {
            return None;
        }
        let by_wanted = wanted
            .saturating_sub(1)
            .checked_mul(SCALE)?
            .checked_mul(BASIS_POINTS)?
            / self.price.checked_mul(kept)?
            + 1;
        let by_minimum = ceil_div(self.min_mint.checked_mul(SCALE)?, self.price);
        let start = by_wanted.max(by_minimum).max(1);
        let window = (3 * SCALE * BASIS_POINTS / self.price.checked_mul(kept)? + 3).min(MAX_WINDOW);

        (start..=start.checked_add(window)?).find_map(|amount| {
            let mint = self.mint_of(amount)?;
            let enough = mint.received() >= wanted && mint.minted >= self.min_mint.max(1);

            enough.then_some(Burn {
                amount,
                mint,
                raised_to_min_mint: by_minimum > by_wanted,
            })
        })
    }

    /// The rule at the price a plan binds: the price lowered by half of `threshold_bps` and brought
    /// down to a grid of steps of the other half, so that it is never more than `threshold_bps`
    /// below the price, so that the ceiling of the burn it gives is the same while the price stays
    /// within a cell of the grid and is never lower than the burn at the price itself.
    pub fn bound(&self, threshold_bps: u32) -> Option<Self> {
        let half = u128::from(threshold_bps / 2);
        let lowered = self.price.checked_mul(BASIS_POINTS.checked_sub(half)?)? / BASIS_POINTS;
        let mut point = GRID_START;
        if lowered < point {
            return None;
        }
        while let Some(next) = point
            .checked_mul(BASIS_POINTS + half_grid(threshold_bps))
            .map(|scaled| scaled / BASIS_POINTS)
        {
            if next > lowered || next == point {
                break;
            }
            point = next;
        }

        Some(Self {
            price: point,
            ..*self
        })
    }

    /// The price as the chain writes it, with 18 digits after the point.
    pub fn price_text(&self) -> String {
        format!("{}.{:018}", self.price / SCALE, self.price % SCALE)
    }
}

fn half_grid(threshold_bps: u32) -> u128 {
    u128::from(threshold_bps / 2)
}

fn ceil_div(numerator: u128, denominator: u128) -> u128 {
    numerator.div_ceil(denominator)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(price: &str, bps: u32, min_mint: u128) -> Rule {
        Rule {
            price: parse_price(price).unwrap(),
            mint_spread_bps: bps,
            min_mint,
        }
    }

    /// The least burn by trying every one from a little below the first that could give `wanted`
    /// (the received amount is under `x * (1 - r) + 1` for the product `x`, so a burn two steps of
    /// the price under `wanted * SCALE * BP / (price * kept)` gives less), as the chain would give
    /// it.
    fn slowly(rule: &Rule, wanted: u128) -> u128 {
        let kept = BASIS_POINTS - u128::from(rule.mint_spread_bps);
        let near = wanted * SCALE * BASIS_POINTS / (rule.price * kept);
        let first = near.saturating_sub(2 * SCALE / rule.price + 2).max(1);
        (first..)
            .find(|burn| {
                let mint = rule.mint_of(*burn).unwrap();

                mint.received() >= wanted && mint.minted >= rule.min_mint.max(1)
            })
            .unwrap()
    }

    #[test]
    fn a_price_is_the_chains_decimal_and_nothing_else() {
        assert_eq!(parse_price("1").unwrap(), SCALE);
        assert_eq!(parse_price("1.5").unwrap(), SCALE + SCALE / 2);
        assert_eq!(parse_price("0.000000000000000001").unwrap(), 1);
        assert_eq!(
            parse_price("1.234567000000000000").unwrap(),
            1_234_567_000_000_000_000
        );
        for bad in [
            "",
            ".5",
            "-1",
            "1.",
            "1.0000000000000000001",
            "1,5",
            "a",
            "1e3",
        ] {
            // `1.` has no digits after the point, which the chain never writes; the rest are no
            // decimals at all.
            if bad == "1." {
                assert!(parse_price(bad).is_ok());
                continue;
            }
            assert!(parse_price(bad).is_err(), "{bad:?}");
        }
        assert!(
            parse_price("340282366920938463464").is_err(),
            "it overflows"
        );
    }

    #[test]
    fn a_mint_is_the_truncated_product_less_the_truncated_spread() {
        let rule = rule("1.234567", 25, 0);
        let mint = rule.mint_of(10_000_000).unwrap();

        assert_eq!(mint.minted, 12_345_670);
        assert_eq!(mint.spread, 30_864);
        assert_eq!(mint.received(), 12_314_806);
        assert!(super::Rule { price: 0, ..rule }.mint_of(1).is_none());
    }

    #[test]
    fn the_least_burn_is_the_least_at_every_price_the_search_covers() {
        for price in [
            "1", "1.234567", "0.5", "0.1", "0.3", "0.001", "0.0005", "2.000001", "57.3",
        ] {
            for bps in [0, 25, 33, 500, 1000] {
                for wanted in [1, 2, 3, 999, 1_000_000, 20_000_000] {
                    let rule = rule(price, bps, 0);
                    let burn = rule.least_burn(wanted).unwrap();

                    assert_eq!(burn.amount, slowly(&rule, wanted), "{price} {bps} {wanted}");
                    assert!(burn.mint.received() >= wanted);
                }
            }
        }
    }

    #[test]
    fn a_shortfall_below_the_minimum_is_raised_to_the_burn_that_mints_it() {
        let rule = rule("1", 25, 10_000_000);
        let burn = rule.least_burn(3_000_000).unwrap();

        assert!(burn.raised_to_min_mint);
        assert_eq!(burn.amount, 10_000_000);
        assert_eq!(burn.mint.received(), 9_975_000);
        assert!(
            !super::Rule {
                min_mint: 0,
                ..rule
            }
            .least_burn(3_000_000)
            .unwrap()
            .raised_to_min_mint
        );
    }

    #[test]
    fn a_swap_nobody_can_size_gives_none() {
        let rule = rule("1", 10_000, 0);
        assert!(rule.least_burn(1).is_none(), "a spread of everything");
        assert!(super::Rule { price: 0, ..rule }.least_burn(1).is_none());
    }

    #[test]
    fn the_bound_price_is_never_more_than_the_threshold_below_the_price() {
        let mut worst = 0u128;
        for exponent in 0..9u32 {
            for step in 0..400u128 {
                let price = 2_000_000 * 10u128.pow(exponent)
                    + step * 2_000_000 * 10u128.pow(exponent) / 397;
                let bound = Rule {
                    price,
                    mint_spread_bps: 0,
                    min_mint: 0,
                }
                .bound(PRICE_THRESHOLD_BPS)
                .unwrap()
                .price;
                assert!(bound <= price);
                // price - bound <= price * 1%
                assert!(
                    (price - bound) * BASIS_POINTS <= price * u128::from(PRICE_THRESHOLD_BPS),
                    "{price} {bound}"
                );
                worst = worst.max((price - bound) * 1_000_000 / price);
            }
        }
        assert!(worst > 9_000, "the sweep reaches the cell's edge: {worst}");
    }

    #[test]
    fn the_bound_price_is_a_grid_point_under_the_lowered_price_and_steady_within_a_cell() {
        let at = |price: &str| rule(price, 25, 0).bound(PRICE_THRESHOLD_BPS).unwrap().price;

        assert!(at("1") <= parse_price("0.995").unwrap());
        assert!(at("1") * 100 >= parse_price("0.99").unwrap() * 100);
        assert_eq!(at("1.000"), at("1.00001"), "inside one cell");
        assert!(at("1.5") > at("1"));
        // Lower prices give a higher ceiling of burn, never a lower one than the price's own.
        let exact = rule("1.234567", 25, 0);
        let bound = exact.bound(PRICE_THRESHOLD_BPS).unwrap();
        assert!(
            bound.least_burn(20_000_000).unwrap().amount
                >= exact.least_burn(20_000_000).unwrap().amount
        );
        assert!(
            rule("0.000000000001", 25, 0)
                .bound(PRICE_THRESHOLD_BPS)
                .is_none()
        );
    }
}
