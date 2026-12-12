//! The opening of an owner bucket's keys through the ports of a call (decisions X-6 and X-12,
//! xvault-spec XV-54), on the substitute node and signer: the framework reads the bucket's
//! records and wrapped keys from the chain of the call's network, asks the port set's own signer,
//! checks the whole answer with the key check the host installed, and only then puts the keys. A
//! call gives nothing but the bucket. Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports-substitute data_keys_open`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use aura_chain_sdk::aura::identity::v1::{Custody, MsgHostingExecResponse};
use aura_chain_sdk::aura::xs3::v1::{
    MsgCreateBucket, MsgCreateBucketResponse, MsgRotateBucketKey, OwnerEpochKey, WrappedKey,
};
use prost::Message as _;
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Failure, Network};
use x_ports::chain::TxMessage;
use x_ports::chain::identity::hosting_account;
use x_ports::data_keys::{BucketId, DataKeyId, Epoch};
use x_ports::network::{HttpAnswer, HttpCommand, HttpRead, Network as NetworkPort, NetworkRead};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports_substitute::signer::{ScriptedOpening, StubKeyCheck};
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_scenario::scenario;

use common::{address, any_of, hosted, send, world};

const CHAIN: &str = "aura-local-1";

fn id(bucket: u64, epoch: u64) -> DataKeyId {
    DataKeyId::new(BucketId::new(bucket), Epoch::new(epoch).unwrap())
}

/// The key of an epoch in these scenarios: 32 bytes of the epoch's number.
fn key_of(epoch: u64) -> [u8; 32] {
    [u8::try_from(epoch).unwrap(); 32]
}

/// The record `alice` sends for epoch `epoch` of `bucket`: the check the stub confirms for
/// [`key_of`], a link to the epoch below it, and one wrapped key.
fn rotation(bucket: u64, epoch: u64) -> MsgRotateBucketKey {
    let check = StubKeyCheck::of(CHAIN, id(bucket, epoch), &key_of(epoch)).unwrap();

    MsgRotateBucketKey {
        signer: address("alice"),
        bucket_id: bucket,
        expected_epoch: epoch - 1,
        owner_key: Some(OwnerEpochKey {
            key_check: check.to_vec().into(),
            previous: if epoch == 1 {
                Vec::new().into()
            } else {
                vec![9; 72].into()
            },
            previous_epoch: epoch - 1,
            wrapped_keys: vec![WrappedKey {
                enc: vec![3; 32].into(),
                ciphertext: vec![4; 48].into(),
                tag: vec![5; 16].into(),
            }],
        }),
    }
}

/// An owner bucket of the organization of `alice` whose epochs 1 to `epochs` have their records.
async fn bucket_with_epochs(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    epochs: u64,
) -> u64 {
    bucket_of(world, signer, Custody::Owner, epochs).await
}

/// A bucket of `custody` whose epochs 1 to `epochs` have their records, when it is an owner's.
async fn bucket_of(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    custody: Custody,
    epochs: u64,
) -> u64 {
    let create = MsgCreateBucket {
        signer: hosting_account(1).to_string(),
        identity_id: 1,
        name: if custody == Custody::Owner {
            "keys"
        } else {
            "platform"
        }
        .to_owned(),
        custody: custody as i32,
        require_tee: Some(true),
        min_copies: 1,
        ..Default::default()
    };
    let submitted = hosted(world, signer, "alice", 1, vec![any_of(&create)])
        .await
        .unwrap();
    let executed: MsgHostingExecResponse = submitted.response(0).unwrap();
    let bucket = MsgCreateBucketResponse::decode(executed.results[0].value.as_ref())
        .unwrap()
        .bucket_id;
    for epoch in 1..=epochs {
        send(
            world,
            signer,
            "alice",
            vec![TxMessage::of(&rotation(bucket, epoch))],
        )
        .await
        .unwrap();
    }

    bucket
}

/// A signer that answers an opening of `bucket` from `chain_id` with `keys`, `(epoch, key)`.
fn signer_answering(bucket: u64, chain_id: &str, keys: &[(u64, [u8; 32])]) -> Rc<SubstituteSigner> {
    Rc::new(SubstituteSigner::with_keys(&["alice"]).opening(
        BucketId::new(bucket),
        ScriptedOpening {
            chain_id: chain_id.to_owned(),
            keys: keys.to_vec(),
        },
    ))
}

fn honest(bucket: u64) -> Rc<SubstituteSigner> {
    signer_answering(
        bucket,
        CHAIN,
        &[(3, key_of(3)), (2, key_of(2)), (1, key_of(1))],
    )
}

/// The port set of a host that installed the key check.
fn port_set(world: &ExampleWorld, signer: &Rc<SubstituteSigner>) -> PortSet {
    PortSet::new(SimplePorts {
        signer: signer.clone(),
        ..world.simple_ports()
    })
    .with_key_check(Rc::new(StubKeyCheck))
}

fn call_on(port_set: &PortSet, network: Option<Network>) -> (CallPorts, CallLife) {
    port_set.for_call(CallBinding {
        network,
        context: Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: Vec::new(),
            cancellation: Cancellation::new(),
        })),
    })
}

fn localnet() -> Option<Network> {
    Network::built_in(LOCALNET)
}

/// The first byte of the key of `epoch` of `bucket` as a call reads it, `None` when none is held.
fn held(ports: &CallPorts, bucket: u64, epoch: u64) -> Option<u8> {
    ports
        .data_keys
        .with_key(id(bucket, epoch), |key| key.as_bytes()[0])
        .unwrap()
}

fn held_epochs(ports: &CallPorts, bucket: u64) -> Vec<u64> {
    (1..=3)
        .filter(|epoch| held(ports, bucket, *epoch).is_some())
        .collect()
}

#[scenario]
async fn a_call_opens_a_bucket_and_the_keys_are_held_for_queries_too() {
    let (world, signer) = world();
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    let set = port_set(&world, &honest(bucket));
    let (ports, _life) = call_on(&set, localnet());

    let opened = ports
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap();

    assert_eq!(opened, [3, 2, 1].map(|epoch| Epoch::new(epoch).unwrap()));
    assert_eq!(
        [3, 2, 1].map(|epoch| held(&ports, bucket, epoch)),
        [Some(3), Some(2), Some(1)]
    );
    // A query's ports open too: an opening is a read (XV-54).
    let (later, _later_life) = call_on(&set, localnet());
    let read = later.read();
    assert_eq!(
        read.data_keys
            .with_key(id(bucket, 2), |key| key.as_bytes()[0])
            .unwrap(),
        Some(2)
    );
    let in_a_query = read
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap();
    assert_eq!(in_a_query.len(), 3);
}

#[scenario]
async fn a_key_without_a_matching_key_check_stores_nothing() {
    let (world, signer) = world();
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    for (case, keys, code) in [
        (
            "a wrong key of a lower epoch",
            [(3, key_of(3)), (2, key_of(2)), (1, [0x55; 32])],
            "answer_unreadable",
        ),
        (
            "a wrong key of the current epoch, which the signer finds itself",
            [(3, [0x55; 32]), (2, key_of(2)), (1, key_of(1))],
            "approval_invalid",
        ),
    ] {
        let set = port_set(&world, &signer_answering(bucket, CHAIN, &keys));
        let (ports, _life) = call_on(&set, localnet());

        let refused = ports
            .data_keys
            .open_bucket_keys(BucketId::new(bucket))
            .await
            .unwrap_err();

        assert_eq!(refused.code, code, "{case}");
        assert_eq!(held_epochs(&ports, bucket), Vec::<u64>::new(), "{case}");
    }
}

#[scenario]
async fn a_host_that_installed_no_key_check_opens_nothing() {
    let (world, signer) = world();
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    let set = PortSet::new(SimplePorts {
        signer: honest(bucket),
        ..world.simple_ports()
    });
    let (ports, _life) = call_on(&set, localnet());

    let refused = ports
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "port_unavailable");
    assert_eq!(held_epochs(&ports, bucket), Vec::<u64>::new());
}

#[scenario]
async fn a_call_without_a_network_or_after_its_end_opens_nothing() {
    let (world, signer) = world();
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    let set = port_set(&world, &honest(bucket));
    let (without, _life) = call_on(&set, None);
    let (ended, life) = call_on(&set, localnet());
    drop(life);

    let no_network = without
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap_err();
    let after_the_end = ended
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap_err();

    assert_eq!(no_network.code, "network_required");
    assert_eq!(after_the_end.code, "call_ended");
}

#[scenario]
async fn a_bucket_that_cannot_be_opened_is_refused_with_the_code_that_says_why() {
    let (world, signer) = world();
    let no_key = bucket_with_epochs(&world, &signer, 0).await;
    let platform = bucket_of(&world, &signer, Custody::Platform, 0).await;
    let set = port_set(&world, &honest(no_key));
    let (ports, _life) = call_on(&set, localnet());

    for (case, bucket, code) in [
        ("an owner bucket at epoch 0", no_key, "bucket_has_no_key"),
        ("a platform bucket", platform, "bucket_custody_not_owner"),
        ("no such bucket", 9_999, "bucket_not_found"),
    ] {
        let refused = ports
            .data_keys
            .open_bucket_keys(BucketId::new(bucket))
            .await
            .unwrap_err();

        assert_eq!(refused.code, code, "{case}");
    }
}

/// A call of a network whose chain the node is not (`other-1` against the localnet node) reads
/// nothing and puts nothing, on either chain.
#[scenario]
async fn an_opening_on_a_call_of_another_chain_reads_nothing_and_puts_nothing() {
    let (world, signer) = world();
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    let set = port_set(&world, &honest(bucket));
    let elsewhere = Network {
        name: "other".to_owned(),
        chain_id: "other-1".to_owned(),
        ..Network::built_in(LOCALNET).unwrap()
    };
    let (on_other, _life_other) = call_on(&set, Some(elsewhere));
    let (on_local, _life_local) = call_on(&set, localnet());

    let refused = on_other
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_id_mismatch");
    assert_eq!(held_epochs(&on_other, bucket), Vec::<u64>::new());
    assert_eq!(held_epochs(&on_local, bucket), Vec::<u64>::new());
}

/// A network port that sends `rotations` rotations of the bucket, one before each query of the
/// wrapped keys, as a bucket's owner rotating between a call's two reads.
struct Rotating {
    world: Rc<ExampleWorld>,
    signer: Rc<SubstituteSigner>,
    bucket: u64,
    next_epoch: Cell<u64>,
    rotations: Cell<u64>,
}

#[async_trait(?Send)]
impl NetworkRead for Rotating {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        let body = String::from_utf8_lossy(&request.body).into_owned();
        if body.contains("WrappedKeys") && self.rotations.get() > 0 {
            self.rotations.set(self.rotations.get() - 1);
            let epoch = self.next_epoch.get();
            self.next_epoch.set(epoch + 1);
            send(
                &self.world,
                &self.signer,
                "alice",
                vec![TxMessage::of(&rotation(self.bucket, epoch))],
            )
            .await
            .unwrap();
        }

        self.world.network.read(request).await
    }

    async fn pause(&self, duration: Duration) {
        self.world.network.pause(duration).await
    }
}

#[async_trait(?Send)]
impl NetworkPort for Rotating {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        self.world.network.command(context, request).await
    }
}

/// A call whose network rotates `rotations` times between its reads, and a signer that answers
/// for epochs `epochs` down to 1.
async fn call_while_rotating(rotations: u64, epochs: u64) -> (CallPorts, CallLife, u64, PortSet) {
    let (world, signer) = world();
    let world = Rc::new(world);
    let bucket = bucket_with_epochs(&world, &signer, 3).await;
    let keys: Vec<(u64, [u8; 32])> = (1..=epochs)
        .rev()
        .map(|epoch| (epoch, key_of(epoch)))
        .collect();
    let rotating = Rc::new(Rotating {
        world: world.clone(),
        signer: signer.clone(),
        bucket,
        next_epoch: Cell::new(4),
        rotations: Cell::new(rotations),
    });
    let set = PortSet::new(SimplePorts {
        signer: signer_answering(bucket, CHAIN, &keys),
        network: rotating,
        ..world.simple_ports()
    })
    .with_key_check(Rc::new(StubKeyCheck));
    let (ports, life) = call_on(&set, localnet());

    (ports, life, bucket, set)
}

/// A rotation between the read of the records and the read of the wrapped keys is a normal race:
/// the pair is read once more, and the opening goes on with the new epoch.
#[scenario]
async fn a_rotation_between_the_two_reads_is_read_again() {
    let (ports, _life, bucket, _set) = call_while_rotating(1, 4).await;

    let opened = ports
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap();

    assert_eq!(opened.len(), 4);
    assert_eq!(
        (1..=4)
            .filter(|epoch| held(&ports, bucket, *epoch).is_some())
            .count(),
        4
    );
}

/// A pair that still disagrees after the second read is the node's fault: nothing is put.
#[scenario]
async fn a_pair_that_still_disagrees_puts_nothing() {
    let (ports, _life, bucket, _set) = call_while_rotating(2, 5).await;

    let refused = ports
        .data_keys
        .open_bucket_keys(BucketId::new(bucket))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "node_answer_unreadable");
    assert_eq!(
        (1..=5)
            .filter(|epoch| held(&ports, bucket, *epoch).is_some())
            .count(),
        0
    );
}

/// The key check of an epoch is `HKDF-SHA256(K_e, "xs3/key-check/v1" || D)` (FORMAT.md §5): the
/// epoch 1 of bucket 7 of `aura-local-1` in the format's vectors (`owner-keys-v1.json`, bucket
/// "small"), whose whole file step 10 reads when xs3 joins x's closure.
#[scenario]
async fn the_stand_in_computes_the_key_check_of_a_vector() {
    let key: [u8; 32] =
        hex::decode("97025e028f224a780fee0ff602e3db5210685b95a458d022c0925218c144a969")
            .unwrap()
            .try_into()
            .unwrap();
    let expected =
        hex::decode("63ff321f830b5fc49bfa062f6023d53dd37454b126300aac1c1f1613285ff85b").unwrap();

    let computed = StubKeyCheck::of(CHAIN, id(7, 1), &key).unwrap();

    assert_eq!(computed.to_vec(), expected);
    // A chain id FORMAT.md §3 forbids has no key check, and none panics.
    for chain_id in [
        "",
        "has space",
        "caf\u{e9}",
        &"x".repeat(51),
        &"x".repeat(300),
    ] {
        assert_eq!(
            StubKeyCheck::of(chain_id, id(7, 1), &key),
            None,
            "{chain_id:?}"
        );
    }
}
