//! The key check of the s3 router (`S3KeyCheck`, the one the hosts install in their port set)
//! gives what the vectors of `xs3-format` say, `owner-keys-v1.json`: FORMAT.md §3 and §5, read
//! here by its path in the xs3 checkout (the closure of x pins it, decision R-22). The test lies
//! in a host, not in the router: a router compiles no `include_str!` (R-11) and has the tests
//! `contract` and `scenarios` only (R-4), and the browser's host runs its tests as WASM too. The
//! stand-in of the substitute (`StubKeyCheck`), which the scenarios of the framework use in place
//! of the format because only the s3 router depends on it (decision X-5), is held to the same
//! vectors here, and to the router's check, so the two cannot drift apart. Natively and as WASM:
//! `bin/test-scenarios.sh hosts/x-host-browser format_vectors`.
//!
//! The cases of `opening_negative` are the openings x must refuse before it asks the signer, whose
//! records are wrong and whose starting key is no key of any epoch: `BucketOpening::check` refuses
//! each, and no key is stored when the opening comes from a chain that holds such records. The
//! second case, two records of one epoch, cannot lie on a chain, which keeps one record for an
//! epoch, so it is run through the opening function only.

use std::cell::Cell;
use std::rc::Rc;

use async_trait::async_trait;

use aura_chain_sdk::aura::identity::v1::Custody;
use aura_chain_sdk::aura::xs3::v1::{Bucket, EpochKey, WrappedKey, WrappedKeys};
use serde_json::Value;
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Failure, KeyLabel, Network};
use x_fixture_router::XFixtureRouter;
use x_flow::CallFlow;
use x_ports::data_keys::{BucketId, DataKey, DataKeyId, Epoch};
use x_ports::port_set::{CallBinding, CallPorts, PortSet, SimplePorts};
use x_ports::signer::bucket_keys::{EpochRecord, WrappedKey as OpeningKey};
use x_ports::signer::{
    Approval, Approved, BucketOpening, KeyCheck, KeyInfo, OpenedAnswer, Signer, SignerRead,
    open_bucket_keys,
};
use x_ports_substitute::signer::{ScriptedOpening, StubKeyCheck};
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_router_s3::key_check::S3KeyCheck;
use x_scenario::scenario;

/// `vectors/owner-keys-v1.json` of `xs3-format`.
const VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-xs3/xs3/framework/xs3-format/vectors/owner-keys-v1.json"
));

/// The file as loose JSON: the tests read only the parts they assert (`buckets`,
/// `chain_id_negative` and `opening_negative`), so a part the format adds to the file changes
/// nothing here, and no assertion counts the parts.
fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("the vectors are JSON")
}

fn array<const N: usize>(value: &Value) -> [u8; N] {
    hex::decode(value.as_str().expect("a hex string"))
        .expect("hex")
        .try_into()
        .expect("the length the vector gives")
}

fn id(bucket: u64, epoch: u64) -> DataKeyId {
    DataKeyId::new(BucketId::new(bucket), Epoch::new(epoch).unwrap())
}

/// A chain, a bucket, an epoch, its key and its check.
type VectorEpoch = (String, u64, u64, [u8; 32], [u8; 32]);

/// Every epoch of every bucket of the vectors.
fn epochs() -> Vec<VectorEpoch> {
    let vectors = vectors();
    let mut epochs = Vec::new();

    for bucket in vectors["buckets"].as_array().unwrap() {
        for epoch in bucket["epochs"].as_array().unwrap() {
            epochs.push((
                bucket["chain_id"].as_str().unwrap().to_owned(),
                bucket["bucket_id"].as_u64().unwrap(),
                epoch["epoch"].as_u64().unwrap(),
                array::<32>(&epoch["k_e"]),
                array::<32>(&epoch["key_check"]),
            ));
        }
    }

    epochs
}

#[scenario]
async fn the_key_of_every_epoch_of_the_vectors_confirms_against_its_check() {
    let epochs = epochs();

    for (chain_id, bucket, epoch, key, check) in &epochs {
        let key = DataKey::from_bytes(*key);

        assert!(
            S3KeyCheck.confirms(chain_id, id(*bucket, *epoch), &key, check),
            "{chain_id} bucket {bucket} epoch {epoch}"
        );
    }
    assert!(epochs.len() >= 7, "the vectors have seven epochs or more");
}

#[scenario]
async fn the_check_of_an_epoch_confirms_no_other_key_chain_bucket_or_epoch() {
    for (chain_id, bucket, epoch, key, check) in epochs() {
        let own = DataKey::from_bytes(key);
        let mut other_key = key;
        other_key[0] ^= 1;
        let other_key = DataKey::from_bytes(other_key);

        assert!(!S3KeyCheck.confirms(&chain_id, id(bucket, epoch), &other_key, &check));
        assert!(!S3KeyCheck.confirms("aura-other-1", id(bucket, epoch), &own, &check));
        assert!(!S3KeyCheck.confirms(&chain_id, id(bucket + 1, epoch), &own, &check));
        assert!(!S3KeyCheck.confirms(&chain_id, id(bucket, epoch + 1), &own, &check));
        let mut other_check = check;
        other_check[31] ^= 1;
        assert!(!S3KeyCheck.confirms(&chain_id, id(bucket, epoch), &own, &other_check));
    }
}

/// A chain id that FORMAT.md §3 forbids has no domain, so no key confirms against it, whatever the
/// check says.
#[scenario]
async fn a_chain_id_the_format_forbids_confirms_nothing() {
    let vectors = vectors();
    let negatives = vectors["chain_id_negative"].as_array().unwrap();
    assert_eq!(negatives.len(), 6);
    let (_, bucket, epoch, key, check) = epochs().remove(0);

    for negative in negatives {
        let chain_id =
            String::from_utf8(hex::decode(negative["chain_id_utf8"].as_str().unwrap()).unwrap())
                .unwrap();

        assert!(
            !S3KeyCheck.confirms(
                &chain_id,
                id(bucket, epoch),
                &DataKey::from_bytes(key),
                &check
            ),
            "{}",
            negative["description"]
        );
    }
}

/// The stand-in computes the check of the vectors, byte for byte, and agrees with the router's
/// check on every case above.
#[scenario]
async fn the_stand_in_of_the_substitute_computes_the_check_of_the_vectors() {
    for (chain_id, bucket, epoch, key, check) in epochs() {
        assert_eq!(
            StubKeyCheck::of(&chain_id, id(bucket, epoch), &key),
            Some(check),
            "{chain_id} bucket {bucket} epoch {epoch}"
        );
        let key = DataKey::from_bytes(key);
        assert_eq!(
            StubKeyCheck.confirms(&chain_id, id(bucket, epoch), &key, &check),
            S3KeyCheck.confirms(&chain_id, id(bucket, epoch), &key, &check)
        );
    }

    let vectors = vectors();
    for negative in vectors["chain_id_negative"].as_array().unwrap() {
        let chain_id =
            String::from_utf8(hex::decode(negative["chain_id_utf8"].as_str().unwrap()).unwrap())
                .unwrap();

        assert_eq!(
            StubKeyCheck::of(&chain_id, id(1, 1), &[0; 32]),
            None,
            "{}",
            negative["description"]
        );
    }
}

fn record_of(record: &Value) -> EpochRecord {
    EpochRecord {
        epoch: record["epoch"].as_u64().unwrap(),
        key_check: array(&record["key_check"]),
        previous_epoch: record["previous_epoch"].as_u64().unwrap(),
        previous: hex::decode(record["previous"].as_str().unwrap()).unwrap(),
    }
}

fn opening_of(case: &Value) -> BucketOpening {
    BucketOpening {
        chain_id: case["builds_on"]["chain_id"].as_str().unwrap().to_owned(),
        bucket: BucketId::new(case["builds_on"]["bucket_id"].as_u64().unwrap()),
        records: case["records"]
            .as_array()
            .unwrap()
            .iter()
            .map(record_of)
            .collect(),
        wrapped_keys: vec![OpeningKey {
            enc: [1; 32],
            ciphertext: [1; 48],
            tag: [1; 16],
        }],
    }
}

fn opening_negative() -> Vec<Value> {
    let cases = vectors()["opening_negative"].as_array().unwrap().clone();
    assert!(
        cases.len() >= 2,
        "the vectors have two cases of a refused opening or more"
    );

    cases
}

#[scenario]
async fn an_opening_the_vectors_refuse_is_refused_before_the_signer_is_asked() {
    // A signer that holds no opening of any bucket: were it asked, the refusal would be its own
    // `key_not_found`, not the opening's `approval_invalid`.
    let signer = SubstituteSigner::with_keys(&["alice"]);

    for case in opening_negative() {
        let opening = opening_of(&case);

        let checked = opening.check().unwrap_err();
        let opened = open_bucket_keys(&signer, &opening, &S3KeyCheck)
            .await
            .unwrap_err();

        assert_eq!(checked.code, "approval_invalid", "{}", case["description"]);
        assert_eq!(opened.code, "approval_invalid", "{}", case["description"]);
    }
}

fn call_on(set: &PortSet) -> (CallPorts, x_ports::port_set::CallLife) {
    set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: Vec::new(),
            cancellation: Cancellation::new(),
        })),
    })
}

/// A signer that opens the bucket it was scripted for, and counts how often it was asked to.
struct CountingSigner {
    inner: SubstituteSigner,
    asked: Cell<usize>,
}

#[async_trait(?Send)]
impl SignerRead for CountingSigner {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.inner.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.inner.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for CountingSigner {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        self.inner.approve(approval).await
    }

    async fn open_bucket_keys(&self, opening: &BucketOpening) -> Result<OpenedAnswer, Failure> {
        self.asked.set(self.asked.get() + 1);

        self.inner.open_bucket_keys(opening).await
    }
}

/// The first case on a chain: epochs 2 and 3 with the records of the case, the link of epoch 2 to
/// an epoch 1 that has none. The signer, which would open the bucket if it were asked, is never
/// asked, and nothing is stored, whichever epoch is looked for.
#[scenario]
async fn a_chain_with_the_records_of_a_refused_opening_stores_no_key() {
    let world = ExampleWorld::new();
    let case = &opening_negative()[0];
    let id = world.xs3.script_bucket(
        "acme",
        Bucket {
            name: "negative".to_owned(),
            r#ref: "bnegnegnegnegnegnegnegneg".to_owned(),
            custody: Custody::Owner as i32,
            epoch: 3,
            ..Bucket::default()
        },
    );
    let records: Vec<EpochKey> = case["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(record_of)
        .map(|record| EpochKey {
            epoch: record.epoch,
            key_check: record.key_check.to_vec().into(),
            previous: record.previous.into(),
            previous_epoch: record.previous_epoch,
        })
        .collect();
    world.xs3.script_keys(
        id,
        records,
        WrappedKeys {
            epoch: 3,
            wrapped_keys: vec![WrappedKey {
                enc: vec![1; 32].into(),
                ciphertext: vec![1; 48].into(),
                tag: vec![1; 16].into(),
            }],
        },
    );
    let chain = Network::built_in(LOCALNET).unwrap().chain_id;
    let signer = Rc::new(CountingSigner {
        inner: SubstituteSigner::with_keys(&["alice"]).opening(
            BucketId::new(id),
            ScriptedOpening {
                chain_id: chain,
                keys: vec![(3, [3; 32]), (2, [2; 32])],
            },
        ),
        asked: Cell::new(0),
    });
    let set = PortSet::new(SimplePorts {
        signer: signer.clone(),
        ..world.simple_ports()
    })
    .with_key_check(Rc::new(S3KeyCheck));
    let (ports, _life) = call_on(&set);

    let refused = ports
        .data_keys
        .open_bucket_keys(BucketId::new(id))
        .await
        .unwrap_err();

    // The records are the chain's, not the caller's: off the shape of XS3 they are the node's fault.
    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
    assert!(refused.message.contains("link of epoch 2"), "{refused:?}");
    assert_eq!(signer.asked.get(), 0, "the signer is never asked");
    for epoch in 1..=3 {
        let held = ports
            .data_keys
            .with_key(self::id(id, epoch), |key| key.as_bytes()[0])
            .unwrap();
        assert_eq!(held, None, "epoch {epoch}");
    }
}

/// The key of an epoch whose record was made on another chain does not open: the key check of the
/// router is of the chain of the bucket, whatever the signer says of the chain it opened on.
#[scenario]
async fn a_key_whose_record_was_made_for_another_chain_is_not_confirmed_by_the_router_s_check() {
    let world = ExampleWorld::new();
    let chain = Network::built_in(LOCALNET).unwrap().chain_id;
    let id_of = |bucket: u64, epoch: u64| self::id(bucket, epoch);
    let key = |epoch: u8| [epoch; 32];
    let bucket = world.xs3.script_bucket(
        "acme",
        Bucket {
            name: "elsewhere".to_owned(),
            r#ref: "belsewhereelsewhereelsewh".to_owned(),
            custody: Custody::Owner as i32,
            epoch: 2,
            ..Bucket::default()
        },
    );
    let check = |chain: &str, epoch: u8| {
        StubKeyCheck::of(chain, id_of(bucket, u64::from(epoch)), &key(epoch))
            .unwrap()
            .to_vec()
    };
    world.xs3.script_keys(
        bucket,
        vec![
            // Epoch 1 was made on another chain: its record is not the check of this one.
            EpochKey {
                epoch: 1,
                key_check: check("aura-other-1", 1).into(),
                ..EpochKey::default()
            },
            EpochKey {
                epoch: 2,
                key_check: check(&chain, 2).into(),
                previous: vec![2; 72].into(),
                previous_epoch: 1,
            },
        ],
        WrappedKeys {
            epoch: 2,
            wrapped_keys: vec![WrappedKey {
                enc: vec![1; 32].into(),
                ciphertext: vec![1; 48].into(),
                tag: vec![1; 16].into(),
            }],
        },
    );
    let signer = Rc::new(SubstituteSigner::with_keys(&["alice"]).opening(
        BucketId::new(bucket),
        ScriptedOpening {
            chain_id: chain.clone(),
            keys: vec![(2, key(2)), (1, key(1))],
        },
    ));
    let flow = CallFlow::new(
        SimplePorts {
            signer,
            ..world.simple_ports()
        },
        world.networks(),
    )
    .with_key_check(Rc::new(S3KeyCheck))
    .mount::<XFixtureRouter>();

    let refused = flow
        .call(x_flow::CallOptions {
            operation_id: "fixture.query.open".to_owned(),
            request: serde_json::json!({ "bucket": bucket }),
            network: Some(ExampleWorld::NETWORK.to_owned()),
            key: None,
            cancellation: Cancellation::new(),
            person: x_flow::PersonAtHost::nobody(),
        })
        .await
        .unwrap_err();

    assert_eq!(refused.code, "answer_unreadable", "{refused:?}");
}
