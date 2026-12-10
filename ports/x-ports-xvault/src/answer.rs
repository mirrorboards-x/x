//! The verification of the vault's answer to an approval (decision X-26). x gives out a
//! signature only after it checked it as the chain will: the answer has one signature of each
//! key x asked for, in the order it asked, each naming its key, 64 bytes `r || s` with a low `s`
//! that verifies with that key over the SHA-256 of exactly the bytes x sent for it. Anything else
//! is `vault_signature_invalid`, and x signs nothing in its place.

use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use x_core::{Failure, PublicKey};
use x_ports::signer::failures::VAULT_SIGNATURE_INVALID;
use x_ports::signer::{Approved, BytesToSign, Signature, Signed};

/// The approval of the vault's `answer`, once it checks: `requested` is what x asked each key to
/// sign, in the approval's order.
pub fn verified(
    requested: &[BytesToSign],
    answer: &[xvault_client::Signature],
) -> Result<Approved, Failure> {
    if answer.len() != requested.len() {
        return Err(VAULT_SIGNATURE_INVALID.failure(format!(
            "the vault answered an approval of {} keys with {} signatures; x gives no signature",
            requested.len(),
            answer.len()
        )));
    }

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
    let invalid = |problem: String| {
        VAULT_SIGNATURE_INVALID.failure(format!(
            "the vault's answer for the key {requested} {problem}; x gives no signature"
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

    Ok(Signed {
        public_key: *requested,
        signature: Signature(answer.signature),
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

    #[test]
    fn an_answer_that_checks_gives_its_signature() {
        let (signing, public) = key(7);
        let answer = answer(&signing, &public, BYTES);

        let approved = verified(&[asked(&public, BYTES)], std::slice::from_ref(&answer)).unwrap();

        assert_eq!(
            approved.signatures,
            [Signed {
                public_key: public,
                signature: Signature(answer.signature),
            }]
        );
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
    fn an_answer_with_another_key_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let (other_signing, other) = key(8);
        let mut answered = answer(&signing, &public, BYTES);
        answered.public_key = *other.as_bytes();
        let signed_by_the_other = answer(&other_signing, &other, BYTES);

        let named = verified(&[asked(&public, BYTES)], &[answered]).unwrap_err();
        let signed = verified(
            &[asked(&public, BYTES)],
            &[xvault_client::Signature {
                public_key: *public.as_bytes(),
                ..signed_by_the_other
            }],
        )
        .unwrap_err();

        assert_eq!(named.code, "vault_signature_invalid");
        assert!(named.message.contains("names the key"), "{}", named.message);
        assert_eq!(signed.code, "vault_signature_invalid");
    }

    /// An answer with a signature too few or too many, or with the signatures of two keys
    /// swapped, gives no signature at all.
    #[test]
    fn an_answer_not_of_each_key_in_the_list_s_order_is_vault_signature_invalid() {
        let (first_signing, first) = key(7);
        let (second_signing, second) = key(8);
        let requested = [asked(&first, BYTES), asked(&second, OTHER_BYTES)];
        let of_the_first = answer(&first_signing, &first, BYTES);
        let of_the_second = answer(&second_signing, &second, OTHER_BYTES);

        let too_few = verified(&requested, std::slice::from_ref(&of_the_first)).unwrap_err();
        let too_many = verified(
            &requested[..1],
            &[of_the_first.clone(), of_the_second.clone()],
        )
        .unwrap_err();
        let swapped = verified(&requested, &[of_the_second, of_the_first]).unwrap_err();

        for refused in [&too_few, &too_many, &swapped] {
            assert_eq!(refused.code, "vault_signature_invalid");
        }
        assert!(
            too_few.message.contains("2 keys with 1"),
            "{}",
            too_few.message
        );
        assert!(
            swapped.message.contains("names the key"),
            "{}",
            swapped.message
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

    #[test]
    fn a_signature_over_other_bytes_or_no_signature_is_vault_signature_invalid() {
        let (signing, public) = key(7);
        let over_other_bytes = answer(&signing, &public, OTHER_BYTES);
        let no_signature = xvault_client::Signature {
            signature: [0; 64],
            public_key: *public.as_bytes(),
        };

        let other = verified(&[asked(&public, BYTES)], &[over_other_bytes]).unwrap_err();
        let none = verified(&[asked(&public, BYTES)], &[no_signature]).unwrap_err();

        assert_eq!(other.code, "vault_signature_invalid");
        assert!(
            other.message.contains("does not verify"),
            "{}",
            other.message
        );
        assert_eq!(none.code, "vault_signature_invalid");
    }
}
