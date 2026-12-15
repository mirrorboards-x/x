//! The verification of the vault's answer to an approval (decision X-26). Its shape the vault's
//! client checks before x sees it: one signature of each key x asked for, in the order it asked,
//! each naming that key, 64 bytes and 33 bytes; any other answer is the client's
//! `answer_unreadable`. x then checks each signature as the chain will: `r` and `s` in range, a
//! low `s`, and a signature that verifies with the key over the SHA-256 of exactly the bytes x
//! sent for it. Anything else is `vault_signature_invalid`, and x signs nothing in its place.

use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use x_core::{Failure, PublicKey};
use x_ports::signer::failures::VAULT_SIGNATURE_INVALID;
use x_ports::signer::{Approved, BytesToSign, Signature, Signed};

/// The approval of the vault's `answer`, once each of its signatures checks: `requested` is what
/// x asked each key to sign, in the approval's order, and the client gave `answer` only with one
/// signature of each of those keys in that order.
pub fn verified(
    requested: &[BytesToSign],
    answer: &[xvault_client::Signature],
) -> Result<Approved, Failure> {
    let signatures = requested
        .iter()
        .zip(answer)
        .map(|(asked, signed)| verified_one(&asked.public_key, &asked.bytes, signed))
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Approved { signatures })
}

/// The signature of `requested` over `bytes` in the vault's `answer`, once it checks.
fn verified_one(
    requested: &PublicKey,
    bytes: &[u8],
    answer: &xvault_client::Signature,
) -> Result<Signed, Failure> {
    let invalid = |problem: &str| {
        VAULT_SIGNATURE_INVALID.failure(format!(
            "the vault's answer for the key {requested} {problem}; x gives no signature"
        ))
    };

    let signature = EcdsaSignature::from_slice(&answer.signature)
        .map_err(|_| invalid("holds no signature r || s with r and s in range"))?;
    if signature.normalize_s() != signature {
        return Err(invalid("holds a signature with a high s"));
    }

    // A `PublicKey` is always a point of secp256k1 (CR-4), so this does not refuse in practice;
    // it stays a refusal rather than a panic.
    let verifying = VerifyingKey::from_sec1_bytes(requested.as_bytes())
        .map_err(|_| invalid("is for no secp256k1 key"))?;
    verifying.verify(bytes, &signature).map_err(|_| {
        invalid("holds a signature that does not verify over the SHA-256 of the SignDoc")
    })?;

    Ok(Signed {
        public_key: *requested,
        signature: Signature(answer.signature),
    })
}

#[cfg(test)]
mod tests {
    use k256::ecdsa::SigningKey;
    use k256::ecdsa::signature::Signer as _;
    use k256::elliptic_curve::ops::Neg as _;

    use super::*;

    const BYTES: &[u8] = b"the bytes of a SignDoc";
    const OTHER_BYTES: &[u8] = b"the bytes of another SignDoc";

    fn key(seed: u8) -> (SigningKey, PublicKey) {
        let signing = SigningKey::from_slice(&[seed; 32]).expect("a private key");
        let point = signing.verifying_key().to_sec1_point(true);
        let public = PublicKey::from_bytes(point.as_bytes()).expect("a public key");

        (signing, public)
    }

    fn asked(public: &PublicKey, bytes: &[u8]) -> BytesToSign {
        BytesToSign {
            public_key: *public,
            chain_id: "aura-local-1".to_owned(),
            bytes: bytes.to_vec(),
        }
    }

    fn answer(signing: &SigningKey, public: &PublicKey, bytes: &[u8]) -> xvault_client::Signature {
        let signature: EcdsaSignature = signing.sign(bytes);

        xvault_client::Signature {
            signature: signature.normalize_s().to_bytes().into(),
            public_key: *public.as_bytes(),
        }
    }

    /// Two keys, each over its own `SignDoc`, come back in the order x asked.
    #[test]
    fn an_answer_of_two_keys_gives_their_signatures_in_the_list_s_order() {
        let (first_signing, first) = key(7);
        let (second_signing, second) = key(8);
        let requested = [asked(&first, BYTES), asked(&second, OTHER_BYTES)];
        let answered = [
            answer(&first_signing, &first, BYTES),
            answer(&second_signing, &second, OTHER_BYTES),
        ];

        let approved = verified(&requested, &answered).unwrap();

        assert_eq!(
            approved.signatures,
            [
                Signed {
                    public_key: first,
                    signature: Signature(answered[0].signature),
                },
                Signed {
                    public_key: second,
                    signature: Signature(answered[1].signature),
                },
            ]
        );
    }

    #[test]
    fn a_signature_with_a_high_s_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let low: EcdsaSignature = signing.sign(BYTES);
        let low = low.normalize_s();
        let (r, s) = low.split_scalars();
        let high = EcdsaSignature::from_scalars(r, s.as_ref().neg()).unwrap();
        let answered = xvault_client::Signature {
            signature: high.to_bytes().into(),
            public_key: *public.as_bytes(),
        };

        let refused = verified(&[asked(&public, BYTES)], &[answered]).unwrap_err();

        assert_eq!(refused.code, "vault_signature_invalid");
        assert!(refused.message.contains("high s"), "{}", refused.message);
    }

    /// A signature of another key, over other bytes, or with `r` and `s` out of range gives no
    /// signature.
    #[test]
    fn a_signature_that_does_not_verify_or_is_out_of_range_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let (other_signing, other) = key(8);
        let over_other_bytes = answer(&signing, &public, OTHER_BYTES);
        let of_another_key = xvault_client::Signature {
            public_key: *public.as_bytes(),
            ..answer(&other_signing, &other, BYTES)
        };
        let out_of_range = xvault_client::Signature {
            signature: [0; 64],
            public_key: *public.as_bytes(),
        };

        for (case, answered) in [
            ("over other bytes", over_other_bytes),
            ("of another key", of_another_key),
            ("out of range", out_of_range),
        ] {
            let refused = verified(&[asked(&public, BYTES)], &[answered]).unwrap_err();

            assert_eq!(refused.code, "vault_signature_invalid", "{case}");
        }
    }
}
