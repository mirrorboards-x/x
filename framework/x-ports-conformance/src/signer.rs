//! The conformance suite of the signer port ([`x_ports::signer::Signer`], decision X-12): the
//! signature verifies with the public key over the SHA-256 of the `SignDoc`, has a low `s`, is
//! deterministic, an unknown key ends with `key_not_found`, a `SignDoc` that does not name
//! the approving key as its one signer in `SIGN_MODE_DIRECT` is `approval_invalid`, signed by
//! nobody, and the listing and the approval agree on both sides: for the suite's chain and for
//! another chain, an approval succeeds exactly when the key's listing ([`SignsFor`](x_ports::signer::SignsFor)) admits
//! that chain, and is `key_for_another_chain` otherwise. The suite's `SignDoc` is a real
//! transaction, as a signer that decodes and shows what it signs expects: a `TxBody` with one
//! `MsgSend` from the key's own address and an auth info with a fee.

use std::rc::Rc;

use async_trait::async_trait;
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, Fee, ModeInfo, SignDoc, SignerInfo, TxBody};
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use pbjson_types::Any;
use prost::{Message as _, Name as _};
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::failures::{APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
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

    /// A chain the signer approves transactions for, one the key's [`SignsFor`](x_ports::signer::SignsFor) admits.
    fn chain_id(&self) -> String;

    /// Another chain than [`SignerUnderTest::chain_id`], which the suite asks the key to approve
    /// for too: the approval must agree with whether the key's listing admits it.
    fn another_chain_id(&self) -> String;

    /// The chains of the networks of the kind `local` the signer knows: what
    /// [`SignsFor::LocalNetworks`](x_ports::signer::SignsFor::LocalNetworks) admits.
    fn local_chain_ids(&self) -> Vec<String>;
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
    suite.record(
        "a_sign_doc_that_does_not_name_the_key_alone_in_direct_mode_is_approval_invalid",
        a_sign_doc_that_does_not_name_the_key_alone_in_direct_mode_is_approval_invalid(under_test)
            .await,
    );
    suite.record(
        "an_approval_succeeds_exactly_for_a_chain_the_listing_admits",
        an_approval_succeeds_exactly_for_a_chain_the_listing_admits(under_test).await,
    );

    suite.end()
}

/// The signer info of `public_key` in `mode`.
fn signer_info(public_key: &PublicKey, mode: SignMode) -> SignerInfo {
    let key = PubKey {
        key: public_key.as_bytes().to_vec().into(),
    };

    SignerInfo {
        public_key: Some(Any {
            type_url: PubKey::type_url(),
            value: key.encode_to_vec().into(),
        }),
        mode_info: Some(ModeInfo {
            sum: Some(Sum::Single(Single { mode: mode as i32 })),
        }),
        sequence: 3,
    }
}

/// The denomination of the suite's amounts.
const DENOM: &str = "uakt";

fn coin(amount: &str) -> ChainCoin {
    ChainCoin {
        denom: DENOM.to_owned(),
        amount: amount.to_owned(),
    }
}

/// A `SignDoc` of the chain `chain_id` whose body sends 1 uakt from the address of `sender` to
/// nobody's, and whose auth info names `signer_infos` and pays 3750 uakt for 150000 gas.
fn sign_doc_with(sender: &PublicKey, chain_id: &str, signer_infos: Vec<SignerInfo>) -> SignDoc {
    let nobodys = PublicKey::parse_hex(NOBODYS_KEY).expect("the generator point is a key");
    let send = MsgSend {
        from_address: sender.address().to_string(),
        to_address: nobodys.address().to_string(),
        amount: vec![coin("1")],
    };
    let body = TxBody {
        messages: vec![Any {
            type_url: MsgSend::type_url(),
            value: send.encode_to_vec().into(),
        }],
        ..Default::default()
    };
    let auth_info = AuthInfo {
        signer_infos,
        fee: Some(Fee {
            amount: vec![coin("3750")],
            gas_limit: 150_000,
            ..Default::default()
        }),
        ..Default::default()
    };

    SignDoc {
        body_bytes: body.encode_to_vec().into(),
        auth_info_bytes: auth_info.encode_to_vec().into(),
        chain_id: chain_id.to_owned(),
        account_number: 7,
    }
}

/// A `SignDoc` of the chain `chain_id` that sends 1 uakt from the address of `public_key`,
/// signed by that key alone in `SIGN_MODE_DIRECT`: one a signer approves when it holds the key
/// and signs for the chain. A signer's own tests take it too.
pub fn sign_doc(public_key: &PublicKey, chain_id: &str) -> SignDoc {
    sign_doc_with(
        public_key,
        chain_id,
        vec![signer_info(public_key, SignMode::Direct)],
    )
}

fn approval_of(public_key: PublicKey, chain_id: &str) -> Approval {
    Approval::Transaction {
        public_key,
        sign_doc: sign_doc(&public_key, chain_id),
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
            .verify(
                &sign_doc(&key.public_key, &chain_id).encode_to_vec(),
                &signature,
            )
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

pub async fn a_sign_doc_that_does_not_name_the_key_alone_in_direct_mode_is_approval_invalid(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?;
    let chain_id = under_test.chain_id();
    let nobodys = PublicKey::parse_hex(NOBODYS_KEY).expect("the generator point is a key");
    let direct = |public_key: &PublicKey| signer_info(public_key, SignMode::Direct);

    let mut undecodable = sign_doc(&key.public_key, &chain_id);
    undecodable.auth_info_bytes = b"no auth info".to_vec().into();
    let cases = [
        ("an auth info that is no protobuf", undecodable),
        (
            "no signer",
            sign_doc_with(&key.public_key, &chain_id, Vec::new()),
        ),
        (
            "another key as the signer",
            sign_doc_with(&key.public_key, &chain_id, vec![direct(&nobodys)]),
        ),
        (
            "two signers, the key among them",
            sign_doc_with(
                &key.public_key,
                &chain_id,
                vec![direct(&key.public_key), direct(&nobodys)],
            ),
        ),
        (
            "the key in SIGN_MODE_LEGACY_AMINO_JSON",
            sign_doc_with(
                &key.public_key,
                &chain_id,
                vec![signer_info(&key.public_key, SignMode::LegacyAminoJson)],
            ),
        ),
    ];

    for (case, sign_doc) in cases {
        let approval = Approval::Transaction {
            public_key: key.public_key,
            sign_doc,
        };

        match signer.approve(approval).await {
            Ok(_) => return Err(Broken::new(format!("a SignDoc with {case} was signed"))),
            Err(failure) => expect_equal(
                &format!("the code for {case}"),
                failure.code.as_str(),
                APPROVAL_INVALID.code,
            )?,
        }
    }

    Ok(())
}

/// The listing says where the key signs, and the approval agrees on both sides: for the suite's
/// chain and for another one, the key approves exactly when its [`SignsFor`](x_ports::signer::SignsFor) admits the chain,
/// and refuses otherwise with `key_for_another_chain`. A listing wider than the approval, or
/// narrower, breaks the promise.
pub async fn an_approval_succeeds_exactly_for_a_chain_the_listing_admits(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?;
    let local_chain_ids = under_test.local_chain_ids();
    let chains = [under_test.chain_id(), under_test.another_chain_id()];
    expect(
        chains[0] != chains[1],
        "the suite's other chain is another chain than its own",
    )?;

    for chain_id in chains {
        let admitted = key
            .signs_for
            .admits_chain(&chain_id, local_chain_ids.contains(&chain_id));

        match (
            admitted,
            signer.approve(approval_of(key.public_key, &chain_id)).await,
        ) {
            (true, Ok(_)) => {}
            (true, Err(failure)) => {
                return Err(Broken::new(format!(
                    "a key listed as signing for {:?} refused {chain_id} with {}: {}",
                    key.signs_for, failure.code, failure.message
                )));
            }
            (false, Ok(_)) => {
                return Err(Broken::new(format!(
                    "a key listed as signing for {:?} approved for {chain_id}",
                    key.signs_for
                )));
            }
            (false, Err(failure)) => expect_equal(
                &format!("the code for {chain_id}"),
                failure.code.as_str(),
                KEY_FOR_ANOTHER_CHAIN.code,
            )?,
        }
    }

    Ok(())
}
