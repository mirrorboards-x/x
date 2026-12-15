//! x-hpke against rust-hpke (`hpke` 0.15.2, a dev-dependency only), the same suite, over many
//! generated inputs, natively and as WASM from this one source (decision X-19):
//! `bin/test-scenarios.sh framework/x-hpke rfc9180_vectors differential`.
//!
//! Every case draws a recipient's input keying material, an ephemeral seed, an `info` of 0 to 131
//! bytes (the longest of SE-6), an `aad` and a plaintext. Both implementations must derive the
//! same key pair, seal the same `enc` and ciphertext from the same seed, and each must open what
//! the other sealed. The generator is written here and seeded by a fixed number; the seed of a
//! failing case is in the panic message, and `case_seed` alone reproduces that case.

use core::convert::Infallible;

use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, single_shot_open,
    single_shot_seal_with_rng,
};
use rand_core::{TryCryptoRng, TryRng};
use x_hpke::{EncapsulatedKey, EphemeralSeed, RecipientSecretKey, derive_key_pair, open, seal};
use x_scenario::scenario;

type Suite = X25519HkdfSha256;

/// The number of generated cases.
const CASES: u64 = 1000;
/// The seed of the whole run; the seed of case `n` is `SEED + n`.
const SEED: u64 = 0x9180_0000_0000_0001;
/// The longest `info` of SE-6.
const INFO_MAXIMUM: usize = 131;

/// SplitMix64: a small deterministic generator, enough to spread inputs.
struct Generator(u64);

impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 to `maximum`, both included.
    fn up_to(&mut self, maximum: usize) -> usize {
        (self.next() % (maximum as u64 + 1)) as usize
    }

    fn bytes(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.next() as u8).collect()
    }

    fn array(&mut self) -> [u8; 32] {
        let mut array = [0; 32];
        array.copy_from_slice(&self.bytes(32));
        array
    }
}

/// Feeds exactly one `ikm`, the bytes rust-hpke's `gen_keypair_with_rng` asks for.
struct OneShotRng(Option<[u8; 32]>);

impl TryRng for OneShotRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        unreachable!("rust-hpke draws bytes only")
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        unreachable!("rust-hpke draws bytes only")
    }

    fn try_fill_bytes(&mut self, destination: &mut [u8]) -> Result<(), Infallible> {
        let ikm = self.0.take().expect("rust-hpke draws the ikm once");
        destination.copy_from_slice(&ikm);
        Ok(())
    }
}

impl TryCryptoRng for OneShotRng {}

fn run_case(case_seed: u64) {
    let mut generator = Generator(case_seed);
    let ikm_r = generator.array();
    let ikm_e = generator.array();
    let info_length = generator.up_to(INFO_MAXIMUM);
    let info = generator.bytes(info_length);
    let aad_length = generator.up_to(200);
    let aad = generator.bytes(aad_length);
    let plaintext_length = match generator.up_to(9) {
        0 => 0,
        1..=7 => generator.up_to(100),
        _ => generator.up_to(2000),
    };
    let plaintext = generator.bytes(plaintext_length);

    let (secret, public) = derive_key_pair(&ikm_r);
    let (rust_secret, rust_public) = <Suite as Kem>::derive_keypair(&ikm_r);
    assert_eq!(
        public.as_bytes().as_slice(),
        rust_public.to_bytes().as_slice(),
        "public key, case seed {case_seed:#x}"
    );
    // rust-hpke serializes a secret key clamped (RFC 9180, section 7.1.2: "SerializePrivateKey()
    // MUST clamp its output"); x-hpke keeps the 32 bytes of `DeriveKeyPair`. X25519 clamps on
    // use, so both are the same scalar.
    let mut clamped = *secret.as_bytes();
    clamped[0] &= 248;
    clamped[31] &= 127;
    clamped[31] |= 64;
    assert_eq!(
        clamped.as_slice(),
        rust_secret.to_bytes().as_slice(),
        "secret key, case seed {case_seed:#x}"
    );

    let (enc, ciphertext) = seal(
        &public,
        &info,
        &aad,
        &plaintext,
        EphemeralSeed::from_bytes(ikm_e),
    )
    .unwrap_or_else(|e| panic!("x-hpke seals, case seed {case_seed:#x}: {e:?}"));
    let (rust_enc, rust_ciphertext) =
        single_shot_seal_with_rng::<ChaCha20Poly1305, HkdfSha256, Suite>(
            &OpModeS::Base,
            &rust_public,
            &info,
            &plaintext,
            &aad,
            &mut OneShotRng(Some(ikm_e)),
        )
        .unwrap_or_else(|e| panic!("rust-hpke seals, case seed {case_seed:#x}: {e:?}"));
    assert_eq!(
        enc.as_bytes().as_slice(),
        rust_enc.to_bytes().as_slice(),
        "enc, case seed {case_seed:#x}"
    );
    assert_eq!(
        ciphertext, rust_ciphertext,
        "ciphertext, case seed {case_seed:#x}"
    );

    // Each opens what the other sealed.
    let opened = single_shot_open::<ChaCha20Poly1305, HkdfSha256, Suite>(
        &OpModeR::Base,
        &rust_secret,
        &<Suite as Kem>::EncappedKey::from_bytes(enc.as_bytes())
            .unwrap_or_else(|e| panic!("rust-hpke reads enc, case seed {case_seed:#x}: {e:?}")),
        &info,
        &ciphertext,
        &aad,
    )
    .unwrap_or_else(|e| panic!("rust-hpke opens, case seed {case_seed:#x}: {e:?}"));
    assert_eq!(
        opened, plaintext,
        "rust-hpke opens, case seed {case_seed:#x}"
    );
    let opened = open(
        &RecipientSecretKey::from_bytes(*secret.as_bytes()),
        &EncapsulatedKey::from_bytes(rust_enc.to_bytes().into()),
        &info,
        &aad,
        &rust_ciphertext,
    )
    .unwrap_or_else(|e| panic!("x-hpke opens, case seed {case_seed:#x}: {e:?}"));
    assert_eq!(opened, plaintext, "x-hpke opens, case seed {case_seed:#x}");

    // x-hpke also opens with the library's secret key, which is clamped (the direction of
    // DeserializePrivateKey in section 7.1.2).
    let opened = open(
        &RecipientSecretKey::from_bytes(rust_secret.to_bytes().into()),
        &enc,
        &info,
        &aad,
        &ciphertext,
    )
    .unwrap_or_else(|e| {
        panic!("x-hpke opens with the clamped key, case seed {case_seed:#x}: {e:?}")
    });
    assert_eq!(
        opened, plaintext,
        "x-hpke opens with the clamped key, case seed {case_seed:#x}"
    );
}

#[scenario]
fn x_hpke_and_rust_hpke_agree_on_a_thousand_generated_cases() {
    for case in 0..CASES {
        run_case(SEED + case);
    }
}

/// The points of small order of Curve25519 (u-coordinates), which a recipient's public key and
/// an `enc` must not be: the shared secret would be all zeros (RFC 9180, section 7.1.4).
const SMALL_ORDER: [&str; 7] = [
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0100000000000000000000000000000000000000000000000000000000000000",
    "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
    "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
];

/// The number of generated cases of the inputs that come from outside.
const OUTSIDE_CASES: u64 = 400;

/// The two inputs a caller does not derive itself, the recipient's public key and `enc`: an
/// arbitrary public key with bit 255 on and off, the points of small order with and without
/// bit 255 (both implementations give the same bytes or both fail), and an `enc` with bit 255
/// flipped (both open or both refuse).
fn outside_case(case_seed: u64) {
    let mut generator = Generator(case_seed);
    let mut key = generator.array();
    let ikm_e = generator.array();
    let info_length = generator.up_to(INFO_MAXIMUM);
    let info = generator.bytes(info_length);
    let aad_length = generator.up_to(200);
    let aad = generator.bytes(aad_length);
    let plaintext_length = generator.up_to(100);
    let plaintext = generator.bytes(plaintext_length);
    match case_seed % 4 {
        0 => key[31] |= 0x80,
        1 => key[31] &= 0x7f,
        2 => {
            key = hex::decode(SMALL_ORDER[generator.up_to(SMALL_ORDER.len() - 1)])
                .unwrap_or_else(|e| panic!("small-order point, case seed {case_seed:#x}: {e:?}"))
                .try_into()
                .unwrap_or_else(|_| panic!("small-order point, case seed {case_seed:#x}"));
            if generator.up_to(1) == 1 {
                key[31] |= 0x80;
            }
        }
        _ => {}
    }

    let sealed = seal(
        &x_hpke::RecipientPublicKey::from_bytes(key),
        &info,
        &aad,
        &plaintext,
        EphemeralSeed::from_bytes(ikm_e),
    );
    let rust_sealed = single_shot_seal_with_rng::<ChaCha20Poly1305, HkdfSha256, Suite>(
        &OpModeS::Base,
        &<Suite as Kem>::PublicKey::from_bytes(&key)
            .unwrap_or_else(|e| panic!("rust-hpke reads the key, case seed {case_seed:#x}: {e:?}")),
        &info,
        &plaintext,
        &aad,
        &mut OneShotRng(Some(ikm_e)),
    );
    match (sealed, rust_sealed) {
        (Ok((enc, ciphertext)), Ok((rust_enc, rust_ciphertext))) => {
            assert_eq!(
                enc.as_bytes().as_slice(),
                rust_enc.to_bytes().as_slice(),
                "enc, key {}, case seed {case_seed:#x}",
                hex::encode(key)
            );
            assert_eq!(
                ciphertext,
                rust_ciphertext,
                "ciphertext, key {}, case seed {case_seed:#x}",
                hex::encode(key)
            );
        }
        (Err(_), Err(_)) => {}
        (sealed, rust_sealed) => panic!(
            "seal: x-hpke ok {}, rust-hpke ok {}, key {}, case seed {case_seed:#x}",
            sealed.is_ok(),
            rust_sealed.is_ok(),
            hex::encode(key)
        ),
    }

    let ikm_r = generator.array();
    let (secret, public) = derive_key_pair(&ikm_r);
    let (rust_secret, _) = <Suite as Kem>::derive_keypair(&ikm_r);
    let (enc, ciphertext) = seal(
        &public,
        &info,
        &aad,
        &plaintext,
        EphemeralSeed::from_bytes(generator.array()),
    )
    .unwrap_or_else(|e| panic!("x-hpke seals, case seed {case_seed:#x}: {e:?}"));
    let mut flipped = *enc.as_bytes();
    flipped[31] ^= 0x80;
    let opened = open(
        &secret,
        &EncapsulatedKey::from_bytes(flipped),
        &info,
        &aad,
        &ciphertext,
    );
    let rust_opened = single_shot_open::<ChaCha20Poly1305, HkdfSha256, Suite>(
        &OpModeR::Base,
        &rust_secret,
        &<Suite as Kem>::EncappedKey::from_bytes(&flipped)
            .unwrap_or_else(|e| panic!("rust-hpke reads enc, case seed {case_seed:#x}: {e:?}")),
        &info,
        &ciphertext,
        &aad,
    );
    assert_eq!(
        opened.is_ok(),
        rust_opened.is_ok(),
        "flipped enc: x-hpke ok {}, rust-hpke ok {}, case seed {case_seed:#x}",
        opened.is_ok(),
        rust_opened.is_ok()
    );
}

#[scenario]
fn x_hpke_and_rust_hpke_agree_on_a_public_key_and_an_enc_from_outside() {
    for case in 0..OUTSIDE_CASES {
        outside_case(SEED + case);
    }
}
