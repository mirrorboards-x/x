//! The period of the funding flags (`--prepay` of `mb`, `--for` of `bucket fund`) and the block
//! time they are turned into blocks with (x-spec X-48, the owner's decision E1).
//!
//! The chain has no parameter of the block time. `x` takes a constant of 6 s a block, 14 400
//! blocks a day, agreed with `chain`; it is the one on which xs3's default `grace_reserve_blocks`
//! of 432 000 stands, which is 30 days. It is named once, here.

use std::fmt;

/// The seconds of a block: the constant of E1, agreed with `chain`.
pub const BLOCK_SECONDS: u64 = 6;

/// The blocks of a day at [`BLOCK_SECONDS`].
pub const BLOCKS_PER_DAY: u64 = 24 * 60 * 60 / BLOCK_SECONDS;

/// The period `--prepay` takes when it is absent: 30 days, which is xs3's default
/// `grace_reserve_blocks` (432 000).
pub const DEFAULT_DAYS: u64 = 30;

/// A period in whole blocks, as the person wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    blocks: u64,
    text: String,
}

impl Period {
    /// `<n>d` days or `<n>h` hours, `n` a whole number above 0. There is no longest period: the plan
    /// shows the amount and asks for consent (lead's decision); only what overflows is refused.
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = |why: &str| {
            format!(
                "{text:?} is no period: write a whole number of days or hours, e.g. `30d` or `12h`, {why}"
            )
        };
        let split = text
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index);
        let (digits, unit) = text.split_at(split);
        let seconds_of_unit: u64 = match unit {
            "d" => 24 * 60 * 60,
            "h" => 60 * 60,
            _ => return Err(wrong("with the unit `d` or `h`")),
        };
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(wrong("with digits only"));
        }
        let count: u64 = digits.parse().map_err(|_| wrong("of a size that fits"))?;
        let seconds = count
            .checked_mul(seconds_of_unit)
            .filter(|seconds| *seconds > 0)
            .ok_or_else(|| wrong("above 0 and of a size that fits"))?;

        Ok(Self {
            blocks: seconds / BLOCK_SECONDS,
            text: text.to_owned(),
        })
    }

    /// The default period, 30 days.
    pub fn default_prepay() -> Self {
        Self {
            blocks: DEFAULT_DAYS * BLOCKS_PER_DAY,
            text: format!("{DEFAULT_DAYS}d"),
        }
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }
}

impl fmt::Display for Period {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

/// The days a number of blocks last, rounded down, with one place: `30.0`.
pub fn days_text(blocks: u128) -> String {
    let tenths = blocks.saturating_mul(10) / u128::from(BLOCKS_PER_DAY);

    format!("{}.{}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_period_is_whole_days_or_hours_in_blocks_of_six_seconds() {
        assert_eq!(BLOCKS_PER_DAY, 14_400);
        assert_eq!(Period::parse("30d").unwrap().blocks(), 432_000);
        assert_eq!(Period::default_prepay(), Period::parse("30d").unwrap());
        assert_eq!(Period::parse("12h").unwrap().blocks(), 7_200);
        assert_eq!(Period::parse("3650d").unwrap().blocks(), 3650 * 14_400);
        assert_eq!(Period::parse("90d").unwrap().to_string(), "90d");
    }

    #[test]
    fn a_period_that_is_no_whole_number_of_days_or_hours_or_is_too_long_is_refused() {
        for text in [
            "",
            "d",
            "30",
            "0d",
            "0h",
            "-1d",
            "1.5d",
            "30 d",
            "30D",
            "30m",
            "99999999999999999999d",
        ] {
            assert!(Period::parse(text).is_err(), "{text:?}");
        }
        assert!(Period::parse("8785h").is_ok(), "no longest period");
    }

    #[test]
    fn blocks_are_shown_as_days_rounded_down_to_a_tenth() {
        assert_eq!(days_text(432_000), "30.0");
        assert_eq!(days_text(14_399), "0.9");
        assert_eq!(days_text(0), "0.0");
        assert_eq!(days_text(21_600), "1.5");
        // A number of blocks no chain answers does not overflow.
        let tenths = u128::MAX / 14_400;
        assert_eq!(
            days_text(u128::MAX),
            format!("{}.{}", tenths / 10, tenths % 10)
        );
    }
}
