//! Open fails, with an error and no panic, on a changed ciphertext, another `info` or `aad`,
//! another key, a malformed ciphertext and a point of low order.

use x_hpke::{
    EncapsulatedKey, EphemeralSeed, Error, RecipientPublicKey, derive_key_pair, open, seal,
};

const INFO: &[u8] = b"info";
const AAD: &[u8] = b"aad";

fn sealed() -> (x_hpke::RecipientSecretKey, EncapsulatedKey, Vec<u8>) {
    let (secret, public) = derive_key_pair(&[1; 32]);
    let (enc, ciphertext) = seal(
        &public,
        INFO,
        AAD,
        b"a sealed value",
        EphemeralSeed::from_bytes([2; 32]),
    )
    .unwrap();
    (secret, enc, ciphertext)
}

#[test]
fn rejects_a_tampered_ciphertext_and_tag() {
    let (secret, enc, ciphertext) = sealed();
    for index in 0..ciphertext.len() {
        let mut tampered = ciphertext.clone();
        tampered[index] ^= 1;
        assert_eq!(
            open(&secret, &enc, INFO, AAD, &tampered),
            Err(Error::OpenFailed)
        );
    }
}

#[test]
fn rejects_a_ciphertext_that_is_too_short_or_empty() {
    let (secret, enc, ciphertext) = sealed();
    assert_eq!(open(&secret, &enc, INFO, AAD, &[]), Err(Error::OpenFailed));
    assert_eq!(
        open(&secret, &enc, INFO, AAD, &ciphertext[..15]),
        Err(Error::OpenFailed)
    );
}

#[test]
fn rejects_another_info_or_aad() {
    let (secret, enc, ciphertext) = sealed();
    assert_eq!(
        open(&secret, &enc, b"other", AAD, &ciphertext),
        Err(Error::OpenFailed)
    );
    assert_eq!(
        open(&secret, &enc, INFO, b"other", &ciphertext),
        Err(Error::OpenFailed)
    );
}

#[test]
fn rejects_another_recipient_key() {
    let (_, enc, ciphertext) = sealed();
    let (other, _) = derive_key_pair(&[3; 32]);
    assert_eq!(
        open(&other, &enc, INFO, AAD, &ciphertext),
        Err(Error::OpenFailed)
    );
}

#[test]
fn rejects_an_enc_of_low_order() {
    let (secret, _, ciphertext) = sealed();
    assert_eq!(
        open(
            &secret,
            &EncapsulatedKey::from_bytes([0; 32]),
            INFO,
            AAD,
            &ciphertext
        ),
        Err(Error::InvalidEnc)
    );
}

#[test]
fn rejects_a_recipient_public_key_of_low_order() {
    assert_eq!(
        seal(
            &RecipientPublicKey::from_bytes([0; 32]),
            INFO,
            AAD,
            b"value",
            EphemeralSeed::from_bytes([2; 32])
        ),
        Err(Error::InvalidPublicKey)
    );
}
