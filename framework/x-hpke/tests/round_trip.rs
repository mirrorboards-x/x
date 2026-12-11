//! Seal and open agree for the `info` of SE-6 at its longest (131 bytes) and empty, with an
//! empty `aad` and with an empty plaintext.

use x_hpke::{EphemeralSeed, derive_key_pair, open, seal};

fn round_trip(info: &[u8], aad: &[u8], plaintext: &[u8]) {
    let (secret, public) = derive_key_pair(&[7; 32]);
    let (enc, ciphertext) = seal(
        &public,
        info,
        aad,
        plaintext,
        EphemeralSeed::from_bytes([9; 32]),
    )
    .unwrap();
    assert_eq!(ciphertext.len(), plaintext.len() + 16);
    assert_eq!(
        open(&secret, &enc, info, aad, &ciphertext).unwrap(),
        plaintext
    );
}

#[test]
fn round_trips_an_info_of_131_bytes() {
    round_trip(&[0x5a; 131], b"", b"a sealed value");
}

#[test]
fn round_trips_an_empty_info() {
    round_trip(b"", b"", b"a sealed value");
}

#[test]
fn round_trips_an_aad_and_an_empty_plaintext() {
    round_trip(b"info", b"aad", b"");
}

#[test]
fn seals_deterministically_given_ikm_e() {
    let (_, public) = derive_key_pair(&[7; 32]);
    let first = seal(
        &public,
        b"info",
        b"",
        b"value",
        EphemeralSeed::from_bytes([9; 32]),
    )
    .unwrap();
    let second = seal(
        &public,
        b"info",
        b"",
        b"value",
        EphemeralSeed::from_bytes([9; 32]),
    )
    .unwrap();
    let other = seal(
        &public,
        b"info",
        b"",
        b"value",
        EphemeralSeed::from_bytes([10; 32]),
    )
    .unwrap();
    assert_eq!(first, second);
    assert_ne!(first.0, other.0);
}
