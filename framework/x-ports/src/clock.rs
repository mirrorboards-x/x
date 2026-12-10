//! The clock port: time without reaching for the system. It is synchronous and waits for
//! nothing; only the chain port waits, through [`crate::network::NetworkRead::pause`]. Tests use
//! a steered clock, so a scenario gives the same result natively and in WASM.

use std::fmt;
use std::time::Duration;

/// The seconds of a day.
const DAY_SECONDS: i64 = 86_400;

/// A moment of wall-clock time: seconds and nanoseconds since 1970-01-01 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnixTime {
    pub seconds: i64,
    /// Below one second: `0..1_000_000_000`.
    pub nanoseconds: u32,
}

/// RFC 3339 in UTC with nine digits of the second's fraction, as CometBFT writes a block's time,
/// e.g. `2026-12-08T12:00:00.000000000Z`.
impl fmt::Display for UnixTime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.seconds.div_euclid(DAY_SECONDS);
        let of_day = self.seconds.rem_euclid(DAY_SECONDS);
        let (year, month, day) = civil_of_days(days);

        write!(
            formatter,
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:09}Z",
            of_day / 3_600,
            of_day % 3_600 / 60,
            of_day % 60,
            self.nanoseconds
        )
    }
}

/// The date of `days` since 1970-01-01 in the proleptic Gregorian calendar: year, month and day
/// (Howard Hinnant's `civil_from_days`).
fn civil_of_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    (year, month, day)
}

pub trait Clock: Send + Sync {
    /// The wall-clock time now.
    fn now(&self) -> UnixTime;

    /// The time since an arbitrary start, which never goes back: for measuring durations.
    fn monotonic(&self) -> Duration;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_is_written_in_rfc_3339() {
        let at = |seconds, nanoseconds| UnixTime {
            seconds,
            nanoseconds,
        };

        assert_eq!(at(0, 0).to_string(), "1970-01-01T00:00:00.000000000Z");
        assert_eq!(
            at(1_796_731_200, 0).to_string(),
            "2026-12-08T12:00:00.000000000Z"
        );
        assert_eq!(
            at(951_825_599, 5).to_string(),
            "2000-02-29T11:59:59.000000005Z"
        );
        assert_eq!(at(-1, 0).to_string(), "1969-12-31T23:59:59.000000000Z");
    }
}
