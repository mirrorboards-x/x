//! What the tests of the vault's signer share: a runtime of one thread, as the terminal's, and
//! the check of a signature as the chain checks it.

#![allow(dead_code)]

use std::future::Future;
use std::time::Duration;

use aura_chain_sdk::aura::service::v1::{MsgCreateService, MsgDeleteService};
use aura_chain_sdk::aura::xs3::v1::{
    MsgRotateBucketKey, OwnerEpochKey, WrappedKey as ChainWrapped,
};
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use aura_chain_sdk::cosmos::tx::v1beta1::{Fee, TxBody};
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::PublicKey;
use x_ports::data_keys::BucketId;
use x_ports::signer::bucket_keys::{EpochRecord, WrappedKey};
use x_ports::signer::{BucketOpening, Signature, Signer};
use x_ports_conformance::signer::{OpeningCase, SuiteTransaction, approval_of, sign_doc};
use x_ports_substitute::signer::StubKeyCheck;
use x_ports_xvault::XvaultSigner;
use xvault_client::{
    BucketEpoch, BucketKeyRequest, BucketRecipient, BucketRotation, EncryptionHolder, NewKey,
    RecipientKey,
};
use xvault_host_test::{TEST_IDENTITY, TestKey, TestVault};

/// A chain the test vault's keys were not made for.
pub const ANOTHER_CHAIN: &str = "aura-1";

/// A public key no signer of a test holds: the secp256k1 generator point.
pub const NOBODYS_KEY: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

/// Runs `future` on a runtime of one thread, as the terminal runs a call.
pub fn run<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime of one thread")
        .block_on(future)
}

/// The public key of a key of the test vault.
pub fn vault_key(key: &TestKey) -> PublicKey {
    PublicKey::from_bytes(&key.public_key).expect("the test vault's key is a public key")
}

/// Whether `signature` verifies with `public_key` over the SHA-256 of the suite's `SignDoc` of
/// `public_key` on `chain_id`.
pub fn verifies(public_key: &PublicKey, chain_id: &str, signature: &Signature) -> bool {
    verifies_over(
        public_key,
        &sign_doc(public_key, chain_id).encode_to_vec(),
        signature,
    )
}

/// Whether `signature` verifies with `public_key` over the SHA-256 of `bytes`, a `SignDoc`'s.
pub fn verifies_over(public_key: &PublicKey, bytes: &[u8], signature: &Signature) -> bool {
    let verifying = VerifyingKey::from_sec1_bytes(public_key.as_bytes()).expect("a key");
    let Ok(signature) = EcdsaSignature::from_slice(&signature.0) else {
        return false;
    };

    verifying.verify(bytes, &signature).is_ok()
}

/// What `look` finds within five seconds, looking every 20 ms: the vault's daemon writes a
/// receipt on its own thread.
pub fn eventually<T>(look: impl Fn() -> Option<T>) -> Option<T> {
    for _ in 0..250 {
        if let Some(found) = look() {
            return Some(found);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// The bucket of the test vault's opening.
pub const BUCKET: u64 = 42;

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hex"))
        .collect()
}

fn chain_wrapped(wrapped: &[xvault_client::BucketWrappedKey]) -> Vec<ChainWrapped> {
    wrapped
        .iter()
        .map(|wrapped| ChainWrapped {
            enc: wrapped.enc.to_vec().into(),
            ciphertext: wrapped.ciphertext.to_vec().into(),
            tag: wrapped.tag.to_vec().into(),
        })
        .collect()
}

/// The vault's active key signs the rotation `rotation` as x puts it on the chain, through x's
/// own signer.
fn sign_rotation(vault: &TestVault, rotation: &BucketRotation) {
    let active = vault_key(vault.active_key());
    let message = MsgRotateBucketKey {
        signer: active.address().to_string(),
        bucket_id: rotation.bucket_id,
        expected_epoch: rotation.epoch - 1,
        owner_key: Some(OwnerEpochKey {
            key_check: rotation.key_check.to_vec().into(),
            previous: rotation.previous.clone().into(),
            previous_epoch: rotation.previous_epoch,
            wrapped_keys: chain_wrapped(&rotation.wrapped_keys),
        }),
    };
    let transaction = SuiteTransaction {
        body: aura_chain_sdk::cosmos::tx::v1beta1::TxBody {
            messages: vec![Any {
                type_url: MsgRotateBucketKey::type_url(),
                value: prost::Message::encode_to_vec(&message).into(),
            }],
            ..Default::default()
        },
        ..SuiteTransaction::sending_from(&[active])
    };
    let signer = XvaultSigner::new(vault.client());

    run(signer.approve(approval_of(&transaction, &[active], vault.chain_id())))
        .expect("the vault signs its own rotation");
}

/// An opening of a bucket `custody: owner` whose first two epochs the test vault made, each wrapped
/// for the vault's own encryption key of its identity and signed, as x reads them from the chain:
/// the vault opens it (decision XV-54), and its keys are confirmed by [`StubKeyCheck`].
pub fn vault_opening(vault: &TestVault) -> OpeningCase {
    let client = vault.client();
    let added = run(client.add_key(
        xvault_host_test::TEST_IDENTITY,
        &NewKey::Encryption {
            holder: EncryptionHolder::Person,
            require_tee: true,
        },
        None,
    ))
    .expect("the vault makes an encryption key");
    let public_key: [u8; 32] =
        hex_bytes(&added.encryption_key.expect("an encryption key").public_key)
            .try_into()
            .expect("32 bytes");
    let request = BucketKeyRequest {
        identity: xvault_host_test::TEST_IDENTITY.to_owned(),
        bucket_id: BUCKET,
        require_tee: true,
        recipients: vec![BucketRecipient {
            identity: xvault_host_test::TEST_IDENTITY.to_owned(),
            identity_id: 12,
            control_epoch: 1,
            assisted: false,
            encryption_key: Some(RecipientKey {
                public_key,
                require_tee: true,
                valid: true,
            }),
        }],
    };

    let first = run(client.rotate_bucket_key(&request, 1, None)).expect("epoch 1");
    sign_rotation(vault, &first);
    let opened = BucketEpoch {
        epoch: first.epoch,
        key_check: first.key_check,
        wrapped_keys: first.wrapped_keys.clone(),
    };
    let second = run(client.rotate_bucket_key(&request, 2, Some(&opened))).expect("epoch 2");
    sign_rotation(vault, &second);

    let record = |rotation: &BucketRotation| EpochRecord {
        epoch: rotation.epoch,
        key_check: rotation.key_check,
        previous_epoch: rotation.previous_epoch,
        previous: rotation.previous.clone(),
    };
    OpeningCase {
        opening: BucketOpening {
            chain_id: vault.chain_id().to_owned(),
            bucket: BucketId::new(BUCKET),
            records: vec![record(&first), record(&second)],
            wrapped_keys: second
                .wrapped_keys
                .iter()
                .map(|wrapped| WrappedKey {
                    enc: wrapped.enc,
                    ciphertext: wrapped.ciphertext,
                    tag: wrapped.tag,
                })
                .collect(),
        },
        check: std::rc::Rc::new(StubKeyCheck),
        epochs: vec![2, 1],
    }
}

/// The label of the test's delegated key.
pub const DELEGATED: &str = "ci-demo";

/// The type its scope holds.
pub fn in_scope() -> String {
    MsgCreateService::type_url()
}

/// The public key of the signing key `key add` answered: it answers a signing key or, for an
/// identity's encryption key, an `encryption_key` instead, which a delegated key never is.
pub fn public_key_of(added: &xvault_client::KeyAdded) -> PublicKey {
    match &added.key {
        Some(key) => PublicKey::parse_hex(&key.public_key).unwrap(),
        None => panic!("key add answered no signing key: {added:?}"),
    }
}

/// The test vault with the delegated key [`DELEGATED`] of its identity, whose scope is
/// [`in_scope`], made after the window types the guardian's secret (XV-58); its public key.
pub fn vault_with_a_delegated_key() -> (TestVault, PublicKey) {
    let vault = TestVault::start().unwrap();
    let added = run(vault.client().add_key(
        TEST_IDENTITY,
        &NewKey::Delegated {
            label: DELEGATED.to_owned(),
            messages: vec![in_scope()],
            hosting_exec_messages: Vec::new(),
            mesh: None,
        },
        None,
    ))
    .unwrap();
    let delegated = public_key_of(&added);
    vault.window().take_shown();

    (vault, delegated)
}

pub fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

pub fn create_service(signer: &PublicKey) -> Any {
    any_of(&MsgCreateService {
        signer: signer.address().to_string(),
        name: "billing".to_owned(),
        kind: "xmcp".to_owned(),
        capabilities_hash: vec![0xcd; 32].into(),
        sealed: false,
    })
}

pub fn delete_service(signer: &PublicKey) -> Any {
    any_of(&MsgDeleteService {
        signer: signer.address().to_string(),
        service_id: 1,
    })
}

pub fn exec(grantee: &PublicKey, messages: Vec<Any>) -> Any {
    any_of(&MsgExec {
        grantee: grantee.address().to_string(),
        msgs: messages,
    })
}

/// The transaction of `messages` whose fee `granter`'s allowance pays, when there is one.
pub fn transaction(messages: Vec<Any>, granter: Option<&PublicKey>) -> SuiteTransaction {
    SuiteTransaction {
        body: TxBody {
            messages,
            ..Default::default()
        },
        fee: Fee {
            amount: vec![Coin {
                denom: "uakt".to_owned(),
                amount: "3750".to_owned(),
            }],
            gas_limit: 150_000,
            granter: granter.map_or_else(String::new, |key| key.address().to_string()),
            ..Default::default()
        },
    }
}
