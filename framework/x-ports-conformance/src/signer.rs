//! The conformance suite of the signer port ([`x_ports::signer::Signer`], decisions X-12 and
//! X-28): the signature verifies with the public key over the SHA-256 of the `SignDoc`, has a low
//! `s`, is deterministic, an unknown key ends with `key_not_found`, an approval that does not
//! check ([`Approval::bytes_to_sign`]) is `approval_invalid` and signed by nobody, and the listing
//! and the approval agree on both sides: for the suite's chain and for another chain, an approval
//! succeeds exactly when the key's listing ([`SignsFor`](x_ports::signer::SignsFor)) admits that
//! chain, and is `key_for_another_chain` otherwise. A list of several keys is approved whole or
//! not at all: with a key the signer lacks, no signature comes back; with two keys it holds, a
//! signature of each, in the list's order, each over its own `SignDoc`. A signer of one key, e.g.
//! the file of one delegated key, lists that one key alone.
//!
//! The suite's `SignDoc` is a real transaction, as a signer that decodes and shows what it signs
//! expects. By default it is a `TxBody` with one `MsgSend` from each signer's own address and an
//! auth info with a fee; a signer that approves only some transactions, e.g. only a delegated
//! key's `MsgExec`, gives one it approves ([`SignerUnderTest::transaction`]).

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
use x_core::{Failure, KeyLabel, PublicKey};
use x_ports::signer::failures::{APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND};
use x_ports::signer::{Approval, Approved, Signer, TransactionSigner};

use crate::promises::{Broken, PortNotConforming, Suite, expect, expect_equal};

/// A public key no signer of a test holds: the secp256k1 generator point.
const NOBODYS_KEY: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

/// The account number of the first signer of the suite's transactions; each next signer's is
/// one more.
const FIRST_ACCOUNT_NUMBER: u64 = 7;

/// A transaction the suite asks a signer to approve, before its signers: its body and its fee.
/// The suite puts the signers into the auth info.
#[derive(Debug, Clone, PartialEq)]
pub struct SuiteTransaction {
    pub body: TxBody,
    pub fee: Fee,
}

impl SuiteTransaction {
    /// The suite's default transaction of `signers`: one `MsgSend` of 1 uakt from each
    /// signer's address to nobody's, and 3750 uakt of fee for 150000 gas.
    pub fn sending_from(signers: &[PublicKey]) -> Self {
        let nobodys = nobodys_key();
        let messages = signers
            .iter()
            .map(|signer| {
                let send = MsgSend {
                    from_address: signer.address().to_string(),
                    to_address: nobodys.address().to_string(),
                    amount: vec![coin("1")],
                };

                Any {
                    type_url: MsgSend::type_url(),
                    value: send.encode_to_vec().into(),
                }
            })
            .collect();

        Self {
            body: TxBody {
                messages,
                ..Default::default()
            },
            fee: Fee {
                amount: vec![coin("3750")],
                gas_limit: 150_000,
                ..Default::default()
            },
        }
    }
}

/// What the suite needs of a signer implementation.
#[async_trait(?Send)]
pub trait SignerUnderTest {
    /// A fresh signer that holds the key [`SignerUnderTest::label`].
    fn signer(&mut self) -> Rc<dyn Signer>;

    /// The label of a key the signer holds.
    fn label(&self) -> KeyLabel;

    /// The label of a second key the signer holds, which signs for
    /// [`SignerUnderTest::chain_id`] too, for the promise that a list of two keys gets a signature
    /// of each; `None` for a signer of one key, whose list of keys must then hold that key alone.
    fn second_label(&self) -> Option<KeyLabel>;

    /// A chain the signer approves transactions for, one the key's [`SignsFor`](x_ports::signer::SignsFor) admits.
    fn chain_id(&self) -> String;

    /// Another chain than [`SignerUnderTest::chain_id`], which the suite asks the key to approve
    /// for too: the approval must agree with whether the key's listing admits it.
    fn another_chain_id(&self) -> String;

    /// The chains of the networks of the kind `local` the signer knows: what
    /// [`SignsFor::LocalNetworks`](x_ports::signer::SignsFor::LocalNetworks) admits.
    fn local_chain_ids(&self) -> Vec<String>;

    /// The transaction the suite asks `signers` to approve, in their order. The default, which
    /// every signer that approves any transaction approves, is
    /// [`SuiteTransaction::sending_from`]; a signer that approves only some transactions gives
    /// one it approves.
    fn transaction(&self, signers: &[PublicKey]) -> SuiteTransaction {
        SuiteTransaction::sending_from(signers)
    }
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
        "an_approval_that_does_not_check_is_approval_invalid",
        an_approval_that_does_not_check_is_approval_invalid(under_test).await,
    );
    suite.record(
        "an_approval_succeeds_exactly_for_a_chain_the_listing_admits",
        an_approval_succeeds_exactly_for_a_chain_the_listing_admits(under_test).await,
    );
    suite.record(
        "a_list_with_a_key_the_signer_lacks_gets_no_signature",
        a_list_with_a_key_the_signer_lacks_gets_no_signature(under_test).await,
    );
    suite.record(
        "a_list_of_two_keys_gets_a_signature_of_each_in_its_order",
        a_list_of_two_keys_gets_a_signature_of_each_in_its_order(under_test).await,
    );

    suite.end()
}

fn nobodys_key() -> PublicKey {
    PublicKey::parse_hex(NOBODYS_KEY).expect("the generator point is a key")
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

/// The `SignDoc` of `transaction` for the chain `chain_id` whose auth info names `signer_infos`,
/// with the account number `account_number`.
fn sign_doc_of(
    transaction: &SuiteTransaction,
    chain_id: &str,
    signer_infos: Vec<SignerInfo>,
    account_number: u64,
) -> SignDoc {
    let auth_info = AuthInfo {
        signer_infos,
        fee: Some(transaction.fee.clone()),
        ..Default::default()
    };

    SignDoc {
        body_bytes: transaction.body.encode_to_vec().into(),
        auth_info_bytes: auth_info.encode_to_vec().into(),
        chain_id: chain_id.to_owned(),
        account_number,
    }
}

/// The approval of `transaction` for the chain `chain_id` by `signers`, in their order, each a
/// signer of the auth info in `SIGN_MODE_DIRECT`, each `SignDoc` with the account number of its
/// place. A signer's own tests take it too, for a transaction of their own.
pub fn approval_of(
    transaction: &SuiteTransaction,
    signers: &[PublicKey],
    chain_id: &str,
) -> Approval {
    let signer_infos: Vec<SignerInfo> = signers
        .iter()
        .map(|signer| signer_info(signer, SignMode::Direct))
        .collect();

    Approval::Transaction {
        signers: signers
            .iter()
            .zip(FIRST_ACCOUNT_NUMBER..)
            .map(|(public_key, account_number)| TransactionSigner {
                public_key: *public_key,
                sign_doc: sign_doc_of(transaction, chain_id, signer_infos.clone(), account_number),
            })
            .collect(),
    }
}

/// A `SignDoc` of the chain `chain_id` that sends 1 uakt from the address of `public_key`,
/// signed by that key alone in `SIGN_MODE_DIRECT`: one a signer approves when it holds the key
/// and signs for the chain. A signer's own tests take it too.
pub fn sign_doc(public_key: &PublicKey, chain_id: &str) -> SignDoc {
    sign_doc_of(
        &SuiteTransaction::sending_from(&[*public_key]),
        chain_id,
        vec![signer_info(public_key, SignMode::Direct)],
        FIRST_ACCOUNT_NUMBER,
    )
}

/// The approval of the suite's default transaction ([`SuiteTransaction::sending_from`]) by
/// `signers`, in their order, for the chain `chain_id`: the first signer's `SignDoc` is
/// [`sign_doc`]'s when it signs alone. A signer's own tests take it too.
pub fn approval(signers: &[PublicKey], chain_id: &str) -> Approval {
    approval_of(&SuiteTransaction::sending_from(signers), signers, chain_id)
}

/// The approval of `signers`' transaction of the signer under test, for its chain.
fn approval_under_test(under_test: &dyn SignerUnderTest, signers: &[PublicKey]) -> Approval {
    approval_of(
        &under_test.transaction(signers),
        signers,
        &under_test.chain_id(),
    )
}

/// Broken unless `approved` holds one signature of each of `asked`, in their order, each low `s`
/// and verifying with its key over the SHA-256 of its own `SignDoc` in `approval`.
fn expect_signatures(approval: &Approval, approved: &Approved) -> Result<(), Broken> {
    let Approval::Transaction { signers } = approval;
    let given: Vec<PublicKey> = approved
        .signatures
        .iter()
        .map(|signed| signed.public_key)
        .collect();
    let asked: Vec<PublicKey> = signers.iter().map(|signer| signer.public_key).collect();
    expect_equal("the keys of the signatures, in order", given, asked)?;

    for (signer, signed) in signers.iter().zip(&approved.signatures) {
        let verifying = VerifyingKey::from_sec1_bytes(signer.public_key.as_bytes())
            .map_err(|error| Broken::new(format!("the public key is no secp256k1 key: {error}")))?;
        let signature = EcdsaSignature::from_slice(&signed.signature.0)
            .map_err(|error| Broken::new(format!("the signature is no r || s: {error}")))?;

        expect(
            signature.normalize_s() == signature,
            "every signature has a low s",
        )?;
        expect(
            verifying
                .verify(&signer.sign_doc.encode_to_vec(), &signature)
                .is_ok(),
            "every signature verifies over the SHA-256 of its own SignDoc",
        )?;
    }

    Ok(())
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
    let approval = approval_under_test(under_test, &[key.public_key]);

    let approved = signer.approve(approval.clone()).await?;

    expect_signatures(&approval, &approved)
}

pub async fn a_signature_is_deterministic(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?;
    let approval = approval_under_test(under_test, &[key.public_key]);

    let first = signer.approve(approval.clone()).await?;
    let second = signer.approve(approval).await?;

    expect_equal("the second signature", second, first)
}

pub async fn an_unknown_public_key_is_key_not_found(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let approval = approval_under_test(under_test, &[nobodys_key()]);

    match signer.approve(approval).await {
        Ok(_) => Err(Broken::new("a key the signer does not hold approved")),
        Err(failure) => expect_equal("the code", failure.code.as_str(), KEY_NOT_FOUND.code),
    }
}

/// Every rule of [`Approval::bytes_to_sign`]: each approval that breaks one is `approval_invalid`,
/// checked before the signer looks for a key, so a list that names a key the signer lacks besides
/// is `approval_invalid` too.
pub async fn an_approval_that_does_not_check_is_approval_invalid(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?.public_key;
    let nobodys = nobodys_key();
    let chain_id = under_test.chain_id();
    let transaction = under_test.transaction(&[key]);
    let alone = |sign_doc: SignDoc| Approval::Transaction {
        signers: vec![TransactionSigner {
            public_key: key,
            sign_doc,
        }],
    };
    let with_nobody = |change: &dyn Fn(&mut SignDoc)| {
        let Approval::Transaction { mut signers } = approval_of(
            &under_test.transaction(&[key, nobodys]),
            &[key, nobodys],
            &chain_id,
        );
        change(&mut signers[1].sign_doc);

        Approval::Transaction { signers }
    };

    let mut undecodable = sign_doc_of(
        &transaction,
        &chain_id,
        vec![signer_info(&key, SignMode::Direct)],
        FIRST_ACCOUNT_NUMBER,
    );
    undecodable.auth_info_bytes = b"no auth info".to_vec().into();
    let Approval::Transaction { signers: once } = approval_under_test(under_test, &[key]);
    let cases = [
        (
            "no signer",
            Approval::Transaction {
                signers: Vec::new(),
            },
        ),
        (
            "the key twice",
            Approval::Transaction {
                signers: [once.clone(), once].concat(),
            },
        ),
        (
            "SignDocs of another body",
            with_nobody(&|sign_doc| sign_doc.body_bytes = TxBody::default().encode_to_vec().into()),
        ),
        (
            "SignDocs of another auth info",
            with_nobody(&|sign_doc| {
                sign_doc.auth_info_bytes = AuthInfo::default().encode_to_vec().into();
            }),
        ),
        (
            "SignDocs of another chain",
            with_nobody(&|sign_doc| sign_doc.chain_id = under_test.another_chain_id()),
        ),
        ("an auth info that is no protobuf", alone(undecodable)),
        (
            "an auth info without the key",
            alone(sign_doc_of(
                &transaction,
                &chain_id,
                vec![signer_info(&nobodys, SignMode::Direct)],
                FIRST_ACCOUNT_NUMBER,
            )),
        ),
        (
            "the key in SIGN_MODE_LEGACY_AMINO_JSON",
            alone(sign_doc_of(
                &transaction,
                &chain_id,
                vec![signer_info(&key, SignMode::LegacyAminoJson)],
                FIRST_ACCOUNT_NUMBER,
            )),
        ),
    ];

    for (case, approval) in cases {
        match signer.approve(approval).await {
            Ok(_) => return Err(Broken::new(format!("an approval with {case} was signed"))),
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
        let approval = approval_of(
            &under_test.transaction(&[key.public_key]),
            &[key.public_key],
            &chain_id,
        );

        match (admitted, signer.approve(approval).await) {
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

/// A list of the key and a key the signer lacks, both signers of a transaction that checks, gets
/// no signature at all, in either order: `key_not_found`.
pub async fn a_list_with_a_key_the_signer_lacks_gets_no_signature(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let key = signer.key(&under_test.label()).await?.public_key;

    for signers in [[key, nobodys_key()], [nobodys_key(), key]] {
        let outcome: Result<Approved, Failure> = signer
            .approve(approval_under_test(under_test, &signers))
            .await;

        match outcome {
            Ok(approved) => {
                return Err(Broken::new(format!(
                    "a list with a key the signer lacks got {} signatures",
                    approved.signatures.len()
                )));
            }
            Err(failure) => expect_equal(
                "the code of a list with a key the signer lacks",
                failure.code.as_str(),
                KEY_NOT_FOUND.code,
            )?,
        }
    }

    Ok(())
}

/// A list of two keys the signer holds ([`SignerUnderTest::label`] and
/// [`SignerUnderTest::second_label`]) gets a signature of each, in the list's order, each over its
/// own `SignDoc`, whichever key comes first. A signer of one key has no second: its list of keys
/// holds that key alone, so no list of two of its keys exists.
pub async fn a_list_of_two_keys_gets_a_signature_of_each_in_its_order(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let first = signer.key(&under_test.label()).await?.public_key;
    let Some(second_label) = under_test.second_label() else {
        let keys: Vec<PublicKey> = signer
            .keys()
            .await?
            .iter()
            .map(|key| key.public_key)
            .collect();

        return expect_equal("the keys of a signer of one key", keys, vec![first]);
    };
    let second = signer.key(&second_label).await?.public_key;
    expect(first != second, "the second key is another key")?;

    for signers in [[first, second], [second, first]] {
        let approval = approval_under_test(under_test, &signers);
        let approved = signer.approve(approval.clone()).await?;

        expect_signatures(&approval, &approved)?;
    }

    Ok(())
}
