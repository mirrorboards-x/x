//! The conformance suite of the signer port ([`x_ports::signer::Signer`], decision X-12): the
//! signature verifies with the public key over the SHA-256 of the `SignDoc`, has a low `s`, is
//! deterministic, and an unknown key ends with `key_not_found`.

use std::rc::Rc;

use async_trait::async_trait;
use aura_chain_sdk::cosmos::tx::v1beta1::SignDoc;
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use prost::Message as _;
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::failures::KEY_NOT_FOUND;
use x_ports::signer::{Approval, Signer};

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// A public key no signer of a test holds: the secp256k1 generator point.
const NOBODYS_KEY: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

/// What the suite needs of a signer implementation.
#[async_trait(?Send)]
pub trait SignerUnderTest {
    /// A fresh signer that holds the key [`SignerUnderTest::label`].
    fn signer(&mut self) -> Rc<dyn Signer>;

    /// The label of a key the signer holds.
    fn label(&self) -> KeyLabel;

    /// A chain the signer approves transactions for.
    fn chain_id(&self) -> String;
}

/// Checks every promise of the signer port.
pub async fn check_signer(under_test: &mut dyn SignerUnderTest) -> Result<(), PortNotConforming> {
    let mut suite = Suite::new("signer");

    suite.record(
        "a_label_gives_a_listed_key",
        a_label_gives_a_listed_key(under_test).await,
    );
    suite.record(
        "an_unknown_label_is_key_not_found",
        an_unknown_label_is_key_not_found(under_test).await,
    );
    suite.record(
        "a_transaction_is_signed_over_the_sha256_of_its_sign_doc",
        a_transaction_is_signed_over_the_sha256_of_its_sign_doc(under_test).await,
    );
    suite.record(
        "a_signature_is_deterministic",
        a_signature_is_deterministic(under_test).await,
    );
    suite.record(
        "an_unknown_public_key_is_key_not_found",
        an_unknown_public_key_is_key_not_found(under_test).await,
    );

    suite.end()
}

fn sign_doc(chain_id: &str) -> SignDoc {
    SignDoc {
        body_bytes: b"conformance body".to_vec().into(),
        auth_info_bytes: b"conformance auth info".to_vec().into(),
        chain_id: chain_id.to_owned(),
        account_number: 7,
    }
}

fn approval_of(public_key: PublicKey, chain_id: &str) -> Approval {
    Approval::Transaction {
        public_key,
        chain_id: chain_id.to_owned(),
        sign_doc: sign_doc(chain_id),
    }
}

pub async fn a_label_gives_a_listed_key(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();

    let key = signer.key(&under_test.label()).await?;
    let keys = signer.keys().await?;

    expect_equal("the label of the key", &key.label, &under_test.label())?;
    expect(
        keys.contains(&key),
        "the list of keys holds the key of the label",
    )
}

pub async fn an_unknown_label_is_key_not_found(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let unknown = KeyLabel::parse("nobody-holds-this-label").expect("a valid label");

    match signer.key(&unknown).await {
        Ok(key) => Err(Broken::new(format!(
            "an unknown label gave the key {}",
            key.public_key
        ))),
        Err(failure) => expect_equal("the code", failure.code.as_str(), KEY_NOT_FOUND.code),
    }
}

pub async fn a_transaction_is_signed_over_the_sha256_of_its_sign_doc(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?;
    let chain_id = under_test.chain_id();

    let approved = signer
        .approve(approval_of(key.public_key, &chain_id))
        .await?;

    let verifying = VerifyingKey::from_sec1_bytes(key.public_key.as_bytes())
        .map_err(|error| Broken::new(format!("the public key is no secp256k1 key: {error}")))?;
    let signature = EcdsaSignature::from_slice(&approved.signature.0)
        .map_err(|error| Broken::new(format!("the signature is no r || s: {error}")))?;

    expect_equal("the approving key", approved.public_key, key.public_key)?;
    expect(
        signature.normalize_s() == signature,
        "the signature has a low s",
    )?;
    expect(
        verifying
            .verify(&sign_doc(&chain_id).encode_to_vec(), &signature)
            .is_ok(),
        "the signature verifies over the SHA-256 of the SignDoc",
    )
}

pub async fn a_signature_is_deterministic(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?;
    let chain_id = under_test.chain_id();

    let first = signer
        .approve(approval_of(key.public_key, &chain_id))
        .await?;
    let second = signer
        .approve(approval_of(key.public_key, &chain_id))
        .await?;

    expect_equal("the second signature", second.signature, first.signature)
}

pub async fn an_unknown_public_key_is_key_not_found(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let nobodys = PublicKey::parse_hex(NOBODYS_KEY).expect("the generator point is a key");

    match signer
        .approve(approval_of(nobodys, &under_test.chain_id()))
        .await
    {
        Ok(_) => Err(Broken::new("a key the signer does not hold approved")),
        Err(failure) => expect_equal("the code", failure.code.as_str(), KEY_NOT_FOUND.code),
    }
}
