//! A non-negative decimal number written as text, e.g. a gas price `0.025` or a gas adjustment
//! `1.5`, and the one rounding the chain port needs: a whole number times it, rounded up.

use std::fmt;

/// The most digits after the point.
const MOST_FRACTION_DIGITS: u32 = 18;

/// A non-negative decimal: `units / 10^scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    units: u128,
    scale: u32,
}

impl Decimal {
    /// `text` as digits with at most one point, e.g. `1.5`, `0.025` or `3`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let refuse = || {
            format!(
                "{text:?} is no decimal: digits with at most one point and at most \
                 {MOST_FRACTION_DIGITS} digits after it, e.g. 0.025"
            )
        };

        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let is_digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
        let has_a_point = text.contains('.');

        if whole.is_empty()
            || !is_digits(whole)
            || !is_digits(fraction)
            || (has_a_point && fraction.is_empty())
            || fraction.len() > MOST_FRACTION_DIGITS as usize
        {
            return Err(refuse());
        }

        let digits = format!("{whole}{fraction}");
        let units = digits.parse::<u128>().map_err(|_| refuse())?;

        Ok(Self {
            units,
            scale: fraction.len() as u32,
        })
    }

    pub fn is_zero(&self) -> bool {
        self.units == 0
    }

    pub fn is_at_least_one(&self) -> bool {
        self.units >= 10_u128.pow(self.scale)
    }

    /// `amount` times this number, rounded up to a whole number; `None` past `u64`.
    pub fn times_rounded_up(&self, amount: u64) -> Option<u64> {
        let denominator = 10_u128.pow(self.scale);
        let product = u128::from(amount).checked_mul(self.units)?;
        let rounded_up = product.div_ceil(denominator);

        u64::try_from(rounded_up).ok()
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let denominator = 10_u128.pow(self.scale);
        let whole = self.units / denominator;
        let fraction = self.units % denominator;

        if self.scale == 0 {
            return write!(formatter, "{whole}");
        }

        write!(
            formatter,
            "{whole}.{fraction:0width$}",
            width = self.scale as usize
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_is_digits_with_at_most_one_point() {
        assert_eq!(Decimal::parse("0.025").unwrap().to_string(), "0.025");
        assert_eq!(Decimal::parse("1.5").unwrap().to_string(), "1.5");
        assert_eq!(Decimal::parse("3").unwrap().to_string(), "3");

        for wrong in ["", ".5", "1.", "1,5", "-1", "1.2.3", "a"] {
            assert!(Decimal::parse(wrong).is_err(), "{wrong:?} was taken");
        }
    }

    #[test]
    fn a_product_is_rounded_up() {
        let price = Decimal::parse("0.025").unwrap();
        let adjustment = Decimal::parse("1.5").unwrap();

        assert_eq!(adjustment.times_rounded_up(100_001), Some(150_002));
        assert_eq!(price.times_rounded_up(150_002), Some(3_751));
        assert_eq!(price.times_rounded_up(40), Some(1));
        assert_eq!(price.times_rounded_up(0), Some(0));
    }
}
