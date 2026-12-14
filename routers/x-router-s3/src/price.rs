//! `--max-price`: what a replica's group may cost per block, in `uact`, which no bid may exceed
//! (XS-12). It is written as the chain writes a `DecCoin`, a decimal of up to 18 places and the
//! denomination, `10uact` or `0.5uact`, above 0: the chain takes no bid of zero price
//! (`ErrBidZeroPrice`), so a group at no price would take none. It is the one
//! place the flag is read, so that the price of a group can change in one place when the owner
//! decides how it is chosen.

use crate::swap::ACT;

/// The places of a decimal of the chain.
const PLACES: usize = 18;
/// The atoms of one `uact`: a `DecCoin` of the protobuf holds its amount times this.
const ATOMS: u128 = 1_000_000_000_000_000_000;
/// The most a unit may cost per block, in `uact`: the chain refuses a group above it
/// (`maxUnitPrice` of the SDK's validation of a deployment).
pub const MOST_PER_BLOCK: u128 = 10_000_000;

/// The price of a replica's group per block, in `uact`, as atoms (the amount times 10^18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxPrice {
    atoms: u128,
}

impl MaxPrice {
    /// Reads `<decimal>uact`: digits, at most 18 places after a point with digits, no sign,
    /// exponent or space, above zero and at most [`MOST_PER_BLOCK`].
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = |why: &str| {
            format!(
                "{text:?} is no price: write a decimal and `{ACT}`, e.g. `10{ACT}` or `0.5{ACT}`, \
                 {why}"
            )
        };
        let amount = text
            .strip_suffix(ACT)
            .ok_or_else(|| wrong("in the denomination the chain prices a group in"))?;
        let (whole, fraction) = amount.split_once('.').unwrap_or((amount, ""));
        let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        if whole.is_empty()
            || !digits(whole)
            || !digits(fraction)
            || (amount.contains('.') && fraction.is_empty())
        {
            return Err(wrong("with digits only"));
        }
        if fraction.len() > PLACES {
            return Err(wrong("with at most 18 places after the point"));
        }
        let most = || {
            wrong(&format!(
                "of at most {MOST_PER_BLOCK}, the most a unit costs a block"
            ))
        };
        let whole: u128 = whole.parse().map_err(|_| most())?;
        let fraction: u128 = format!("{fraction:0<PLACES$}")
            .parse()
            .map_err(|_| most())?;
        let atoms = whole
            .checked_mul(ATOMS)
            .and_then(|atoms| atoms.checked_add(fraction))
            .filter(|atoms| *atoms <= MOST_PER_BLOCK * ATOMS)
            .ok_or_else(most)?;

        if atoms == 0 {
            return Err(wrong(
                "above zero: the chain takes no bid of zero price, so a group at zero would get none",
            ));
        }

        Ok(Self { atoms })
    }

    /// The amount of a `DecCoin` of the protobuf: the price times 10^18.
    pub fn atoms(self) -> u128 {
        self.atoms
    }

    /// The price as the chain writes a `DecCoin`: no zero at the end of the places.
    pub fn text(self) -> String {
        let (whole, fraction) = (self.atoms / ATOMS, self.atoms % ATOMS);
        if fraction == 0 {
            return format!("{whole}{ACT}");
        }

        let fraction = format!("{fraction:0>PLACES$}");
        format!("{whole}.{}{ACT}", fraction.trim_end_matches('0'))
    }

    /// The price of a group the chain holds, as the atoms of its `DecCoin`: no check, since it is
    /// what the chain answered, to be compared with the request's.
    pub fn from_atoms(atoms: u128) -> Self {
        Self { atoms }
    }

    /// What the grace reserve of a replica leased at this price takes (XS-15), at most: the price
    /// times `blocks`, rounded up to a whole unit as the keeper rounds it (`Ceil().TruncateInt()`
    /// in `reserveOf`). `None` when the product does not fit, which no price of the chain does.
    pub fn reserve_ceiling(self, blocks: u64) -> Option<u128> {
        reserve_at(self.atoms, blocks)
    }
}

/// What the grace reserve of a replica takes (XS-15) when its lease is at the price of `atoms`
/// (the amount of a `DecCoin`, the price times 10^18) a block: `ceil(price x blocks)`, as the
/// keeper rounds it. `None` when the product does not fit.
pub fn reserve_at(atoms: u128, blocks: u64) -> Option<u128> {
    Some(atoms.checked_mul(u128::from(blocks))?.div_ceil(ATOMS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reserve_rounds_up_to_a_whole_unit_as_the_keeper_does() {
        let price = |text| MaxPrice::parse(text).unwrap();

        assert_eq!(price("10uact").reserve_ceiling(432_000), Some(4_320_000));
        assert_eq!(
            price("1.000001uact").reserve_ceiling(432_000),
            Some(432_001)
        );
        assert_eq!(price("0.0000015uact").reserve_ceiling(432_000), Some(1));
        assert_eq!(price("0.5uact").reserve_ceiling(3), Some(2));
        assert_eq!(
            price("0.000000000000000001uact").reserve_ceiling(1),
            Some(1)
        );
    }

    #[test]
    fn a_price_reads_as_the_chain_writes_a_decimal() {
        for (text, atoms) in [
            ("10uact", 10 * ATOMS),
            ("0.5uact", ATOMS / 2),
            ("9.50uact", 9 * ATOMS + ATOMS / 2),
            ("10000000uact", MOST_PER_BLOCK * ATOMS),
        ] {
            assert_eq!(MaxPrice::parse(text).unwrap().atoms(), atoms, "{text}");
        }
        assert_eq!(MaxPrice::parse("9.50uact").unwrap().text(), "9.5uact");
        for text in [
            "",
            "uact",
            "10",
            "10uakt",
            "-1uact",
            "+1uact",
            "1e3uact",
            ".5uact",
            "5.uact",
            "1 uact",
            "10000000.000000000000000001uact",
            "0.1234567890123456789uact",
            "0uact",
            "0.0uact",
            "0.000000000000000000uact",
        ] {
            assert!(MaxPrice::parse(text).is_err(), "{text}");
        }
    }
}
