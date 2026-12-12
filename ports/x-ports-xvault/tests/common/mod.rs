//! What the tests of the vault's signer share: a runtime of one thread, as the terminal's, and
//! the check of a signature as the chain checks it.

#![allow(dead_code)]

use std::future::Future;
use std::time::Duration;

use aura_chain_sdk::aura::xs3::v1::{
    MsgRotateBucketKey, OwnerEpochKey, WrappedKey as ChainWrapped,
};
use k256::ecdsa::signature::Verifier as _;
use k256::ecdsa::{Signature as EcdsaSignature, VerifyingKey};
use pbjson_types::Any;
use prost::Message as _;
use prost::Name as _;
use x_core::PublicKey;
use x_ports::data_keys::{BucketId, DataKey, DataKeyId};
use x_ports::signer::bucket_keys::{EpochRecord, WrappedKey};
use x_ports::signer::{BucketOpening, KeyCheck, Signature, Signer};
use x_ports_conformance::signer::{OpeningCase, SuiteTransaction, approval_of, sign_doc};
use x_ports_xvault::XvaultSigner;
use xvault_client::{
    BucketEpoch, BucketKeyRequest, BucketRecipient, BucketRotation, EncryptionHolder, NewKey,
    RecipientKey,
};
use xvault_host_test::{TestKey, TestVault};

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

/// The key check of an epoch key as the vault computes it, which stands in for the format of XS3
/// (xs3-spec XS-54) until `xs3-format` exists.
pub struct VaultKeyCheck;

impl KeyCheck for VaultKeyCheck {
    fn confirms(&self, chain_id: &str, id: DataKeyId, key: &DataKey, key_check: &[u8; 32]) -> bool {
        use xvault_aura::bucket_key::{Domain, EpochKey};

        let Ok(chain) = xvault_aura::chain::ChainId::parse(chain_id) else {
            return false;
        };
        let Ok(domain) = Domain::new(&chain, id.bucket.get(), id.epoch.get()) else {
            return false;
        };

        EpochKey::new(xvault_format::Secret32::copy_of(key.as_bytes())).checks(&domain, key_check)
    }
}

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
/// the vault opens it (decision XV-54), and its keys are confirmed by [`VaultKeyCheck`].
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
        check: std::rc::Rc::new(VaultKeyCheck),
        epochs: vec![2, 1],
    }
}
