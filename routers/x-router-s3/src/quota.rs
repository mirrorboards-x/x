//! The quota of a bucket as a person writes it: a whole number and a binary unit, `10GiB`
//! (XS-39). The quota is the capacity of each replica's volume (XS-12, XS-37): from 5 MiB, the least
//! volume the chain's x/deployment takes, up to 32 TiB, the capacity of one unit of a lease
//! (XS-37).

const UNITS: [(&str, u64); 5] = [
    ("TiB", 1 << 40),
    ("GiB", 1 << 30),
    ("MiB", 1 << 20),
    ("KiB", 1 << 10),
    ("B", 1),
];

/// The least quota: 5 MiB, the least volume of a unit the chain's x/deployment takes
/// (`validation_config.go` of aura-chain-sdk, `5 * unit.Mi`).
pub const MIN_BYTES: u64 = 5 << 20;

/// The largest quota: 32 TiB (XS-37).
pub const MAX_BYTES: u64 = 32 << 40;

/// The bytes of `text`, a whole number and one of `B`, `KiB`, `MiB`, `GiB` and `TiB`, with
/// nothing between them, from 5 MiB to 32 TiB; the reason when it is not one, or is outside them.
pub fn parse(text: &str) -> Result<u64, String> {
    let invalid = |problem: &str| {
        format!(
            "{text:?} is no quota: {problem}; write a whole number and a unit of `B`, `KiB`, \
             `MiB`, `GiB` and `TiB`, e.g. `10GiB`, of 5 MiB to 32 TiB"
        )
    };
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, unit) = text.split_at(digits);
    let factor = UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .map(|(_, factor)| *factor)
        .ok_or_else(|| invalid("it has no unit"))?;
    let number: u64 = number
        .parse()
        .map_err(|_| invalid("it has no whole number in front of the unit"))?;
    let bytes = number
        .checked_mul(factor)
        .ok_or_else(|| invalid("it is over 32 TiB"))?;

    match bytes {
        bytes if bytes < MIN_BYTES => Err(invalid(
            "it is under 5 MiB, the least volume the chain takes",
        )),
        bytes if bytes > MAX_BYTES => Err(invalid("it is over 32 TiB")),
        bytes => Ok(bytes),
    }
}

/// The quota of `bytes` in the largest unit that holds it whole, e.g. `10 GiB`.
pub fn text_of(bytes: u64) -> String {
    let (name, factor) = UNITS
        .iter()
        .find(|(_, factor)| bytes.is_multiple_of(*factor))
        .copied()
        .unwrap_or(("B", 1));

    format!("{} {name}", bytes / factor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quota_is_from_5_mib_the_least_the_chain_takes_for_a_volume() {
        assert_eq!(parse("5MiB"), Ok(5 << 20));
        assert_eq!(parse("5242880B"), Ok(5 << 20));
        assert!(parse("5242879B").is_err());
        assert!(parse("5119KiB").is_err());
        assert!(parse("1B").is_err());
        assert_eq!(parse("32TiB"), Ok(MAX_BYTES));
    }
}
