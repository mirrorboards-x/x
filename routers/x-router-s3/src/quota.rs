//! The quota of a bucket as a person writes it: a whole number and a binary unit, `10GiB`
//! (XS-39). The quota is the capacity of each replica's volume (XS-12, XS-37), and a replica holds
//! up to 32 TiB, the capacity of one unit of a lease (XS-37).

const UNITS: [(&str, u64); 5] = [
    ("TiB", 1 << 40),
    ("GiB", 1 << 30),
    ("MiB", 1 << 20),
    ("KiB", 1 << 10),
    ("B", 1),
];

/// The largest quota: 32 TiB (XS-37).
pub const MAX_BYTES: u64 = 32 << 40;

/// The bytes of `text`, a whole number of 1 or more and one of `B`, `KiB`, `MiB`, `GiB` and
/// `TiB`, with nothing between them; the reason when it is not one, or is over 32 TiB.
pub fn parse(text: &str) -> Result<u64, String> {
    let invalid = |problem: &str| {
        format!(
            "{text:?} is no quota: {problem}; write a whole number and a unit of `B`, `KiB`, \
             `MiB`, `GiB` and `TiB`, e.g. `10GiB`, of 1 byte to 32 TiB"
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
        0 => Err(invalid("it is 0")),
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
