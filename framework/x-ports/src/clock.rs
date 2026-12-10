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

impl UnixTime {
    /// The moment `text` names in RFC 3339 in UTC, as [`UnixTime`]'s `Display` writes it and as
    /// CometBFT writes a block's time: `YYYY-MM-DDTHH:MM:SSZ` with up to nine digits of the
    /// second's fraction after a point, e.g. `2027-01-10T00:00:00Z`. Any other text, another
    /// offset than `Z` included, is refused with what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        let refuse = |problem: &str| {
            format!(
                "{text:?} is no time: {problem}; write RFC 3339 in UTC, e.g. \
                 2027-01-10T00:00:00Z"
            )
        };
        let Some(without_zone) = text.strip_suffix('Z') else {
            return Err(refuse("it does not end with Z, the zone UTC"));
        };
        let (whole, fraction) = match without_zone.split_once('.') {
            Some((whole, fraction)) => (whole, Some(fraction)),
            None => (without_zone, None),
        };
        let bytes = whole.as_bytes();
        let shape_holds = bytes.len() == 19
            && bytes.iter().enumerate().all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                10 => *byte == b'T',
                13 | 16 => *byte == b':',
                _ => byte.is_ascii_digit(),
            });
        if !shape_holds {
            return Err(refuse("its date and time are not YYYY-MM-DDTHH:MM:SS"));
        }
        let number = |range: std::ops::Range<usize>| -> i64 {
            whole[range].parse().expect("the shape holds digits there")
        };
        let (year, month, day) = (number(0..4), number(5..7), number(8..10));
        let (hour, minute, second) = (number(11..13), number(14..16), number(17..19));
        let days_in_month = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
            2 => 28,
            _ => return Err(refuse("its month is not 01 to 12")),
        };
        if !(1..=days_in_month).contains(&day) {
            return Err(refuse("its day is not a day of its month"));
        }
        if hour > 23 || minute > 59 || second > 59 {
            return Err(refuse("its time of day is not 00:00:00 to 23:59:59"));
        }
        let nanoseconds = match fraction {
            None => 0,
            Some(digits)
                if (1..=9).contains(&digits.len())
                    && digits.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                let padded = format!("{digits:0<9}");
                padded.parse().expect("nine digits are a number")
            }
            Some(_) => return Err(refuse("its fraction of a second is not 1 to 9 digits")),
        };

        Ok(Self {
            seconds: days_of_civil(year, month, day) * DAY_SECONDS
                + hour * 3_600
                + minute * 60
                + second,
            nanoseconds,
        })
    }
}

/// The days since 1970-01-01 of a date in the proleptic Gregorian calendar (Howard Hinnant's
/// `days_from_civil`), the inverse of [`civil_of_days`].
fn days_of_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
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

    #[test]
    fn a_moment_in_rfc_3339_is_read_back() {
        for moment in [
            UnixTime {
                seconds: 0,
                nanoseconds: 0,
            },
            UnixTime {
                seconds: 1_796_731_200,
                nanoseconds: 0,
            },
            UnixTime {
                seconds: 951_825_599,
                nanoseconds: 5,
            },
            UnixTime {
                seconds: 4_102_444_800,
                nanoseconds: 999_999_999,
            },
        ] {
            assert_eq!(UnixTime::parse(&moment.to_string()), Ok(moment));
        }
        assert_eq!(
            UnixTime::parse("2027-01-10T00:00:00Z"),
            Ok(UnixTime {
                seconds: 1_799_539_200,
                nanoseconds: 0
            })
        );
        assert_eq!(
            UnixTime::parse("2026-12-10T07:18:21.5Z"),
            Ok(UnixTime {
                seconds: 1_796_887_101,
                nanoseconds: 500_000_000
            })
        );

        for wrong in [
            "",
            "2027-01-10",
            "2027-01-10T00:00:00",
            "2027-01-10T00:00:00+01:00",
            "2027-13-10T00:00:00Z",
            "2027-02-29T00:00:00Z",
            "2027-01-10T24:00:00Z",
            "2027-01-10T00:00:00.Z",
            "2027-01-10T00:00:00.1234567890Z",
            "2027-1-10T00:00:00Z",
        ] {
            assert!(UnixTime::parse(wrong).is_err(), "{wrong:?} was taken");
        }
    }
}
