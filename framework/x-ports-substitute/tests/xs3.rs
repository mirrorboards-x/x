//! The `xs3` module on the substitute node (xs3-spec XS-5, XS-54 to XS-59; aura-spec ID-67, ID-74;
//! x-spec, "Porty zastępcze"): a bucket the hosting account of an organization creates through
//! `MsgHostingExec`, its name unique in the organization, the keeper's checks in the keeper's
//! order and with its codes, the keys of an owner bucket by rotations and wrapped keys, the
//! queries, and the refusal of ID-67 for the messages that decide who reads a bucket's data.
//! Natively and as WASM: `bin/test-scenarios.sh framework/x-ports-substitute xs3`.

mod common;

use aura_chain_sdk::aura::identity::v1::{
    Custody, IdentityStatus, MsgDeleteIdentity, MsgHostingExec, MsgHostingExecResponse,
    QueryIdentitiesByControlKeyRequest, QueryIdentitiesByControlKeyResponse,
    QueryIdentityByActiveKeyRequest,
};
use aura_chain_sdk::aura::service::v1::{
    QueryServicesByIdentityRequest, QueryServicesByIdentityResponse,
};
use aura_chain_sdk::aura::xs3::v1::{
    ExpiryRule, LeaseId, MsgAddWrappedKeys, MsgCreateBucket, MsgCreateBucketResponse,
    MsgDeleteBucket, MsgRotateBucketKey, MsgRotateBucketKeyResponse, MsgUpdateBucket,
    OwnerEpochKey, Params, QueryBucketByAddressRequest, QueryBucketByLeaseRequest,
    QueryBucketByRefRequest, QueryBucketRequest, QueryBucketsByIdentityRequest,
    QueryBucketsByOrganizationRequest, QueryBucketsRequest, QueryEpochKeyRequest,
    QueryEpochKeysRequest, QueryOrganizationFundsRequest, QueryParamsRequest,
    QueryReplicasByProviderRequest, QueryReplicasRequest, QueryWrappedKeysRequest, Retention,
    WrappedKey,
};
use aura_chain_sdk::cosmos::authz::v1beta1::{GenericAuthorization, Grant, MsgExec, MsgGrant};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::query::v1beta1::PageRequest;
use pbjson_types::Any;
use prost::{Message, Name};
use x_ports::chain::identity::{IDENTITY_BY_ACTIVE_KEY, hosting_account};
use x_ports::chain::xs3::{self, ERRORS};
use x_ports::chain::{ChainError, QueryMethod, RegisteredError, Submitted, TxMessage};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::SubstituteSigner;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::xs3::{bucket_ref, default_params};
use x_scenario::scenario;

use common::{address, any_of, ask, balance_of, coin, fund_hosting, hosted, refusal, send, world};
use std::rc::Rc;

/// The deposit of a bucket in the default params, in uakt.
const DEPOSIT: u128 = 1_000_000;

/// A `MsgCreateBucket` the hosting account of the organization `organization_id` signs for the
/// identity `identity_id`: `require_tee` and one copy, as `x s3 mb` always says them.
fn create(organization_id: u64, identity_id: u64, name: &str, custody: Custody) -> MsgCreateBucket {
    MsgCreateBucket {
        signer: hosting_account(organization_id).to_string(),
        identity_id,
        name: name.to_owned(),
        custody: custody as i32,
        require_tee: Some(true),
        min_copies: 1,
        ..Default::default()
    }
}

/// The bucket a `MsgHostingExec` of one `MsgCreateBucket` made.
fn created(submitted: &Submitted) -> u64 {
    let executed: MsgHostingExecResponse = submitted.response(0).unwrap();

    MsgCreateBucketResponse::decode(executed.results[0].value.as_ref())
        .unwrap()
        .bucket_id
}

/// Creates the bucket `name` of the organization `organization_id` for the identity `identity_id`,
/// as the active key `key` of the organization through its hosting account.
async fn make(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    (organization_id, identity_id): (u64, u64),
    name: &str,
    custody: Custody,
) -> u64 {
    let inner = any_of(&create(organization_id, identity_id, name, custody));

    created(
        &hosted(world, signer, key, organization_id, vec![inner])
            .await
            .unwrap(),
    )
}

/// The code of a refusal by the `xs3` module.
fn xs3_code(outcome: Result<Submitted, ChainError>) -> u32 {
    let (codespace, code, log) = refusal(outcome);
    assert_eq!(codespace, "xs3", "{log}");

    code
}

/// The `xs3` error a query was refused with, whatever the SDK wrapped it in.
fn error_of(refusal: &x_ports::chain::ChainRefusal) -> Option<&'static RegisteredError> {
    refusal.registered_in(ERRORS)
}

/// The bytes of a wrapped key to a recipient.
fn wrapped_key(seed: u8) -> WrappedKey {
    WrappedKey {
        enc: vec![seed; 32].into(),
        ciphertext: vec![seed; 48].into(),
        tag: vec![seed; 16].into(),
    }
}

/// The key of an epoch an owner sends: a check, a link to the epoch before it (none for the first)
/// and `recipients` wrapped keys.
fn owner_key(check: u8, previous: Option<u64>, recipients: u8) -> OwnerEpochKey {
    OwnerEpochKey {
        key_check: vec![check; 32].into(),
        previous: previous.map_or_else(Vec::new, |_| vec![check; 72]).into(),
        previous_epoch: previous.unwrap_or(0),
        wrapped_keys: (1..=recipients).map(wrapped_key).collect(),
    }
}

fn rotation(
    key: &str,
    bucket_id: u64,
    expected_epoch: u64,
    owner_key: Option<OwnerEpochKey>,
) -> MsgRotateBucketKey {
    MsgRotateBucketKey {
        signer: address(key),
        bucket_id,
        expected_epoch,
        owner_key,
    }
}

/// `alice` sends `message` in a block.
async fn by_alice<M: Message + Name>(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    message: &M,
) -> Result<Submitted, ChainError> {
    send(world, signer, "alice", vec![TxMessage::of(message)]).await
}

/// The shape of a ref (XS-68): the letter `b` and 24 characters `a-z` and `2-7`.
fn is_a_ref(text: &str) -> bool {
    text.len() == 25
        && text.starts_with('b')
        && text[1..]
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte))
}

/// The ref of XS-68 is what the SDK's `BucketRef` gives for the chain id, the bytes of the
/// transaction and the identifier (vectors from `v1.BucketRef` of aura-chain-sdk 93434f43), and it
/// differs with each of the three.
#[scenario]
async fn a_ref_is_the_one_the_sdk_derives() {
    assert_eq!(
        bucket_ref("aura-local-1", b"tx", 1),
        "bvq7rldurlye6j4ffmhbycybs"
    );
    assert_eq!(bucket_ref("aura-1", b"", 0), "bfq2mgws2qsfccokds2itulai");
    assert_eq!(bucket_ref("aura-1", b"tx", 7), "bp5pwv5ismxh4wcygkzhg7lay");
    let refs = [
        bucket_ref("aura-1", b"tx", 1),
        bucket_ref("aura-2", b"tx", 1),
        bucket_ref("aura-1", b"tx2", 1),
        bucket_ref("aura-1", b"tx", 2),
    ];
    for (index, one) in refs.iter().enumerate() {
        assert!(is_a_ref(one), "{one}");
        assert!(!refs[..index].contains(one), "{one} repeats");
    }
}

/// The first failing test of step 5: the hosting account creates a bucket whose name is unique in
/// its organization, and the same name is the chain's `bucket name taken`, in the same
/// organization through any of its identities, but not in another organization. The deposit
/// leaves the hosting account, and the bucket is what the keeper writes: platform custody at
/// epoch 1, the identity's `control_epoch`, a ref of XS-68.
#[scenario]
async fn the_hosting_account_creates_a_bucket_whose_name_is_unique_in_its_organization() {
    let (world, signer) = world();
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    world.aura.add_owned_identity("acme/ci", "acme", &carol);
    let owned = world.aura.identity("acme/ci").unwrap().id;
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    fund_hosting(&world, delta, "uakt", 5 * DEPOSIT);
    let hosting = hosting_account(1);
    let before = balance_of(&world, &hosting, "uakt");

    let id = make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;

    assert_eq!(id, 1);
    let bucket = world.xs3.bucket(id).unwrap();
    assert_eq!(
        (
            bucket.name.as_str(),
            bucket.identity_id,
            bucket.custody,
            bucket.require_tee,
            bucket.min_copies,
            bucket.epoch,
            bucket.control_epoch,
        ),
        ("docs", 1, Custody::Platform as i32, true, 1, 1, 1)
    );
    assert_eq!(bucket.deposit, Some(coin("uakt", DEPOSIT)));
    assert!(is_a_ref(&bucket.r#ref), "{}", bucket.r#ref);
    assert_eq!(balance_of(&world, &hosting, "uakt"), before - DEPOSIT);

    // The name is taken in the organization, whichever identity of it asks.
    for identity_id in [1, owned] {
        let inner = any_of(&create(1, identity_id, "docs", Custody::Platform));
        let code = xs3_code(hosted(&world, &signer, "alice", 1, vec![inner]).await);
        assert_eq!(code, xs3::BUCKET_NAME_TAKEN.code, "identity {identity_id}");
    }
    assert_eq!(balance_of(&world, &hosting, "uakt"), before - DEPOSIT);

    // Another organization has its own names, and the bucket of an owned identity belongs to the
    // organization of its owner, which a query by address shows.
    let other = make(
        &world,
        &signer,
        "bob",
        (delta, delta),
        "docs",
        Custody::Platform,
    )
    .await;
    let ci = make(
        &world,
        &signer,
        "alice",
        (1, owned),
        "logs",
        Custody::Platform,
    )
    .await;
    assert_eq!((other, ci), (2, 3));
    for (text, id) in [("docs.acme", 1), ("docs.delta-team", 2), ("logs.acme", 3)] {
        let answered = ask(
            &world,
            &signer,
            xs3::BUCKET_BY_ADDRESS,
            QueryBucketByAddressRequest {
                address: text.to_owned(),
            },
        )
        .await
        .unwrap();
        assert_eq!(answered.bucket.unwrap().id, id, "{text}");
        assert!(!answered.stale);
    }
}

/// The keeper's checks of `MsgCreateBucket`, in its order and with its codes: the shape
/// (`invalid bucket`, 4), the identity (the identity module's `identity not found` for a missing
/// one and for a tombstone, `identity disabled`), the signer being the hosting account of the
/// identity's organization (`not allowed`, 18), the length of the address (`address too long`, 5),
/// the name (`bucket name taken`, 3) and only then the deposit (`insufficient funds`).
#[scenario]
async fn a_bucket_is_checked_in_the_keepers_order() {
    let (world, signer) = world();
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    world.aura.add_owned_identity("acme/off", "acme", &carol);
    let off = world.aura.identity("acme/off").unwrap().id;
    world.aura.disable_identity("acme/off");
    world.aura.add_owned_identity("acme/gone", "acme", &carol);
    let gone = world.aura.identity("acme/gone").unwrap().id;
    world.aura.delete_identity("acme/gone");
    let long_organization = "o".repeat(32);
    world.aura.add_identity(&long_organization, &bob, &bob);
    let long = world.aura.identity(&long_organization).unwrap().id;
    fund_hosting(&world, long, "uakt", DEPOSIT);

    let shaped = |change: fn(&mut MsgCreateBucket)| {
        let mut message = create(1, 1, "docs", Custody::Platform);
        change(&mut message);

        message
    };
    for (case, message) in [
        ("no identity", shaped(|m| m.identity_id = 0)),
        (
            "a name that is no label",
            shaped(|m| m.name = "Docs".to_owned()),
        ),
        ("an unknown custody", shaped(|m| m.custody = 0)),
        ("require_tee not given", shaped(|m| m.require_tee = None)),
        ("no copy", shaped(|m| m.min_copies = 0)),
        ("three copies", shaped(|m| m.min_copies = 3)),
        (
            "a prefix without a slash",
            shaped(|m| m.append_only_prefixes = vec!["logs".to_owned()]),
        ),
        (
            "an expiry that overlaps an append-only prefix",
            shaped(|m| {
                m.append_only_prefixes = vec!["logs/".to_owned()];
                m.expiry = vec![ExpiryRule {
                    prefix: "logs/a/".to_owned(),
                    days: 8,
                }];
            }),
        ),
    ] {
        let code = xs3_code(hosted(&world, &signer, "alice", 1, vec![any_of(&message)]).await);
        assert_eq!(code, xs3::INVALID_BUCKET.code, "{case}");
    }

    // The identities: a missing one and a tombstone are the identity module's `not found` (2), a
    // disabled one `identity disabled` (9).
    for (case, identity_id, code) in [
        ("a missing identity", 99, 2),
        ("a tombstone", gone, 2),
        ("a disabled identity", off, 9),
    ] {
        let inner = any_of(&create(1, identity_id, "docs", Custody::Platform));
        let (codespace, got, log) = refusal(hosted(&world, &signer, "alice", 1, vec![inner]).await);
        assert_eq!(
            (codespace.as_str(), got),
            ("identity", code),
            "{case}: {log}"
        );
    }

    // The signer is the hosting account of `acme`, the identity of `globex`.
    let inner = any_of(&create(1, 2, "docs", Custody::Platform));
    let code = xs3_code(hosted(&world, &signer, "alice", 1, vec![inner]).await);
    assert_eq!(code, xs3::NOT_ALLOWED.code);

    // 31 + 1 + 32 characters are more than the 63 of an S3 bucket, 30 + 1 + 32 are as many.
    let inner = any_of(&create(long, long, &"b".repeat(31), Custody::Platform));
    let code = xs3_code(hosted(&world, &signer, "bob", long, vec![inner]).await);
    assert_eq!(code, xs3::ADDRESS_TOO_LONG.code);
    let inner = any_of(&create(long, long, &"b".repeat(30), Custody::Platform));
    hosted(&world, &signer, "bob", long, vec![inner])
        .await
        .unwrap();

    // A taken name is refused before the deposit: the hosting account of `acme` holds less than
    // the deposit, and a name that is free finds it short with the bank's `insufficient funds`.
    make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;
    fund_hosting(&world, 1, "uakt", DEPOSIT - 1);
    let inner = any_of(&create(1, 1, "docs", Custody::Platform));
    let code = xs3_code(hosted(&world, &signer, "alice", 1, vec![inner]).await);
    assert_eq!(code, xs3::BUCKET_NAME_TAKEN.code);
    let inner = any_of(&create(1, 1, "free", Custody::Platform));
    let (codespace, code, log) = refusal(hosted(&world, &signer, "alice", 1, vec![inner]).await);
    assert_eq!((codespace.as_str(), code), ("sdk", 5), "{log}");
    assert_eq!(balance_of(&world, &hosting_account(1), "uakt"), DEPOSIT - 1);
}

/// A bucket without a replica is destroyed by `MsgDeleteBucket` at once (XS-10, XS-32): the deposit
/// goes back to the hosting account, the name is free, the record stays as a tombstone that the
/// queries by identifier, ref and identity show and the address and the organization do not, and
/// the keys of an owner bucket go with the cleanup of the block. Only its manager deletes it, and
/// a tombstone neither updates nor deletes (`bucket destroyed`).
#[scenario]
async fn a_deleted_bucket_frees_its_name_and_returns_its_deposit() {
    let (world, signer) = world();
    let hosting = hosting_account(1);
    let before = balance_of(&world, &hosting, "uakt");
    let id = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    by_alice(
        &world,
        &signer,
        &rotation("alice", id, 0, Some(owner_key(7, None, 2))),
    )
    .await
    .unwrap();
    let ref_text = world.xs3.bucket(id).unwrap().r#ref;
    assert_eq!(balance_of(&world, &hosting, "uakt"), before - DEPOSIT);

    // Not the manager: `bob` is no identity's key; `globex`'s key does not manage it either.
    let (codespace, code, _) = refusal(
        send(
            &world,
            &signer,
            "bob",
            vec![TxMessage::of(&MsgDeleteBucket {
                signer: address("bob"),
                bucket_id: id,
            })],
        )
        .await,
    );
    assert_eq!((codespace.as_str(), code), ("identity", 2));

    by_alice(
        &world,
        &signer,
        &MsgDeleteBucket {
            signer: address("alice"),
            bucket_id: id,
        },
    )
    .await
    .unwrap();

    assert_eq!(balance_of(&world, &hosting, "uakt"), before);
    let tombstone = world.xs3.bucket(id).unwrap();
    assert!(tombstone.destroyed && tombstone.deleted);
    let by_id = ask(
        &world,
        &signer,
        xs3::BUCKET,
        QueryBucketRequest { bucket_id: id },
    )
    .await
    .unwrap();
    assert!(by_id.bucket.unwrap().destroyed);
    let by_ref = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_REF,
        QueryBucketByRefRequest { r#ref: ref_text },
    )
    .await
    .unwrap();
    assert!(by_ref.bucket.unwrap().destroyed);
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_ADDRESS,
        QueryBucketByAddressRequest {
            address: "keys.acme".to_owned(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error_of(&refused), Some(&xs3::BUCKET_NOT_FOUND));
    let of_identity = ask(
        &world,
        &signer,
        xs3::BUCKETS_BY_IDENTITY,
        QueryBucketsByIdentityRequest {
            identity_id: 1,
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(of_identity.entries.len(), 1, "the tombstone is listed");
    let of_organization = ask(
        &world,
        &signer,
        xs3::BUCKETS_BY_ORGANIZATION,
        QueryBucketsByOrganizationRequest {
            organization_id: 1,
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert!(of_organization.entries.is_empty(), "the tombstone is not");

    // The cleanup took the keys: no record of the epoch, no wrapped keys, but the answer of an
    // owner bucket all the same.
    let missing = ask(
        &world,
        &signer,
        xs3::EPOCH_KEY,
        QueryEpochKeyRequest {
            bucket_id: id,
            epoch: 1,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error_of(&missing), Some(&xs3::EPOCH_KEY_NOT_FOUND));
    let wrapped = ask(
        &world,
        &signer,
        xs3::WRAPPED_KEYS,
        QueryWrappedKeysRequest { bucket_id: id },
    )
    .await
    .unwrap();
    assert_eq!(wrapped.wrapped_keys.unwrap_or_default().epoch, 0);

    // A tombstone is no bucket to act on, and the name is free again.
    let update = MsgUpdateBucket {
        signer: address("alice"),
        bucket_id: id,
        min_copies: 1,
        ..Default::default()
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &update).await),
        xs3::BUCKET_DESTROYED.code
    );
    let delete = MsgDeleteBucket {
        signer: address("alice"),
        bucket_id: id,
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &delete).await),
        xs3::BUCKET_DESTROYED.code
    );
    let again = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    assert_eq!(again, 2, "an identifier is never used twice");
}

/// The third first failing test of step 5, ID-67 and XS-55: a rotation with an `owner_key` and
/// `MsgAddWrappedKeys` are what the key signs directly, so the ante handler refuses them inside a
/// `MsgExec` of `x/authz`, with the grant the grantee holds and however empty the key; a rotation
/// without an `owner_key` (a platform bucket's) goes through `authz`. Inside a `MsgHostingExec` they
/// are not on the application's list (ID-74).
#[scenario]
async fn an_owner_rotation_sent_as_authz_exec_is_refused_by_id_67() {
    let (world, signer) = world();
    let platform = make(&world, &signer, "alice", (1, 1), "pub", Custody::Platform).await;
    let owner = make(&world, &signer, "alice", (1, 1), "priv", Custody::Owner).await;
    let grant = |type_url: String| {
        TxMessage::of(&MsgGrant {
            granter: address("alice"),
            grantee: address("bob"),
            grant: Some(Grant {
                authorization: Some(any_of(&GenericAuthorization { msg: type_url })),
                expiration: None,
            }),
        })
    };
    send(
        &world,
        &signer,
        "alice",
        vec![
            grant(MsgRotateBucketKey::type_url()),
            grant(MsgAddWrappedKeys::type_url()),
        ],
    )
    .await
    .unwrap();
    let exec = |message: &Any| {
        TxMessage::of(&MsgExec {
            grantee: address("bob"),
            msgs: vec![message.clone()],
        })
    };

    // A platform bucket's rotation is no key of an owner: it goes through `authz`.
    let platform_rotation = any_of(&rotation("alice", platform, 1, None));
    let ran = send(&world, &signer, "bob", vec![exec(&platform_rotation)])
        .await
        .unwrap();
    assert_eq!(world.xs3.bucket(platform).unwrap().epoch, 2);
    assert!(ran.height > 0);

    // The first key of an owner bucket, and an empty `owner_key`, which is none to nobody (`22 00`
    // on the wire), are what the key signs itself.
    let owner_rotation = any_of(&rotation("alice", owner, 0, Some(owner_key(7, None, 1))));
    let empty_owner_key = any_of(&rotation("alice", owner, 0, Some(OwnerEpochKey::default())));
    let add_keys = any_of(&MsgAddWrappedKeys {
        signer: address("alice"),
        bucket_id: owner,
        epoch: 1,
        wrapped_keys: vec![wrapped_key(9)],
    });
    for (case, message) in [
        ("an owner rotation", &owner_rotation),
        ("an empty owner_key", &empty_owner_key),
        ("wrapped keys", &add_keys),
    ] {
        let (codespace, code, log) =
            refusal(send(&world, &signer, "bob", vec![exec(message)]).await);
        assert_eq!((codespace.as_str(), code), ("identity", 6), "{case}: {log}");
        assert!(
            log.contains("must be signed by its key, not sent inside another message (ID-67)"),
            "{case}: {log}"
        );
    }
    assert_eq!(
        world.xs3.bucket(owner).unwrap().epoch,
        0,
        "nothing was rotated"
    );

    // Signed directly, the same rotation goes through.
    by_alice(
        &world,
        &signer,
        &rotation("alice", owner, 0, Some(owner_key(7, None, 1))),
    )
    .await
    .unwrap();
    assert_eq!(world.xs3.bucket(owner).unwrap().epoch, 1);

    // Inside a `MsgHostingExec` the decorator walks too, and refuses first with the same error
    // (ID-67), before the keeper's closed list of ID-74 is asked.
    for inner in [
        any_of(&rotation("alice", owner, 1, Some(owner_key(8, Some(1), 1)))),
        add_keys,
    ] {
        let (codespace, code, _) = refusal(hosted(&world, &signer, "alice", 1, vec![inner]).await);
        assert_eq!((codespace.as_str(), code), ("identity", 6));
    }
}

/// An owner bucket starts without a key (XS-56) and gets one by rotations, each with the key's
/// check, the link to the epoch before it and the wrapped keys of its recipients (XS-54): the
/// organization's active key signs; `previous` is empty exactly for the first key; a rotation
/// expects the epoch the bucket is at; a second list of wrapped keys joins the epoch's list
/// within `max_recipients`; the next epoch replaces the list. The queries show the records.
#[scenario]
async fn an_owner_bucket_gets_its_keys_by_rotations_and_wrapped_keys() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    let bucket = world.xs3.bucket(id).unwrap();
    assert_eq!((bucket.custody, bucket.epoch), (Custody::Owner as i32, 0));

    // Before the first key: no record, and the wrapped keys of epoch 0, empty and present.
    let none = ask(
        &world,
        &signer,
        xs3::EPOCH_KEY,
        QueryEpochKeyRequest {
            bucket_id: id,
            epoch: 1,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error_of(&none), Some(&xs3::EPOCH_KEY_NOT_FOUND));
    let wrapped = ask(
        &world,
        &signer,
        xs3::WRAPPED_KEYS,
        QueryWrappedKeysRequest { bucket_id: id },
    )
    .await
    .unwrap();
    let wrapped = wrapped.wrapped_keys.expect("never null");
    assert_eq!((wrapped.epoch, wrapped.wrapped_keys.len()), (0, 0));

    // The shape of the key (`invalid owner key`, 20): a check of 32 bytes, a `previous` of 72 and
    // an epoch, wrapped keys of 32, 48 and 16 bytes, from 1 to 1024 of them.
    let mut short_check = owner_key(7, None, 1);
    short_check.key_check = vec![7; 31].into();
    let mut short_enc = owner_key(7, None, 1);
    short_enc.wrapped_keys[0].enc = vec![1; 31].into();
    let mut link_without_epoch = owner_key(7, Some(1), 1);
    link_without_epoch.previous_epoch = 0;
    for (case, key) in [
        ("a short check", short_check),
        ("a short wrapped key", short_enc),
        ("no wrapped key", owner_key(7, None, 0)),
        ("a link without an epoch", link_without_epoch),
    ] {
        let code = xs3_code(by_alice(&world, &signer, &rotation("alice", id, 0, Some(key))).await);
        assert_eq!(code, xs3::INVALID_OWNER_KEY.code, "{case}");
    }

    // The conditions of a first key, in the keeper's order: the custody, `previous`, the signer,
    // the epoch.
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &rotation("alice", id, 0, None)).await),
        xs3::CUSTODY_MISMATCH.code,
        "an owner bucket needs an owner_key"
    );
    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &rotation("alice", id, 0, Some(owner_key(7, Some(1), 1)))
            )
            .await
        ),
        xs3::INVALID_OWNER_KEY.code,
        "the first key has no previous"
    );
    assert_eq!(
        xs3_code(
            send(
                &world,
                &signer,
                "bob",
                vec![TxMessage::of(&rotation(
                    "bob",
                    id,
                    0,
                    Some(owner_key(7, None, 1))
                ))]
            )
            .await
        ),
        xs3::NOT_ALLOWED.code,
        "only the organization's active key"
    );
    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &rotation("alice", id, 1, Some(owner_key(7, None, 1)))
            )
            .await
        ),
        xs3::EPOCH_MISMATCH.code
    );

    let rotated = by_alice(
        &world,
        &signer,
        &rotation("alice", id, 0, Some(owner_key(7, None, 2))),
    )
    .await
    .unwrap();
    let response: MsgRotateBucketKeyResponse = rotated.response(0).unwrap();
    assert_eq!(response.epoch, 1);
    assert_eq!(world.xs3.bucket(id).unwrap().epoch, 1);
    let record = ask(
        &world,
        &signer,
        xs3::EPOCH_KEY,
        QueryEpochKeyRequest {
            bucket_id: id,
            epoch: 1,
        },
    )
    .await
    .unwrap()
    .epoch_key
    .unwrap();
    assert_eq!(
        (
            record.epoch,
            record.key_check.to_vec(),
            record.previous.len(),
            record.previous_epoch
        ),
        (1, vec![7; 32], 0, 0)
    );

    // Wrapped keys join the list of the current epoch, which the message names, within
    // `max_recipients`; they have no `previous`.
    world.xs3.set_params(Params {
        max_recipients: 3,
        ..default_params()
    });
    let add = |epoch: u64, recipients: u8| MsgAddWrappedKeys {
        signer: address("alice"),
        bucket_id: id,
        epoch,
        wrapped_keys: (10..10 + recipients).map(wrapped_key).collect(),
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &add(2, 1)).await),
        xs3::EPOCH_MISMATCH.code
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &add(1, 4)).await),
        xs3::INVALID_OWNER_KEY.code,
        "more than max_recipients in one message"
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &add(1, 2)).await),
        xs3::TOO_MANY_RECIPIENTS.code,
        "2 and 2 are more than 3"
    );
    by_alice(&world, &signer, &add(1, 1)).await.unwrap();
    let list = ask(
        &world,
        &signer,
        xs3::WRAPPED_KEYS,
        QueryWrappedKeysRequest { bucket_id: id },
    )
    .await
    .unwrap()
    .wrapped_keys
    .unwrap();
    assert_eq!((list.epoch, list.wrapped_keys.len()), (1, 3));

    // The second epoch: a link to an epoch not above the current one, a new list that replaces
    // the old one, and the records in the order of the epochs.
    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &rotation("alice", id, 1, Some(owner_key(8, None, 1)))
            )
            .await
        ),
        xs3::INVALID_OWNER_KEY.code,
        "a second key needs a previous"
    );
    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &rotation("alice", id, 1, Some(owner_key(8, Some(2), 1)))
            )
            .await
        ),
        xs3::INVALID_OWNER_KEY.code,
        "previous_epoch 2 is above the epoch 1"
    );
    by_alice(
        &world,
        &signer,
        &rotation("alice", id, 1, Some(owner_key(8, Some(1), 1))),
    )
    .await
    .unwrap();
    let list = ask(
        &world,
        &signer,
        xs3::WRAPPED_KEYS,
        QueryWrappedKeysRequest { bucket_id: id },
    )
    .await
    .unwrap()
    .wrapped_keys
    .unwrap();
    assert_eq!((list.epoch, list.wrapped_keys.len()), (2, 1));
    let records = ask(
        &world,
        &signer,
        xs3::EPOCH_KEYS,
        QueryEpochKeysRequest {
            bucket_id: id,
            pagination: None,
        },
    )
    .await
    .unwrap()
    .epoch_keys;
    assert_eq!(
        records
            .iter()
            .map(|record| record.epoch)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(records[1].previous_epoch, 1);
}

/// A platform bucket's rotation is the manager's and raises the epoch only; the keys of a
/// platform bucket do not exist (`custody mismatch`), and nor does an owner key on it.
#[scenario]
async fn a_platform_bucket_is_rotated_by_its_manager_and_has_no_owner_keys() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "pub", Custody::Platform).await;

    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &rotation("alice", id, 1, Some(owner_key(7, None, 1)))
            )
            .await
        ),
        xs3::CUSTODY_MISMATCH.code
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &rotation("alice", id, 5, None)).await),
        xs3::EPOCH_MISMATCH.code
    );
    let (codespace, code, _) = refusal(
        send(
            &world,
            &signer,
            "bob",
            vec![TxMessage::of(&rotation("bob", id, 1, None))],
        )
        .await,
    );
    assert_eq!((codespace.as_str(), code), ("identity", 2));
    let rotated = by_alice(&world, &signer, &rotation("alice", id, 1, None))
        .await
        .unwrap();
    let response: MsgRotateBucketKeyResponse = rotated.response(0).unwrap();
    assert_eq!(response.epoch, 2);

    // `EpochKey`, `EpochKeys` and `WrappedKeys` are for owner buckets: custody mismatch.
    let requests = [
        ask(
            &world,
            &signer,
            xs3::EPOCH_KEY,
            QueryEpochKeyRequest {
                bucket_id: id,
                epoch: 1,
            },
        )
        .await
        .map(|_| ()),
        ask(
            &world,
            &signer,
            xs3::EPOCH_KEYS,
            QueryEpochKeysRequest {
                bucket_id: id,
                pagination: None,
            },
        )
        .await
        .map(|_| ()),
        ask(
            &world,
            &signer,
            xs3::WRAPPED_KEYS,
            QueryWrappedKeysRequest { bucket_id: id },
        )
        .await
        .map(|_| ()),
    ];
    for answer in requests {
        let refused = answer.unwrap_err();
        assert_eq!(
            error_of(&refused),
            Some(&xs3::CUSTODY_MISMATCH),
            "{refused:?}"
        );
        assert_eq!((refused.codespace.as_str(), refused.code), ("sdk", 18));
    }
}

/// `MsgUpdateBucket` replaces the settings the owner may change and is the manager's (XS-6): its
/// checks run in the keeper's order, the shape (4), the bucket, the manager, then the primary,
/// which names a replica of the bucket, and the substitute models no replica yet (`replica not
/// found`, 7).
#[scenario]
async fn a_bucket_is_updated_by_its_manager() {
    let (world, signer) = world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let id = make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;
    let update = MsgUpdateBucket {
        signer: address("alice"),
        bucket_id: id,
        retention: Some(Retention {
            noncurrent_versions: 5,
            noncurrent_days: 30,
        }),
        min_copies: 2,
        append_only_prefixes: vec!["logs/".to_owned()],
        expiry: vec![ExpiryRule {
            prefix: "runs/".to_owned(),
            days: 9,
        }],
        notification_prefixes: vec!["events/".to_owned()],
        primary: None,
    };

    by_alice(&world, &signer, &update).await.unwrap();
    let bucket = world.xs3.bucket(id).unwrap();
    assert_eq!(
        (
            bucket.retention,
            bucket.min_copies,
            bucket.append_only_prefixes.clone(),
            bucket.expiry.len(),
            bucket.notification_prefixes.clone(),
        ),
        (
            Some(Retention {
                noncurrent_versions: 5,
                noncurrent_days: 30
            }),
            2,
            vec!["logs/".to_owned()],
            1,
            vec!["events/".to_owned()]
        )
    );
    assert_eq!(
        (bucket.custody, bucket.name.as_str()),
        (Custody::Platform as i32, "docs"),
        "what the message does not name stays"
    );

    let lease = LeaseId {
        owner: hosting_account(1).to_string(),
        dseq: 1,
        gseq: 1,
        oseq: 1,
        provider: address("bob"),
        bseq: 0,
    };
    let with = |change: &dyn Fn(&mut MsgUpdateBucket)| {
        let mut message = update.clone();
        change(&mut message);

        message
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &with(&|m| m.min_copies = 3)).await),
        xs3::INVALID_BUCKET.code
    );
    assert_eq!(
        xs3_code(
            by_alice(
                &world,
                &signer,
                &with(&|m| m.primary = Some(LeaseId {
                    dseq: 0,
                    ..lease.clone()
                }))
            )
            .await
        ),
        xs3::INVALID_BUCKET.code,
        "a primary that is no lease"
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &with(&|m| m.bucket_id = 99)).await),
        xs3::BUCKET_NOT_FOUND.code
    );
    let (codespace, code, _) = refusal(
        send(
            &world,
            &signer,
            "bob",
            vec![TxMessage::of(&MsgUpdateBucket {
                signer: address("bob"),
                ..update.clone()
            })],
        )
        .await,
    );
    assert_eq!(
        (codespace.as_str(), code),
        ("xs3", xs3::NOT_ALLOWED.code),
        "`delta-team` is not the manager of a bucket of `acme`"
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &with(&|m| m.primary = Some(lease.clone()))).await),
        xs3::REPLICA_NOT_FOUND.code
    );
    assert_eq!(
        world.xs3.bucket(id).unwrap().min_copies,
        2,
        "nothing changed"
    );
}

/// The queries as the keeper answers them: a missing bucket or organization is `bucket not found`
/// (2) in `Bucket`, `BucketByAddress` and `BucketByRef`, a malformed address or ref `invalid
/// bucket` (4), a lease no replica holds `replica not found` (7), a page is the page asked for,
/// the buckets of an organization come in the order of their names, the funds of an organization
/// are the deposits under its counter, and the params are the module's.
#[scenario]
async fn the_queries_answer_as_the_keeper_answers() {
    let (world, signer) = world();
    for name in ["gamma", "alpha", "beta"] {
        make(&world, &signer, "alice", (1, 1), name, Custody::Platform).await;
    }

    for (case, answer, error) in [
        (
            "no such bucket",
            ask(
                &world,
                &signer,
                xs3::BUCKET,
                QueryBucketRequest { bucket_id: 99 },
            )
            .await
            .map(|_| ()),
            &xs3::BUCKET_NOT_FOUND,
        ),
        (
            "no such organization",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_ADDRESS,
                QueryBucketByAddressRequest {
                    address: "docs.nobody".to_owned(),
                },
            )
            .await
            .map(|_| ()),
            &xs3::BUCKET_NOT_FOUND,
        ),
        (
            "no such name",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_ADDRESS,
                QueryBucketByAddressRequest {
                    address: "docs.acme".to_owned(),
                },
            )
            .await
            .map(|_| ()),
            &xs3::BUCKET_NOT_FOUND,
        ),
        (
            "an address with no dot",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_ADDRESS,
                QueryBucketByAddressRequest {
                    address: "docs".to_owned(),
                },
            )
            .await
            .map(|_| ()),
            &xs3::INVALID_BUCKET,
        ),
        (
            "a ref of the wrong length",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_REF,
                QueryBucketByRefRequest {
                    r#ref: "bxyz".to_owned(),
                },
            )
            .await
            .map(|_| ()),
            &xs3::INVALID_BUCKET,
        ),
        (
            "a ref that no bucket has",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_REF,
                QueryBucketByRefRequest {
                    r#ref: format!("b{}", "a".repeat(24)),
                },
            )
            .await
            .map(|_| ()),
            &xs3::BUCKET_NOT_FOUND,
        ),
        (
            "a lease of no replica",
            ask(
                &world,
                &signer,
                xs3::BUCKET_BY_LEASE,
                QueryBucketByLeaseRequest {
                    lease: Some(LeaseId {
                        owner: hosting_account(1).to_string(),
                        dseq: 1,
                        gseq: 1,
                        oseq: 1,
                        provider: address("bob"),
                        bseq: 0,
                    }),
                },
            )
            .await
            .map(|_| ()),
            &xs3::REPLICA_NOT_FOUND,
        ),
        (
            "replicas of no bucket",
            ask(
                &world,
                &signer,
                xs3::REPLICAS,
                QueryReplicasRequest { bucket_id: 99 },
            )
            .await
            .map(|_| ()),
            &xs3::BUCKET_NOT_FOUND,
        ),
    ] {
        let refused = answer.expect_err(case);
        assert_eq!(error_of(&refused), Some(error), "{case}: {refused:?}");
    }
    // No bucket has a replica yet.
    let replicas = ask(
        &world,
        &signer,
        xs3::REPLICAS,
        QueryReplicasRequest { bucket_id: 1 },
    )
    .await
    .unwrap();
    assert!(replicas.replicas.is_empty());
    let by_provider = ask(
        &world,
        &signer,
        xs3::REPLICAS_BY_PROVIDER,
        QueryReplicasByProviderRequest {
            provider: address("bob"),
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert!(by_provider.replicas.is_empty());

    // The pages of `Buckets` are in the order of the identifiers.
    let first = ask(
        &world,
        &signer,
        xs3::BUCKETS,
        QueryBucketsRequest {
            pagination: Some(PageRequest {
                limit: 2,
                ..Default::default()
            }),
        },
    )
    .await
    .unwrap();
    let page = first.pagination.unwrap();
    assert_eq!(
        first
            .entries
            .iter()
            .map(|entry| entry.bucket.clone().unwrap().id)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert!(!page.next_key.is_empty());
    let second = ask(
        &world,
        &signer,
        xs3::BUCKETS,
        QueryBucketsRequest {
            pagination: Some(PageRequest {
                key: page.next_key,
                limit: 2,
                ..Default::default()
            }),
        },
    )
    .await
    .unwrap();
    assert_eq!(second.entries.len(), 1);
    assert!(second.pagination.unwrap().next_key.is_empty());

    // Those of an organization are in the order of their names.
    let names = ask(
        &world,
        &signer,
        xs3::BUCKETS_BY_ORGANIZATION,
        QueryBucketsByOrganizationRequest {
            organization_id: 1,
            pagination: None,
        },
    )
    .await
    .unwrap()
    .entries
    .into_iter()
    .map(|entry| entry.bucket.unwrap().name)
    .collect::<Vec<_>>();
    assert_eq!(names, ["alpha", "beta", "gamma"]);

    // The deposits are the funds of the organization; an identity that is no organization has
    // none of its own, and one that does not exist is the identity module's `not found`.
    let funds = ask(
        &world,
        &signer,
        xs3::ORGANIZATION_FUNDS,
        QueryOrganizationFundsRequest { organization_id: 1 },
    )
    .await
    .unwrap()
    .funds
    .unwrap();
    assert_eq!(funds.deposits, [coin("uakt", 3 * DEPOSIT)]);
    assert!(funds.reserves.is_empty());
    let none = ask(
        &world,
        &signer,
        xs3::ORGANIZATION_FUNDS,
        QueryOrganizationFundsRequest { organization_id: 2 },
    )
    .await
    .unwrap()
    .funds
    .unwrap();
    assert!(none.deposits.is_empty());
    let missing = ask(
        &world,
        &signer,
        xs3::ORGANIZATION_FUNDS,
        QueryOrganizationFundsRequest {
            organization_id: 99,
        },
    )
    .await
    .unwrap_err();
    assert!(missing.log.contains("identity not found"), "{missing:?}");

    let params = ask(&world, &signer, xs3::PARAMS, QueryParamsRequest {})
        .await
        .unwrap()
        .params
        .unwrap();
    assert_eq!(params, default_params());
}

/// A bucket is what a top-level identity holds (ID-35): its identity cannot be deleted while it
/// has a bucket that is not a tombstone, nor, after the bucket is gone, while its hosting account
/// holds the returned deposit.
#[scenario]
async fn a_bucket_blocks_the_deletion_of_its_identity() {
    let (world, signer) = world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    fund_hosting(&world, delta, "uakt", DEPOSIT);
    let id = make(
        &world,
        &signer,
        "bob",
        (delta, delta),
        "docs",
        Custody::Platform,
    )
    .await;
    assert_eq!(balance_of(&world, &hosting_account(delta), "uakt"), 0);
    let delete_identity = || {
        TxMessage::of(&MsgDeleteIdentity {
            signer: address("bob"),
            identity_id: delta,
        })
    };

    let (codespace, code, _) = refusal(send(&world, &signer, "bob", vec![delete_identity()]).await);
    assert_eq!((codespace.as_str(), code), ("identity", 12), "the bucket");

    send(
        &world,
        &signer,
        "bob",
        vec![TxMessage::of(&MsgDeleteBucket {
            signer: address("bob"),
            bucket_id: id,
        })],
    )
    .await
    .unwrap();
    let (codespace, code, _) = refusal(send(&world, &signer, "bob", vec![delete_identity()]).await);
    assert_eq!(
        (codespace.as_str(), code),
        ("identity", 12),
        "the deposit that came back"
    );

    let drain = any_of(&MsgSend {
        from_address: hosting_account(delta).to_string(),
        to_address: address("alice"),
        amount: vec![coin("uakt", DEPOSIT)],
    });
    hosted(&world, &signer, "bob", delta, vec![drain])
        .await
        .unwrap();
    send(&world, &signer, "bob", vec![delete_identity()])
        .await
        .unwrap();
    assert_eq!(
        world.aura.identity("delta-team").unwrap().status,
        IdentityStatus::Deleted as i32
    );
}

/// A bucket of the seller of an organization after a takeover in the `IDENTITY` mode is stale
/// (XS-57, ID-69): the queries say so, no message acts on it (`bucket stale`, 23), and a bucket
/// created after the takeover carries the new counter. The node refuses the takeover itself, so
/// a test raises the counter.
#[scenario]
async fn a_bucket_of_a_seller_is_stale() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;

    world.aura.set_control_epoch("acme", 2);

    let answered = ask(
        &world,
        &signer,
        xs3::BUCKET,
        QueryBucketRequest { bucket_id: id },
    )
    .await
    .unwrap();
    assert!(answered.stale);
    let delete = MsgDeleteBucket {
        signer: address("alice"),
        bucket_id: id,
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &delete).await),
        xs3::BUCKET_STALE.code
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &rotation("alice", id, 1, None)).await),
        xs3::BUCKET_STALE.code
    );
    let funds = ask(
        &world,
        &signer,
        xs3::ORGANIZATION_FUNDS,
        QueryOrganizationFundsRequest { organization_id: 1 },
    )
    .await
    .unwrap()
    .funds
    .unwrap();
    assert!(
        funds.deposits.is_empty(),
        "the seller's deposit is under its own counter"
    );

    // The name is still taken: the seller's bucket exists until it is destroyed.
    let inner = any_of(&create(1, 1, "docs", Custody::Platform));
    assert_eq!(
        xs3_code(hosted(&world, &signer, "alice", 1, vec![inner]).await),
        xs3::BUCKET_NAME_TAKEN.code
    );
    let fresh = make(&world, &signer, "alice", (1, 1), "new", Custody::Platform).await;
    assert_eq!(world.xs3.bucket(fresh).unwrap().control_epoch, 2);
}

/// M6: the ref is `bucket_ref(chain_id, the bytes of the transaction the block included, id)`,
/// and a simulation, whose transaction has no signature, gives another ref than its block.
#[scenario]
async fn the_ref_comes_from_the_bytes_of_the_included_transaction() {
    let (world, signer) = world();
    let (ports, _life) = common::ports_naming(&world, &signer, "alice");
    let labels = [x_core::KeyLabel::parse("alice").unwrap()];
    let messages = vec![TxMessage::of(&MsgHostingExec {
        signer: address("alice"),
        identity_id: 1,
        msgs: vec![any_of(&create(1, 1, "docs", Custody::Platform))],
    })];
    let estimate = ports
        .chain
        .reading()
        .estimate(&labels, &messages)
        .await
        .unwrap();
    let simulated = world.node.last_simulated_tx_bytes();
    let submitted = ports
        .chain
        .submit(&labels, messages, &estimate)
        .await
        .unwrap();
    let id = created(&submitted);
    let included = world.node.included_tx_bytes(submitted.height);
    assert_ne!(
        simulated, included,
        "the simulated transaction has no signature"
    );
    let chain_id = x_core::Network::built_in(x_core::network::LOCALNET)
        .unwrap()
        .chain_id;

    assert_eq!(
        world.xs3.bucket(id).unwrap().r#ref,
        bucket_ref(&chain_id, &included, id)
    );
    assert_ne!(
        bucket_ref(&chain_id, &simulated, id),
        world.xs3.bucket(id).unwrap().r#ref,
        "a simulation's ref is another"
    );
}

/// X1 and X2: `max_recipients` is checked before the bucket is looked up, in `RotateBucketKey`
/// and in `AddWrappedKeys`, so a bucket that does not exist is `invalid owner key` when the
/// list is too long, and `bucket not found` when it is not.
#[scenario]
async fn max_recipients_is_checked_before_the_bucket_exists() {
    let (world, signer) = world();
    world.xs3.set_params(Params {
        max_recipients: 2,
        ..default_params()
    });
    let too_many = rotation("alice", 99, 0, Some(owner_key(7, None, 3)));
    let fits = rotation("alice", 99, 0, Some(owner_key(7, None, 2)));
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &too_many).await),
        xs3::INVALID_OWNER_KEY.code
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &fits).await),
        xs3::BUCKET_NOT_FOUND.code
    );
    let add = |recipients: u8| MsgAddWrappedKeys {
        signer: address("alice"),
        bucket_id: 99,
        epoch: 1,
        wrapped_keys: (1..=recipients).map(wrapped_key).collect(),
    };
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &add(3)).await),
        xs3::INVALID_OWNER_KEY.code
    );
    assert_eq!(
        xs3_code(by_alice(&world, &signer, &add(2)).await),
        xs3::BUCKET_NOT_FOUND.code
    );
}

/// X4: wrapped keys are refused at epoch 0, whatever epoch the message names: an owner bucket
/// has no key to add them to.
#[scenario]
async fn wrapped_keys_are_refused_before_the_first_key() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    let add = |epoch: u64| MsgAddWrappedKeys {
        signer: address("alice"),
        bucket_id: id,
        epoch,
        wrapped_keys: vec![wrapped_key(1)],
    };

    for epoch in [0, 1] {
        assert_eq!(
            xs3_code(by_alice(&world, &signer, &add(epoch)).await),
            xs3::EPOCH_MISMATCH.code,
            "epoch {epoch}"
        );
    }
}

/// X5: in a creation the identity's status is checked before the signer is the hosting account:
/// a disabled identity of another organization is `identity disabled` for the hosting account of
/// `acme`, not `not allowed`.
#[scenario]
async fn the_status_of_the_identity_comes_before_the_signer_in_a_creation() {
    let (world, signer) = world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    world.aura.disable_identity("delta-team");

    let inner = any_of(&create(1, delta, "docs", Custody::Platform));
    let (codespace, code, log) = refusal(hosted(&world, &signer, "alice", 1, vec![inner]).await);

    assert_eq!((codespace.as_str(), code), ("identity", 9), "{log}");
}

/// How many epoch records the chain answers for the bucket `id`.
async fn records(world: &ExampleWorld, signer: &Rc<SubstituteSigner>, id: u64) -> usize {
    ask(
        world,
        signer,
        xs3::EPOCH_KEYS,
        QueryEpochKeysRequest {
            bucket_id: id,
            pagination: Some(PageRequest {
                limit: 1000,
                ..Default::default()
            }),
        },
    )
    .await
    .unwrap()
    .epoch_keys
    .len()
}

/// C1 and C2: the end of a block removes 100 records of the keys of a destroyed bucket and no
/// more: of 120 epoch records, the list of wrapped keys and the queue entry, 20 epoch records
/// are left after the block of the deletion, and the next block removes them.
#[scenario]
async fn the_cleanup_of_a_block_removes_100_records() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    by_alice(
        &world,
        &signer,
        &rotation("alice", id, 0, Some(owner_key(7, None, 1))),
    )
    .await
    .unwrap();
    for epoch in 1..120 {
        by_alice(
            &world,
            &signer,
            &rotation("alice", id, epoch, Some(owner_key(7, Some(epoch), 1))),
        )
        .await
        .unwrap();
    }
    assert_eq!(records(&world, &signer, id).await, 120);

    by_alice(
        &world,
        &signer,
        &MsgDeleteBucket {
            signer: address("alice"),
            bucket_id: id,
        },
    )
    .await
    .unwrap();
    assert_eq!(records(&world, &signer, id).await, 20);

    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: world.node.block_time().seconds + 1,
        nanoseconds: 0,
    });
    assert_eq!(records(&world, &signer, id).await, 0);
}

/// The refusal `refusal` of a query is the gRPC status `InvalidArgument` the keeper's handler
/// makes of bad input: the SDK's `invalid request` (18) wrapping `rpc error: code =
/// InvalidArgument desc = <text>`, with a text that starts with `begin` and ends with `end`.
fn assert_invalid_argument(
    case: &str,
    refusal: &x_ports::chain::ChainRefusal,
    begin: &str,
    end: &str,
) {
    assert_eq!(
        (refusal.codespace.as_str(), refusal.code),
        ("sdk", 18),
        "{case}: {refusal:?}"
    );
    let prefix = "rpc error: code = InvalidArgument desc = ";
    let suffix = ": invalid request";
    let text = refusal
        .log
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .unwrap_or_else(|| panic!("{case}: no InvalidArgument status: {refusal:?}"));
    assert!(
        text.starts_with(begin) && text.ends_with(end),
        "{case}: the text is {text:?}, not {begin:?}...{end:?}"
    );
}

/// The page of a request that asks for an offset and a non-empty key at once.
fn offset_and_key() -> Option<PageRequest> {
    Some(PageRequest {
        key: vec![1].into(),
        offset: 1,
        ..Default::default()
    })
}

/// Bad query input is `InvalidArgument` (aura-node-modules 517c1f6, aura-node e69715bb): a bad
/// lease, a bad provider address and a page with an offset and a key, in the xs3 queries. The
/// registered errors of the module keep their codes.
#[scenario]
async fn bad_xs3_query_input_is_invalid_argument() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "keys", Custody::Owner).await;
    let lease = |owner: String, provider: String, dseq: u64| QueryBucketByLeaseRequest {
        lease: Some(LeaseId {
            owner,
            dseq,
            gseq: 1,
            oseq: 1,
            provider,
            bseq: 0,
        }),
    };

    let refused = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_LEASE,
        QueryBucketByLeaseRequest {
            lease: Some(LeaseId::default()),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a lease of no address",
        &refused,
        "lease.owner: ",
        "invalid address",
    );
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_LEASE,
        lease(address("alice"), "nobody".to_owned(), 1),
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a bad provider",
        &refused,
        "lease.provider: ",
        "invalid address",
    );
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_LEASE,
        lease(address("alice"), address("alice"), 1),
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "owner is provider",
        &refused,
        "lease owner and provider are both ",
        "",
    );
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKET_BY_LEASE,
        lease(address("alice"), address("bob"), 0),
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a zero sequence",
        &refused,
        "lease dseq 0, gseq 1 and oseq 1 must be above 0",
        "",
    );

    let refused = ask(
        &world,
        &signer,
        xs3::REPLICAS_BY_PROVIDER,
        QueryReplicasByProviderRequest {
            provider: "nobody".to_owned(),
            pagination: None,
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a bad provider address",
        &refused,
        "provider: ",
        "invalid address",
    );

    let both = "invalid request, either offset or key is expected, got both";
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKETS,
        QueryBucketsRequest {
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("Buckets", &refused, both, both);
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKETS_BY_IDENTITY,
        QueryBucketsByIdentityRequest {
            identity_id: 1,
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("BucketsByIdentity", &refused, both, both);
    let refused = ask(
        &world,
        &signer,
        xs3::BUCKETS_BY_ORGANIZATION,
        QueryBucketsByOrganizationRequest {
            organization_id: 1,
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("BucketsByOrganization", &refused, both, both);
    let refused = ask(
        &world,
        &signer,
        xs3::EPOCH_KEYS,
        QueryEpochKeysRequest {
            bucket_id: id,
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("EpochKeys", &refused, both, both);

    // The page of ReplicasByProvider is checked too.
    let refused = ask(
        &world,
        &signer,
        xs3::REPLICAS_BY_PROVIDER,
        QueryReplicasByProviderRequest {
            provider: address("bob"),
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("ReplicasByProvider page", &refused, both, both);

    // The address is checked before the page.
    let refused = ask(
        &world,
        &signer,
        xs3::REPLICAS_BY_PROVIDER,
        QueryReplicasByProviderRequest {
            provider: "nobody".to_owned(),
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a bad address and a bad page",
        &refused,
        "provider: ",
        "invalid address",
    );

    // An offset with no key is no refusal (aura-node-modules 517c1f6).
    ask(
        &world,
        &signer,
        xs3::BUCKETS,
        QueryBucketsRequest {
            pagination: Some(PageRequest {
                offset: 1,
                ..Default::default()
            }),
        },
    )
    .await
    .unwrap();

    // An address of 33 bytes is an address of the SDK: no refusal, the provider has no replica.
    let long =
        bech32::encode::<bech32::Bech32>(bech32::Hrp::parse("aura").unwrap(), &[7; 33]).unwrap();
    let answer = ask(
        &world,
        &signer,
        xs3::REPLICAS_BY_PROVIDER,
        QueryReplicasByProviderRequest {
            provider: long,
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert!(answer.replicas.is_empty());
}

/// The same for the identity and service queries the substitute serves: a bad address of
/// `IdentityByActiveKey` and `IdentitiesByControlKey`, a page with an offset and a key of
/// `IdentitiesByControlKey` and `ServicesByIdentity`.
#[scenario]
async fn bad_identity_and_service_query_input_is_invalid_argument() {
    let (world, signer) = world();
    let control_keys: QueryMethod<
        QueryIdentitiesByControlKeyRequest,
        QueryIdentitiesByControlKeyResponse,
    > = QueryMethod::new("/aura.identity.v1.Query/IdentitiesByControlKey");
    let by_identity: QueryMethod<QueryServicesByIdentityRequest, QueryServicesByIdentityResponse> =
        QueryMethod::new("/aura.service.v1.Query/ServicesByIdentity");

    let refused = ask(
        &world,
        &signer,
        IDENTITY_BY_ACTIVE_KEY,
        QueryIdentityByActiveKeyRequest {
            address: "nobody".to_owned(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("IdentityByActiveKey", &refused, "", "invalid address");
    let refused = ask(
        &world,
        &signer,
        control_keys,
        QueryIdentitiesByControlKeyRequest {
            address: "nobody".to_owned(),
            pagination: None,
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("IdentitiesByControlKey", &refused, "", "invalid address");

    let both = "invalid request, either offset or key is expected, got both";
    let refused = ask(
        &world,
        &signer,
        control_keys,
        QueryIdentitiesByControlKeyRequest {
            address: address("alice"),
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("IdentitiesByControlKey page", &refused, both, both);
    let refused = ask(
        &world,
        &signer,
        by_identity,
        QueryServicesByIdentityRequest {
            identity_id: 1,
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument("ServicesByIdentity", &refused, both, both);

    // The address is checked before the page.
    let refused = ask(
        &world,
        &signer,
        control_keys,
        QueryIdentitiesByControlKeyRequest {
            address: "nobody".to_owned(),
            pagination: offset_and_key(),
        },
    )
    .await
    .unwrap_err();
    assert_invalid_argument(
        "a bad address and a bad page",
        &refused,
        "",
        "invalid address",
    );

    // An address as the SDK parses it: in upper case it is the same address, of 33 bytes it is
    // an address that no identity has.
    let upper = address("alice").to_uppercase();
    let found = ask(
        &world,
        &signer,
        IDENTITY_BY_ACTIVE_KEY,
        QueryIdentityByActiveKeyRequest {
            address: upper.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(found.identity.unwrap().name, "acme");
    let found = ask(
        &world,
        &signer,
        control_keys,
        QueryIdentitiesByControlKeyRequest {
            address: upper,
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(found.identities.len(), 1);
    let long =
        bech32::encode::<bech32::Bech32>(bech32::Hrp::parse("aura").unwrap(), &[7; 33]).unwrap();
    let refused = ask(
        &world,
        &signer,
        IDENTITY_BY_ACTIVE_KEY,
        QueryIdentityByActiveKeyRequest {
            address: long.clone(),
        },
    )
    .await
    .unwrap_err();
    assert!(refused.is_not_found(), "{refused:?}");
    let none = ask(
        &world,
        &signer,
        control_keys,
        QueryIdentitiesByControlKeyRequest {
            address: long,
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert!(none.identities.is_empty());
}

/// C-3: the bucket deposit is in `uakt` alone (`DepositDenom` of the SDK, `Params.Validate` of
/// aura-chain-sdk cd8e8e06): a proposal that names another denomination is refused with
/// `ErrInvalidParams`, so no chain ever answers one.
#[scenario]
#[should_panic(expected = "is not in uakt")]
async fn params_with_a_bucket_deposit_in_uact_are_refused_as_the_chain_refuses_them() {
    let (world, _) = world();

    world.xs3.set_params(Params {
        bucket_deposit: Some(aura_chain_sdk::cosmos::base::v1beta1::Coin {
            denom: "uact".to_owned(),
            amount: "1000000".to_owned(),
        }),
        ..default_params()
    });
}

/// The denomination is checked whatever the amount: a deposit of 0 `uact` is refused too.
#[scenario]
#[should_panic(expected = "is not in uakt")]
async fn params_with_a_bucket_deposit_of_nothing_in_uact_are_refused_as_the_chain_refuses_them() {
    let (world, _) = world();

    world.xs3.set_params(Params {
        bucket_deposit: Some(aura_chain_sdk::cosmos::base::v1beta1::Coin {
            denom: "uact".to_owned(),
            amount: "0".to_owned(),
        }),
        ..default_params()
    });
}

/// The deposit may be 0 in `uakt` (`Params.Validate` allows an amount of 0).
#[scenario]
async fn params_with_a_bucket_deposit_of_nothing_in_uakt_are_taken() {
    let (world, _) = world();

    world.xs3.set_params(Params {
        bucket_deposit: Some(aura_chain_sdk::cosmos::base::v1beta1::Coin {
            denom: "uakt".to_owned(),
            amount: "0".to_owned(),
        }),
        ..default_params()
    });
}

/// `vectors/names-v4.json` of `xs3-format`, its section `bucket_prefixes`, read by its path in the xs3
/// checkout (the closure of x pins it, decision R-22). The substitute plays the chain, which has its own check
/// of the prefixes, so it does not call `xs3-format` (X-5, R-3): its check is tested here against
/// the same cases as the router's, case by case.
const PREFIX_VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-xs3/xs3/framework/xs3-format/vectors/names-v4.json"
));

/// The prefixes of a case of the vectors, as the message carries them: a case gives `prefixes` as
/// text or `prefixes_hex` as hex, never both. `None` when a prefix given as hex is no UTF-8, which
/// no `String` of the message holds: the vectors must call that case invalid (FORMAT.md section
/// 30).
fn prefixes_of(case: &serde_json::Value) -> Option<Vec<String>> {
    match case.get("prefixes_hex") {
        Some(hex_list) => {
            assert!(case.get("prefixes").is_none(), "one of the two: {case}");
            hex_list
                .as_array()
                .expect("prefixes_hex is a list")
                .iter()
                .map(|prefix| {
                    let bytes = hex::decode(prefix.as_str().expect("a prefix is hex text"))
                        .unwrap_or_else(|_| panic!("lower-case hex in {case}"));
                    String::from_utf8(bytes).ok()
                })
                .collect()
        }
        None => Some(
            case["prefixes"]
                .as_array()
                .expect("a case has prefixes")
                .iter()
                .map(|prefix| prefix.as_str().expect("a prefix is text").to_owned())
                .collect(),
        ),
    }
}

/// A case with both `prefixes` and `prefixes_hex` is refused by the test, whatever the field and
/// the verdict: a vector that gives a prefix twice says nothing.
#[scenario]
#[should_panic(expected = "one of the two")]
async fn a_vector_case_with_both_prefixes_and_prefixes_hex_is_refused() {
    let case = serde_json::json!({
        "field": "append_only_prefixes",
        "prefixes": ["a/"],
        "prefixes_hex": ["612f"],
        "verdict": "ok",
    });

    prefixes_of(&case);
}

/// A case that gives its prefixes as hex is read as the message carries them, and bytes that are
/// no UTF-8 are no prefix.
#[scenario]
async fn a_vector_case_reads_prefixes_from_hex_and_finds_bytes_that_are_no_utf_8() {
    let hex_case = serde_json::json!({"prefixes_hex": ["612f", "622f"]});
    let no_utf_8 = serde_json::json!({"prefixes_hex": ["612f", "ff2f"]});

    assert_eq!(
        prefixes_of(&hex_case),
        Some(vec!["a/".to_owned(), "b/".to_owned()])
    );
    assert_eq!(prefixes_of(&no_utf_8), None);
}

/// The prefixes of a bucket's three fields are accepted or refused as the vectors of `xs3-format`
/// say, in each field, by `MsgUpdateBucket`; a repeated prefix is refused in every field.
#[scenario]
async fn the_prefixes_of_a_bucket_are_accepted_or_refused_as_the_vectors_say() {
    let vectors: serde_json::Value =
        serde_json::from_str(PREFIX_VECTORS).expect("the vectors are JSON");
    assert_eq!(vectors["format"], "xs3-format names v4");
    let cases = vectors["bucket_prefixes"]["cases"]
        .as_array()
        .expect("the vectors have cases");
    assert_eq!(cases.len(), 244);

    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;
    for case in cases {
        let Some(prefixes) = prefixes_of(case) else {
            assert_eq!(
                case["verdict"], "invalid",
                "bytes that are no UTF-8: {case}"
            );
            continue;
        };
        let mut update = MsgUpdateBucket {
            signer: address("alice"),
            bucket_id: id,
            min_copies: 1,
            ..Default::default()
        };
        match case["field"].as_str().expect("a case has a field") {
            "append_only_prefixes" => update.append_only_prefixes = prefixes,
            "expiry" => {
                let days = case["days"].as_array().expect("an expiry case has days");
                assert_eq!(days.len(), prefixes.len(), "a day for each rule: {case}");
                update.expiry = prefixes
                    .into_iter()
                    .zip(days)
                    .map(|(prefix, days)| ExpiryRule {
                        prefix,
                        days: u32::try_from(days.as_u64().expect("days are numbers")).unwrap(),
                    })
                    .collect();
            }
            "notification_prefixes" => update.notification_prefixes = prefixes,
            other => panic!("the vectors name the field {other}"),
        }
        let outcome = by_alice(&world, &signer, &update).await;
        match case["verdict"].as_str().expect("a case has a verdict") {
            "ok" => {
                outcome.unwrap_or_else(|refused| panic!("{case}: {refused:?}"));
            }
            "invalid" => {
                assert!(outcome.is_err(), "accepted, the vectors refuse it: {case}");
                assert_eq!(xs3_code(outcome), xs3::INVALID_BUCKET.code, "{case}");
            }
            other => panic!("the verdict {other} of {case}"),
        }
    }
}

/// The log of a refusal of the prefixes names the field and the rule broken, as the router's
/// reason does.
#[scenario]
async fn the_log_of_a_refused_prefix_names_the_field_the_rule_and_its_bound() {
    let (world, signer) = world();
    let id = make(&world, &signer, "alice", (1, 1), "docs", Custody::Platform).await;
    let many: Vec<String> = (0..17).map(|index| format!("p{index}/")).collect();
    let bound = "must have 1 to 1013 bytes, end with /, have no . or .. segment and have no control character";
    let cases: [(MsgUpdateBucket, &str); 5] = [
        (
            MsgUpdateBucket {
                append_only_prefixes: many,
                ..Default::default()
            },
            "append_only_prefixes: 17 prefixes, at most 16",
        ),
        (
            MsgUpdateBucket {
                notification_prefixes: vec![format!("{}/", "n".repeat(1013))],
                ..Default::default()
            },
            bound,
        ),
        (
            MsgUpdateBucket {
                notification_prefixes: vec!["a/../".to_owned()],
                ..Default::default()
            },
            bound,
        ),
        (
            MsgUpdateBucket {
                notification_prefixes: vec!["a\u{1f}b/".to_owned()],
                ..Default::default()
            },
            bound,
        ),
        (
            MsgUpdateBucket {
                expiry: vec![
                    ExpiryRule {
                        prefix: "a/".to_owned(),
                        days: 1,
                    },
                    ExpiryRule {
                        prefix: "a/".to_owned(),
                        days: 30,
                    },
                ],
                ..Default::default()
            },
            "expiry: the prefix \"a/\" is repeated",
        ),
    ];
    for (message, expected) in cases {
        let update = MsgUpdateBucket {
            signer: address("alice"),
            bucket_id: id,
            min_copies: 1,
            ..message
        };
        let (codespace, code, log) = refusal(by_alice(&world, &signer, &update).await);
        assert_eq!(
            (codespace.as_str(), code),
            ("xs3", xs3::INVALID_BUCKET.code),
            "{log}"
        );
        assert!(log.contains(expected), "{expected}: {log}");
    }
}
