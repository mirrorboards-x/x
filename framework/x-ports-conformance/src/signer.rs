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
//!
//! The opening of an owner bucket's epoch keys ([`Signer::open_bucket_keys`], decision X-12) is a
//! call of its own, with its own list of codes ([`OPEN_BUCKET_KEYS`]): every code a signer ends
//! with is on it. The suite opens through the framework's function [`open_bucket_keys`], which
//! checks the opening and the answer. An opening that does not check ([`BucketOpening::check`])
//! is `approval_invalid` before the signer is asked. A signer that opens
//! ([`SignerUnderTest::opening`]) gives the key of each epoch of the case, each confirmed by the
//! case's key check; refuses records whose `key_check` the key does not match with
//! `approval_invalid`; refuses, once it answered, keys the caller's check does not confirm with
//! `answer_unreadable`; and refuses a bucket of another chain than the key's with
//! `key_for_another_chain`. A signer that opens nothing refuses a well-formed opening with
//! `key_not_found`.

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
use x_ports::data_keys::{BucketId, DataKey, DataKeyId};
use x_ports::signer::bucket_keys::{EpochRecord, MAX_WRAPPED_KEYS, PREVIOUS_LENGTH, WrappedKey};
use x_ports::signer::failures::{
    ANSWER_UNREADABLE, APPROVAL_INVALID, KEY_FOR_ANOTHER_CHAIN, KEY_NOT_FOUND, OPEN_BUCKET_KEYS,
};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyCheck, Signer, TransactionSigner, open_bucket_keys,
};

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

/// An opening a signer opens, with the key check that confirms what it gives.
#[derive(Clone)]
pub struct OpeningCase {
    /// The opening: the chain is the one the signer's key that opens is of, so a signer that
    /// binds its keys to a chain opens it.
    pub opening: BucketOpening,
    /// Confirms the key of each epoch of the opening, as the format of XS3 will.
    pub check: Rc<dyn KeyCheck>,
    /// The epochs the signer gives keys of, from the current down.
    pub epochs: Vec<u64>,
}

/// A key check that confirms no key.
struct ConfirmsNothing;

impl KeyCheck for ConfirmsNothing {
    fn confirms(&self, _: &str, _: DataKeyId, _: &DataKey, _: &[u8; 32]) -> bool {
        false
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

    /// An opening the signer opens, with what it must give; `None` for a signer that opens no
    /// key (the localnet keys, a delegated key's file), which refuses every well-formed opening
    /// with `key_not_found`.
    fn opening(&mut self) -> Option<OpeningCase> {
        None
    }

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
    suite.record(
        "an_opening_that_does_not_check_is_approval_invalid",
        an_opening_that_does_not_check_is_approval_invalid(under_test).await,
    );
    suite.record(
        "a_signer_that_opens_nothing_refuses_an_opening_with_key_not_found",
        a_signer_that_opens_nothing_refuses_an_opening_with_key_not_found(under_test).await,
    );
    suite.record(
        "an_opening_gives_the_key_of_each_epoch_its_key_check_confirms",
        an_opening_gives_the_key_of_each_epoch_its_key_check_confirms(under_test).await,
    );
    suite.record(
        "a_key_its_key_check_does_not_confirm_is_refused_with_the_code_of_who_found_it",
        a_key_its_key_check_does_not_confirm_is_refused_with_the_code_of_who_found_it(under_test)
            .await,
    );
    suite.record(
        "the_chain_of_the_opening_key_is_the_chain_of_the_bucket",
        the_chain_of_the_opening_key_is_the_chain_of_the_bucket(under_test).await,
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

/// A well-formed opening of bucket 42 on `chain_id`, for a signer that opens nothing: epochs 1
/// and 2, the second linked to the first.
fn generic_opening(chain_id: &str) -> BucketOpening {
    BucketOpening {
        chain_id: chain_id.to_owned(),
        bucket: BucketId::new(42),
        records: vec![
            EpochRecord {
                epoch: 1,
                key_check: [1; 32],
                previous_epoch: 0,
                previous: Vec::new(),
            },
            EpochRecord {
                epoch: 2,
                key_check: [2; 32],
                previous_epoch: 1,
                previous: vec![7; PREVIOUS_LENGTH],
            },
        ],
        wrapped_keys: vec![WrappedKey {
            enc: [3; 32],
            ciphertext: [4; 48],
            tag: [5; 16],
        }],
    }
}

/// Broken unless `outcome` is a refusal with `code`, which is on the list of an opening's codes.
fn expect_opening_refusal<T>(
    what: &str,
    outcome: Result<T, Failure>,
    code: &str,
) -> Result<(), Broken> {
    match outcome {
        Ok(_) => Err(Broken::new(format!("{what} was opened"))),
        Err(failure) => {
            expect(
                OPEN_BUCKET_KEYS
                    .iter()
                    .any(|listed| listed.code == failure.code),
                &format!(
                    "the code `{}` of an opening is on the list of codes of an opening",
                    failure.code
                ),
            )?;

            expect_equal(&format!("the code for {what}"), failure.code.as_str(), code)
        }
    }
}

/// Every rule of [`BucketOpening::check`]: each opening that breaks one is `approval_invalid`,
/// checked before the signer looks for a key.
pub async fn an_opening_that_does_not_check_is_approval_invalid(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let signer = under_test.signer();
    let chain_id = under_test.chain_id();
    let (opening, check): (BucketOpening, Rc<dyn KeyCheck>) = match under_test.opening() {
        Some(case) => (case.opening, case.check),
        None => (generic_opening(&chain_id), Rc::new(ConfirmsNothing)),
    };
    let current = opening
        .records
        .iter()
        .max_by_key(|record| record.epoch)
        .expect("the case has a record")
        .epoch;
    let changing = |change: &dyn Fn(&mut BucketOpening)| {
        let mut changed = opening.clone();
        change(&mut changed);

        changed
    };
    let linked = |change: &dyn Fn(&mut EpochRecord)| {
        changing(&|opening| {
            let record = opening
                .records
                .iter_mut()
                .find(|record| record.epoch > 1)
                .expect("the case has a linked record");
            change(record);
        })
    };
    let cases = [
        ("no chain", changing(&|opening| opening.chain_id.clear())),
        ("no record", changing(&|opening| opening.records.clear())),
        (
            "no wrapped key",
            changing(&|opening| opening.wrapped_keys.clear()),
        ),
        (
            "a record of epoch 0",
            changing(&|opening| opening.records[0].epoch = 0),
        ),
        (
            "two records of one epoch",
            changing(&|opening| {
                let twin = opening.records[0].clone();
                opening.records.push(twin);
            }),
        ),
        (
            "a link in epoch 1",
            changing(&|opening| {
                opening.records[0].previous_epoch = 1;
                opening.records[0].previous = vec![7; PREVIOUS_LENGTH];
            }),
        ),
        (
            "a previous epoch alone in epoch 1",
            changing(&|opening| opening.records[0].previous_epoch = 1),
        ),
        (
            "a previous alone in epoch 1",
            changing(&|opening| opening.records[0].previous = vec![7; PREVIOUS_LENGTH]),
        ),
        (
            "a link too short",
            linked(&|record| record.previous.truncate(PREVIOUS_LENGTH - 1)),
        ),
        ("a link too long", linked(&|record| record.previous.push(0))),
        ("no link", linked(&|record| record.previous.clear())),
        (
            "a link to the epoch itself",
            linked(&|record| record.previous_epoch = record.epoch),
        ),
        (
            "a link to epoch 0",
            linked(&|record| record.previous_epoch = 0),
        ),
        (
            "a link to a higher epoch",
            linked(&|record| record.previous_epoch = current + 1),
        ),
        (
            "a link to a lower epoch without a record",
            changing(&|opening| opening.records.retain(|record| record.epoch != 1)),
        ),
        (
            "more wrapped keys than an opening holds",
            changing(&|opening| {
                opening.wrapped_keys = vec![opening.wrapped_keys[0]; MAX_WRAPPED_KEYS + 1];
            }),
        ),
    ];

    for (case, opening) in cases {
        expect_opening_refusal(
            &format!("an opening with {case}"),
            open_bucket_keys(signer.as_ref(), &opening, check.as_ref()).await,
            APPROVAL_INVALID.code,
        )?;
    }

    Ok(())
}

/// A signer that opens nothing ([`SignerUnderTest::opening`] is `None`) refuses a well-formed
/// opening with `key_not_found`; a signer that opens has nothing to show here.
pub async fn a_signer_that_opens_nothing_refuses_an_opening_with_key_not_found(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    if under_test.opening().is_some() {
        return Ok(());
    }
    let signer = under_test.signer();
    let opening = generic_opening(&under_test.chain_id());

    expect_opening_refusal(
        "a well-formed opening by a signer that opens nothing",
        open_bucket_keys(signer.as_ref(), &opening, &ConfirmsNothing).await,
        KEY_NOT_FOUND.code,
    )
}

/// The signer gives the key of each epoch of the case, from the current down, each of the
/// bucket's chain, and each confirmed by the case's key check.
pub async fn an_opening_gives_the_key_of_each_epoch_its_key_check_confirms(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let Some(case) = under_test.opening() else {
        return Ok(());
    };
    let signer = under_test.signer();

    let opened = open_bucket_keys(signer.as_ref(), &case.opening, case.check.as_ref()).await?;

    expect_equal(
        "the chain of the keys",
        opened.chain_id(),
        case.opening.chain_id.as_str(),
    )?;
    expect_equal(
        "the bucket of the keys",
        opened.bucket(),
        case.opening.bucket,
    )?;
    let epochs: Vec<u64> = opened.keys().iter().map(|key| key.epoch.get()).collect();
    expect_equal(
        "the epochs of the keys, from the current down",
        epochs,
        case.epochs.clone(),
    )?;
    for key in opened.keys() {
        let record = case
            .opening
            .records
            .iter()
            .find(|record| record.epoch == key.epoch.get())
            .ok_or_else(|| Broken::new(format!("epoch {} is no record's", key.epoch)))?;
        expect(
            case.check.confirms(
                &case.opening.chain_id,
                DataKeyId::new(case.opening.bucket, key.epoch),
                &key.key,
                &record.key_check,
            ),
            "every key is the one its record's key check confirms",
        )?;
    }

    Ok(())
}

/// A key its record's `key_check` does not confirm is never given. Records that hold another
/// key check than the current key's are `approval_invalid`, as the signer finds it before it
/// answers; and once it answered, keys the caller's check confirms nothing of are
/// `answer_unreadable`.
pub async fn a_key_its_key_check_does_not_confirm_is_refused_with_the_code_of_who_found_it(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let Some(case) = under_test.opening() else {
        return Ok(());
    };
    let signer = under_test.signer();
    let mut altered = case.opening.clone();
    for record in &mut altered.records {
        record.key_check[0] ^= 1;
    }

    expect_opening_refusal(
        "keys whose records hold another key check",
        open_bucket_keys(signer.as_ref(), &altered, case.check.as_ref()).await,
        APPROVAL_INVALID.code,
    )?;

    expect_opening_refusal(
        "keys that the caller's key check does not confirm",
        open_bucket_keys(signer.as_ref(), &case.opening, &ConfirmsNothing).await,
        ANSWER_UNREADABLE.code,
    )
}

/// The chain of the key that opened must be the bucket's: the same opening of a bucket of
/// another chain is `key_for_another_chain`, and nothing is given.
pub async fn the_chain_of_the_opening_key_is_the_chain_of_the_bucket(
    under_test: &mut dyn SignerUnderTest,
) -> Result<(), Broken> {
    let Some(case) = under_test.opening() else {
        return Ok(());
    };
    let signer = under_test.signer();
    let mut elsewhere = case.opening.clone();
    elsewhere.chain_id = under_test.another_chain_id();
    expect(
        elsewhere.chain_id != case.opening.chain_id,
        "the suite's other chain is another chain than the case's",
    )?;

    expect_opening_refusal(
        "a bucket of another chain than the key's",
        open_bucket_keys(signer.as_ref(), &elsewhere, case.check.as_ref()).await,
        KEY_FOR_ANOTHER_CHAIN.code,
    )
}
