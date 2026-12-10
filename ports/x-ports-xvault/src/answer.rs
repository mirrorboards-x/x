//! The verification of the vault's answer to an approval (decision X-26). x gives out a
//! signature only after it checked it as the chain will: the answer names the key asked for,
//! and its signature is 64 bytes `r || s` with a low `s` that verifies with that key over the
//! SHA-256 of exactly the bytes x sent. Anything else is `vault_signature_invalid`, and x signs
//! nothing in its place.

use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use x_core::{Failure, PublicKey};
use x_ports::signer::failures::VAULT_SIGNATURE_INVALID;
use x_ports::signer::{Approved, Signature, Signed};

/// The approval of the vault's `answer`, once it checks: `requested` is the key x asked to
/// approve, `bytes` the `SignDoc` bytes it sent.
pub fn verified(
    requested: &PublicKey,
    bytes: &[u8],
    answer: &xvault_client::Approved,
) -> Result<Approved, Failure> {
    let invalid = |problem: String| {
        VAULT_SIGNATURE_INVALID.failure(format!(
            "the vault's answer to the approval with {requested} {problem}; x gives no signature"
        ))
    };

    if &answer.public_key != requested.as_bytes() {
        return Err(invalid(format!(
            "names the key {}",
            hex_of(&answer.public_key)
        )));
    }

    let signature = EcdsaSignature::from_slice(&answer.signature)
        .map_err(|_| invalid("holds no signature r || s".to_owned()))?;
    if signature.normalize_s() != signature {
        return Err(invalid("holds a signature with a high s".to_owned()));
    }

    let verifying = VerifyingKey::from_sec1_bytes(requested.as_bytes())
        .map_err(|error| invalid(format!("is for no secp256k1 key: {error}")))?;
    verifying.verify(bytes, &signature).map_err(|_| {
        invalid("holds a signature that does not verify over the SHA-256 of the SignDoc".to_owned())
    })?;

    Ok(Approved {
        signatures: vec![Signed {
            public_key: *requested,
            signature: Signature(answer.signature),
        }],
    })
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use k256::ecdsa::SigningKey;
    use k256::ecdsa::signature::Signer as _;
    use k256::elliptic_curve::ops::Neg as _;

    use super::*;

    const BYTES: &[u8] = b"the bytes of a SignDoc";

    fn key(seed: u8) -> (SigningKey, PublicKey) {
        let signing = SigningKey::from_slice(&[seed; 32]).expect("a private key");
        let point = signing.verifying_key().to_sec1_point(true);
        let public = PublicKey::from_bytes(point.as_bytes()).expect("a public key");

        (signing, public)
    }

    fn answer(signing: &SigningKey, public: &PublicKey, bytes: &[u8]) -> xvault_client::Approved {
        let signature: EcdsaSignature = signing.sign(bytes);

        xvault_client::Approved {
            signature: signature.normalize_s().to_bytes().into(),
            public_key: *public.as_bytes(),
        }
    }

    #[test]
    fn an_answer_that_checks_gives_its_signature() {
        let (signing, public) = key(7);
        let answer = answer(&signing, &public, BYTES);

        let approved = verified(&public, BYTES, &answer).unwrap();

        assert_eq!(
            approved.signatures,
            [Signed {
                public_key: public,
                signature: Signature(answer.signature),
            }]
        );
    }

    #[test]
    fn an_answer_with_another_key_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let (other_signing, other) = key(8);
        let mut answered = answer(&signing, &public, BYTES);
        answered.public_key = *other.as_bytes();
        let signed_by_the_other = answer(&other_signing, &other, BYTES);

        let named = verified(&public, BYTES, &answered).unwrap_err();
        let signed = verified(
            &public,
            BYTES,
            &xvault_client::Approved {
                public_key: *public.as_bytes(),
                ..signed_by_the_other
            },
        )
        .unwrap_err();

        assert_eq!(named.code, "vault_signature_invalid");
        assert!(named.message.contains("names the key"), "{}", named.message);
        assert_eq!(signed.code, "vault_signature_invalid");
    }

    #[test]
    fn a_signature_with_a_high_s_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let low: EcdsaSignature = signing.sign(BYTES);
        let low = low.normalize_s();
        let (r, s) = low.split_scalars();
        let high = EcdsaSignature::from_scalars(r, s.as_ref().neg()).unwrap();
        let answered = xvault_client::Approved {
            signature: high.to_bytes().into(),
            public_key: *public.as_bytes(),
        };

        let refused = verified(&public, BYTES, &answered).unwrap_err();

        assert_eq!(refused.code, "vault_signature_invalid");
        assert!(refused.message.contains("high s"), "{}", refused.message);
    }

    #[test]
    fn a_signature_over_other_bytes_or_no_signature_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let over_other_bytes = answer(&signing, &public, b"other bytes");
        let no_signature = xvault_client::Approved {
            signature: [0; 64],
            public_key: *public.as_bytes(),
        };

        let other = verified(&public, BYTES, &over_other_bytes).unwrap_err();
        let none = verified(&public, BYTES, &no_signature).unwrap_err();

        assert_eq!(other.code, "vault_signature_invalid");
        assert!(
            other.message.contains("does not verify"),
            "{}",
            other.message
        );
        assert_eq!(none.code, "vault_signature_invalid");
    }
}
