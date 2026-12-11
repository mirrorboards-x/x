//! x-hpke against an independent implementation of RFC 9180, rust-hpke, for the same suite:
//! each opens what the other sealed, with the longest `info` of SE-6, and both seal the same
//! bytes from the same `ikmE` across lengths of `info`, `aad` and plaintext.

use core::convert::Infallible;

use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, single_shot_open,
    single_shot_seal_with_rng,
};
use rand_core::{TryCryptoRng, TryRng};
use x_hpke::{EncapsulatedKey, EphemeralSeed, RecipientPublicKey, derive_key_pair, open, seal};

type Suite = X25519HkdfSha256;

/// A fixed stream of bytes: the test needs no randomness, only a source rust-hpke accepts.
struct CountingRng(u8);

impl TryRng for CountingRng {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, destination: &mut [u8]) -> Result<(), Infallible> {
        for byte in destination {
            self.0 = self.0.wrapping_add(1);
            *byte = self.0;
        }
        Ok(())
    }
}

impl TryCryptoRng for CountingRng {}

/// Feeds exactly one `ikm`, the bytes rust-hpke's `gen_keypair_with_rng` asks for: its ephemeral
/// key pair is then derived from the same input keying material as x-hpke's.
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

const INFO: [u8; 131] = [0xa5; 131];
const AAD: &[u8] = b"";
const PLAINTEXT: &[u8] = b"a sealed value of the interoperability test";

#[test]
fn rust_hpke_opens_what_x_hpke_sealed() {
    let (secret, public) = <Suite as Kem>::derive_keypair(&[4; 32]);
    let public = RecipientPublicKey::from_bytes(public.to_bytes().into());
    let (enc, ciphertext) = seal(
        &public,
        &INFO,
        AAD,
        PLAINTEXT,
        EphemeralSeed::from_bytes([5; 32]),
    )
    .unwrap();

    let enc = <Suite as Kem>::EncappedKey::from_bytes(enc.as_bytes()).unwrap();
    let plaintext = single_shot_open::<ChaCha20Poly1305, HkdfSha256, Suite>(
        &OpModeR::Base,
        &secret,
        &enc,
        &INFO,
        &ciphertext,
        AAD,
    )
    .unwrap();
    assert_eq!(plaintext, PLAINTEXT);
}

#[test]
fn x_hpke_opens_what_rust_hpke_sealed() {
    let (secret, public) = derive_key_pair(&[6; 32]);
    let public = <Suite as Kem>::PublicKey::from_bytes(public.as_bytes()).unwrap();
    let (enc, ciphertext) = single_shot_seal_with_rng::<ChaCha20Poly1305, HkdfSha256, Suite>(
        &OpModeS::Base,
        &public,
        &INFO,
        PLAINTEXT,
        AAD,
        &mut CountingRng(0),
    )
    .unwrap();

    let enc = EncapsulatedKey::from_bytes(enc.to_bytes().into());
    assert_eq!(
        open(&secret, &enc, &INFO, AAD, &ciphertext).unwrap(),
        PLAINTEXT
    );
}

#[test]
fn x_hpke_and_rust_hpke_seal_the_same_bytes_for_the_same_ikm() {
    let (_, public) = derive_key_pair(&[8; 32]);
    let rust_public = <Suite as Kem>::PublicKey::from_bytes(public.as_bytes()).unwrap();
    for info_length in [0, 1, 20, 64, 131] {
        for aad_length in [0, 7, 100] {
            for plaintext_length in [0, 1, 16, 63, 64, 65, 1000] {
                let info = vec![0x11; info_length];
                let aad = vec![0x22; aad_length];
                let plaintext = vec![0x33; plaintext_length];
                let ikm = [info_length as u8 ^ 0x5c; 32];

                let (enc, ciphertext) = seal(
                    &public,
                    &info,
                    &aad,
                    &plaintext,
                    EphemeralSeed::from_bytes(ikm),
                )
                .unwrap();
                let (rust_enc, rust_ciphertext) =
                    single_shot_seal_with_rng::<ChaCha20Poly1305, HkdfSha256, Suite>(
                        &OpModeS::Base,
                        &rust_public,
                        &info,
                        &plaintext,
                        &aad,
                        &mut OneShotRng(Some(ikm)),
                    )
                    .unwrap();

                assert_eq!(enc.as_bytes().as_slice(), rust_enc.to_bytes().as_slice());
                assert_eq!(ciphertext, rust_ciphertext);
            }
        }
    }
}
