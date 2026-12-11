//! The conformance suite of the randomness port ([`x_ports::randomness::Randomness`]).

use std::sync::Arc;

use x_ports::randomness::Randomness;

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// The lengths of draws the suite asks for: none, one byte, a key, and a large draw.
const LENGTHS: [usize; 4] = [0, 1, 32, LARGE_DRAW_BYTES];

/// The length of the large draw: 1 MiB, past what a browser's generator fills in one call.
const LARGE_DRAW_BYTES: usize = 1_048_576;

/// How many bytes the suite compares when it draws twice.
const COMPARED_BYTES: usize = 32;

/// The seeds the suite asks a seeded implementation for.
const SEED: u64 = 1;
const OTHER_SEED: u64 = 2;

/// What the suite needs of a randomness implementation.
pub trait RandomnessUnderTest {
    /// A fresh generator.
    fn randomness(&mut self) -> Arc<dyn Randomness>;

    /// A fresh generator that draws from `seed`, for an implementation that has one, such as the
    /// substitute; `None` for a real generator, which no seed steers.
    fn seeded(&mut self, seed: u64) -> Option<Arc<dyn Randomness>>;
}

/// Checks every promise of the randomness port.
pub fn check_randomness(under_test: &mut dyn RandomnessUnderTest) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("randomness");

    suite.record(
        "the_length_asked_for_is_the_length_given",
        the_length_asked_for_is_the_length_given(under_test),
    );
    suite.record("two_draws_differ", two_draws_differ(under_test));
    suite.record(
        "no_block_of_a_large_draw_is_all_zeros",
        no_block_of_a_large_draw_is_all_zeros(under_test),
    );
    suite.record(
        "two_fresh_generators_differ",
        two_fresh_generators_differ(under_test),
    );
    suite.record(
        "the_same_seed_gives_the_same_bytes",
        the_same_seed_gives_the_same_bytes(under_test),
    );
    suite.record(
        "different_seeds_give_different_bytes",
        different_seeds_give_different_bytes(under_test),
    );

    suite.end()
}

pub fn the_length_asked_for_is_the_length_given(
    under_test: &mut dyn RandomnessUnderTest,
) -> Result<(), Broken> {
    let randomness = under_test.randomness();

    for length in LENGTHS {
        expect_equal(
            &format!("the length of a draw of {length} bytes"),
            randomness.bytes(length)?.len(),
            length,
        )?;
    }

    Ok(())
}

pub fn two_draws_differ(under_test: &mut dyn RandomnessUnderTest) -> Result<(), Broken> {
    let randomness = under_test.randomness();

    expect(
        randomness.bytes(COMPARED_BYTES)? != randomness.bytes(COMPARED_BYTES)?,
        "two draws of the same generator differ",
    )
}

/// A generator that stops filling a long draw leaves zeros in its tail.
pub fn no_block_of_a_large_draw_is_all_zeros(
    under_test: &mut dyn RandomnessUnderTest,
) -> Result<(), Broken> {
    let draw = under_test.randomness().bytes(LARGE_DRAW_BYTES)?;

    expect(
        draw.chunks(COMPARED_BYTES)
            .all(|block| block.iter().any(|byte| *byte != 0)),
        "no 32-byte block of a large draw is all zeros",
    )
}

/// Only for a real generator, which has no seed: two fresh generators give different bytes, so
/// a fixed seed does not pass as a real generator.
pub fn two_fresh_generators_differ(under_test: &mut dyn RandomnessUnderTest) -> Result<(), Broken> {
    if under_test.seeded(SEED).is_some() {
        return Ok(());
    }

    expect(
        under_test.randomness().bytes(COMPARED_BYTES)?
            != under_test.randomness().bytes(COMPARED_BYTES)?,
        "two fresh generators give different bytes",
    )
}

/// Only for an implementation with a seed: the same seed gives the same bytes.
pub fn the_same_seed_gives_the_same_bytes(
    under_test: &mut dyn RandomnessUnderTest,
) -> Result<(), Broken> {
    let (Some(first), Some(second)) = (under_test.seeded(SEED), under_test.seeded(SEED)) else {
        return Ok(());
    };

    expect(
        first.bytes(LARGE_DRAW_BYTES)? == second.bytes(LARGE_DRAW_BYTES)?,
        "two generators of the same seed give the same bytes",
    )
}

/// Only for an implementation with a seed: another seed gives other bytes.
pub fn different_seeds_give_different_bytes(
    under_test: &mut dyn RandomnessUnderTest,
) -> Result<(), Broken> {
    let (Some(first), Some(second)) = (under_test.seeded(SEED), under_test.seeded(OTHER_SEED))
    else {
        return Ok(());
    };

    expect(
        first.bytes(COMPARED_BYTES)? != second.bytes(COMPARED_BYTES)?,
        "two generators of different seeds give different bytes",
    )
}
