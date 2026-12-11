//! The test vector of RFC 9180, appendix A.2.1, through the public API, natively and as WASM from
//! this one source (decision X-19): `bin/test-scenarios.sh framework/x-hpke rfc9180_vectors`.
//! The shared secret, the key and the base nonce of the same vector are checked in the unit tests
//! of `kem` and `schedule`.

mod rfc9180;

use rfc9180::constants::{
    AAD, CIPHERTEXT, IKM_E, IKM_R, INFO, PK_EM, PK_RM, PLAINTEXT, SK_RM, bytes, hex_to_vec,
};
use x_hpke::{
    EncapsulatedKey, EphemeralSeed, RecipientPublicKey, RecipientSecretKey, derive_key_pair, open,
    seal,
};
use x_scenario::scenario;

#[scenario]
fn derives_the_recipients_key_pair() {
    let (secret, public) = derive_key_pair(&bytes(IKM_R));
    assert_eq!(secret.as_bytes(), &bytes::<32>(SK_RM));
    assert_eq!(public.as_bytes(), &bytes::<32>(PK_RM));
}

#[scenario]
fn seals_the_encryption_of_sequence_number_0() {
    let (enc, ciphertext) = seal(
        &RecipientPublicKey::from_bytes(bytes(PK_RM)),
        &hex_to_vec(INFO),
        &hex_to_vec(AAD),
        &hex_to_vec(PLAINTEXT),
        EphemeralSeed::from_bytes(bytes(IKM_E)),
    )
    .unwrap();
    assert_eq!(enc.as_bytes(), &bytes::<32>(PK_EM));
    assert_eq!(hex::encode(ciphertext), CIPHERTEXT);
}

#[scenario]
fn opens_the_encryption_of_sequence_number_0() {
    let plaintext = open(
        &RecipientSecretKey::from_bytes(bytes(SK_RM)),
        &EncapsulatedKey::from_bytes(bytes(PK_EM)),
        &hex_to_vec(INFO),
        &hex_to_vec(AAD),
        &hex_to_vec(CIPHERTEXT),
    )
    .unwrap();
    assert_eq!(hex::encode(plaintext), PLAINTEXT);
}
