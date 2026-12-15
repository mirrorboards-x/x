//! What the tests of the Flutter host's vault port share: a runtime of one thread, the keys of
//! the test vault, and an opening of a bucket whose epochs the vault made (the suite's promises
//! about an opening need a vault that opens one).

#![allow(dead_code)]

use std::future::Future;

use aura_chain_sdk::aura::xs3::v1::{
    MsgRotateBucketKey, OwnerEpochKey, WrappedKey as ChainWrapped,
};
use pbjson_types::Any;
use prost::Name as _;
use x_core::PublicKey;
use x_ports::data_keys::BucketId;
use x_ports::signer::bucket_keys::{EpochRecord, WrappedKey};
use x_ports::signer::{BucketOpening, Signer};
use x_ports_conformance::signer::{OpeningCase, SuiteTransaction, approval_of};
use x_ports_substitute::signer::StubKeyCheck;
use xvault_client::{
    BucketEpoch, BucketKeyRequest, BucketRecipient, BucketRotation, EncryptionHolder, NewKey,
    RecipientKey,
};
use xvault_host_test::{TestKey, TestVault};

/// Runs `future` on a runtime of one thread, as the engine runs a call.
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
    let signer = x_host_flutter::vault_signer(vault.harness().memory());

    run(signer.approve(approval_of(&transaction, &[active], vault.chain_id())))
        .expect("the vault signs its own rotation");
}

/// An opening of a bucket `custody: owner` whose first two epochs the test vault made, each wrapped
/// for the vault's own encryption key of its identity and signed, as x reads them from the chain:
/// the vault opens it (decision XV-54), and its keys are confirmed by [`StubKeyCheck`].
pub fn vault_opening(vault: &TestVault) -> OpeningCase {
    let client = vault.memory_client();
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
