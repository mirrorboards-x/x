//! Scenarios of the router `s3` through the call flow, on the substitute ports of the world of
//! the examples (T-28). Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-s3 scenarios`.
//!
//! - every example gives its response;
//! - `ls` gives the buckets of the acting identity's organization, those of an identity in its
//!   space included, with their states, in the order of their names, and leaves out a tombstone;
//!   a key of no identity and a call without a key are refused;
//! - a bucket is named `xs3://<target>` and in no other form: the bare address or ref is
//!   refused with a hint that names the form, before the chain is asked (XS-39);
//! - `bucket show` of a read-only bucket shows when it became read-only and the end of its grace,
//!   the latest of its retained replicas'; of an active one its leader and voting replicas; by
//!   address or by ref; an unknown bucket and a malformed or too long address are refused before
//!   or by the chain;
//! - `bucket replicas` gives the replicas in the chain's order;
//! - `bucket keys` refuses a bucket that is not of custody `owner`, and for one that is shows the
//!   records of its epochs and the tags of its wrapped keys, the tags that repeat, and a pair of
//!   reads that fell on two epochs;
//! - the end of the grace is `null` while any replica still learns or votes (XS-10): an active
//!   bucket with a retained replica, and a read-only one of `min_copies` 2 with an ASYNC voting
//!   replica and a retained one;
//! - a deleted bucket (all its replicas retained) and a tombstone, shown by its ref, are `deleted`
//!   and `destroyed`;
//! - what the chain gives that no chain gives (a name that is no label, a negative time or block
//!   height, a tag that is not 16 bytes, a check that is not 32) is `node_answer_unreadable`;
//! - the wrapped keys are read again once when their epoch is not the bucket's, and the answer
//!   says they disagree only when they still do;
//! - none of the four reads signs, sends or needs a port but the chain's.

use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::Custody;
use aura_chain_sdk::aura::xs3::v1::{
    Bucket, EpochKey, LeaseId, QueryBucketResponse, QueryEpochKeysResponse,
    QueryWrappedKeysResponse, Replica, ReplicaMode, ReplicaState, WrappedKey, WrappedKeys,
};
use serde_json::{Value, json};
use x_core::{Cancellation, KeyLabel};
use x_flow::{CallFlow, CallOptions, PersonAtHost, example_calls, run_example};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::signer::substitute_public_key;
use x_router_s3::XS3Router;
use x_router_s3::key_check::S3KeyCheck;
use x_scenario::scenario;

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks())
        .with_key_check(Rc::new(S3KeyCheck))
        .mount::<XS3Router>()
}

fn call(operation_id: &str, request: Value, key: Option<&str>) -> CallOptions {
    CallOptions {
        operation_id: operation_id.to_owned(),
        request,
        network: Some(ExampleWorld::NETWORK.to_owned()),
        key: key.map(|label| KeyLabel::parse(label).unwrap()),
        cancellation: Cancellation::new(),
        person: PersonAtHost::nobody(),
    }
}

/// A call of a bucket operation to the bucket `target`, written as the URI of XS-39.
fn bucket_call(operation: &str, target: &str) -> CallOptions {
    call(
        &format!("s3.bucket.query.{operation}"),
        json!({ "bucket": format!("xs3://{target}") }),
        None,
    )
}

fn addresses(listed: &Value) -> Vec<&str> {
    listed["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| bucket["address"].as_str().unwrap())
        .collect()
}

#[scenario]
async fn every_example_gives_its_response() {
    let operations = flow_on(&ExampleWorld::new()).operations();
    assert_eq!(operations.len(), 4, "ls, show, replicas and keys");

    for example in example_calls(&operations) {
        let world = ExampleWorld::new();
        let flow = flow_on(&world);

        run_example(&flow, &example, ExampleWorld::NETWORK, ExampleWorld::KEY)
            .await
            .unwrap();
    }
}

#[scenario]
async fn ls_gives_the_buckets_of_the_organization_with_their_states() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let listed = flow
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap();

    assert_eq!(listed["organization"], json!("acme"));
    assert_eq!(
        addresses(&listed),
        ["archive.acme", "docs.acme", "notes.acme", "vault.acme"]
    );
    let states: Vec<&Value> = listed["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| &bucket["state"])
        .collect();
    assert_eq!(
        states,
        [
            &json!("read_only"),
            &json!("active"),
            &json!("new"),
            &json!("active")
        ]
    );
    assert_eq!(listed["buckets"][1]["identity"], json!("acme"));
    assert_eq!(listed["buckets"][1]["custody"], json!("platform"));
    assert_eq!(listed["buckets"][3]["custody"], json!("owner"));
    assert_eq!(listed["buckets"][1]["id"], json!("1"));
    assert_eq!(
        listed["buckets"][1]["ref"],
        json!("bdocsdocsdocsdocsdocsdocs")
    );
}

#[scenario]
async fn ls_lists_the_buckets_of_an_identity_in_the_space_of_the_organization_too() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let listed = flow
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap();
    // The bucket of `acme/xyz` is listed under its identity, whose organization has its address.
    assert_eq!(listed["buckets"][2]["address"], json!("notes.acme"));
    assert_eq!(listed["buckets"][2]["identity"], json!("acme/xyz"));

    // The active key of another identity of `acme`, bob's, lists the same buckets: `ls` has no
    // flag of an identity.
    world
        .aura
        .add_owned_identity("acme/bob", "acme", &substitute_public_key("bob").address());
    let as_member = flow
        .call(call("s3.query.ls", json!({}), Some("bob")))
        .await
        .unwrap();

    assert_eq!(as_member["organization"], json!("acme"));
    assert_eq!(addresses(&as_member), addresses(&listed));
}

#[scenario]
async fn ls_refuses_a_key_of_no_identity_and_none_and_is_empty_without_buckets() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let as_bob = flow
        .call(call("s3.query.ls", json!({}), Some("bob")))
        .await
        .unwrap_err();
    let as_nobody = flow
        .call(call("s3.query.ls", json!({}), None))
        .await
        .unwrap_err();
    let with_a_flag = flow
        .call(call(
            "s3.query.ls",
            json!({"identity": "acme"}),
            Some("alice"),
        ))
        .await
        .unwrap_err();
    let empty = flow_on(&ExampleWorld::without_buckets())
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap();

    assert_eq!(as_bob.code, "key_without_identity");
    assert_eq!(as_nobody.code, "key_required");
    assert_eq!(with_a_flag.code, "invalid_request", "ls has no --identity");
    assert_eq!(empty["buckets"], json!([]));
}

#[scenario]
async fn ls_leaves_out_a_tombstone() {
    let world = ExampleWorld::new();
    world.xs3.script_bucket(
        "acme",
        Bucket {
            name: "gone".to_owned(),
            r#ref: "bgonegonegonegonegonegone".to_owned(),
            custody: Custody::Platform as i32,
            destroyed: true,
            ..Bucket::default()
        },
    );
    let flow = flow_on(&world);

    let listed = flow
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap();

    assert_eq!(addresses(&listed).len(), 4);
    assert!(!addresses(&listed).contains(&"gone.acme"));
}

#[scenario]
async fn bucket_show_of_a_read_only_bucket_shows_when_it_became_so_and_the_end_of_its_grace() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let shown = flow
        .call(bucket_call("show", "archive.acme"))
        .await
        .unwrap();

    assert_eq!(shown["summary"]["state"], json!("read_only"));
    assert_eq!(
        shown["read_only_since"],
        json!("2026-12-08T12:00:00.000000000Z")
    );
    assert_eq!(
        shown["grace_ends_at"],
        json!("2027-01-07T12:00:00.000000000Z")
    );
    assert_eq!(shown["leader"], Value::Null);
    assert_eq!(shown["replicas"][0]["replica_state"], json!("retained"));
    assert_eq!(
        shown["replicas"][0]["retained_until"],
        json!("2027-01-07T12:00:00.000000000Z")
    );
}

#[scenario]
async fn the_end_of_the_grace_is_the_latest_of_the_retained_replicas() {
    let world = ExampleWorld::new();
    let retained = |dseq: u64, until: i64| {
        let mut replica = Replica {
            bucket_id: 3,
            lease: Some(LeaseId {
                owner: "aura1owner".to_owned(),
                dseq,
                gseq: 1,
                oseq: 1,
                provider: "aura1provider".to_owned(),
                bseq: 0,
            }),
            state: ReplicaState::Retained as i32,
            mode: ReplicaMode::Sync as i32,
            retained_until: Some(Default::default()),
            ..Replica::default()
        };
        if let Some(time) = replica.retained_until.as_mut() {
            time.seconds = until;
        }

        replica
    };
    let later = ExampleWorld::ARCHIVE_READ_ONLY_SINCE + 40 * 24 * 60 * 60;
    world.xs3.script_replicas(
        3,
        vec![
            retained(
                13,
                ExampleWorld::ARCHIVE_READ_ONLY_SINCE + 30 * 24 * 60 * 60,
            ),
            retained(14, later),
        ],
    );
    let flow = flow_on(&world);

    let shown = flow
        .call(bucket_call("show", "archive.acme"))
        .await
        .unwrap();

    assert_eq!(
        shown["grace_ends_at"],
        json!("2027-01-17T12:00:00.000000000Z")
    );
}

#[scenario]
async fn bucket_show_of_an_active_bucket_has_a_leader_and_no_end_of_grace() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let shown = flow.call(bucket_call("show", "docs.acme")).await.unwrap();

    assert_eq!(shown["summary"]["state"], json!("active"));
    assert_eq!(shown["term"], json!("3"));
    assert_eq!(shown["epoch"], json!("1"));
    assert_eq!(shown["leader"]["dseq"], json!("11"));
    assert_eq!(shown["primary"]["dseq"], json!("11"));
    assert_eq!(shown["read_only_since"], Value::Null);
    assert_eq!(shown["grace_ends_at"], Value::Null);
    let leads: Vec<&Value> = shown["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|replica| &replica["leads"])
        .collect();
    assert_eq!(leads, [&json!(true), &json!(false)]);
}

#[scenario]
async fn a_bucket_is_shown_by_its_ref_as_by_its_address() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let by_address = flow.call(bucket_call("show", "vault.acme")).await.unwrap();
    let by_ref = flow
        .call(bucket_call("show", "bvaultvaultvaultvaultvaul"))
        .await
        .unwrap();

    assert_eq!(by_address, by_ref);
    assert_eq!(by_address["summary"]["address"], json!("vault.acme"));
    assert_eq!(
        by_address["expiry"],
        json!([{"prefix": "runs/", "days": 8}])
    );
}

#[scenario]
async fn an_unknown_or_malformed_bucket_is_refused() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let too_long = format!("{}.{}", "a".repeat(32), "b".repeat(32));

    let unknown = flow
        .call(bucket_call("show", "nothing.acme"))
        .await
        .unwrap_err();
    let no_ref = flow
        .call(bucket_call("show", "bnothingnothingnothingnot"))
        .await
        .unwrap_err();
    let malformed = flow
        .call(bucket_call("show", "Docs.acme"))
        .await
        .unwrap_err();
    let not_a_ref = flow
        .call(bucket_call("replicas", "docs"))
        .await
        .unwrap_err();
    let long = flow.call(bucket_call("keys", &too_long)).await.unwrap_err();

    assert_eq!(unknown.code, "bucket_not_found");
    assert_eq!(no_ref.code, "bucket_not_found");
    assert_eq!(malformed.code, "bucket_address_invalid");
    assert_eq!(not_a_ref.code, "bucket_ref_invalid");
    assert_eq!(long.code, "bucket_address_too_long");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn bucket_replicas_gives_the_replicas_in_the_order_of_the_chain() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let replicas = flow
        .call(bucket_call("replicas", "docs.acme"))
        .await
        .unwrap();
    let one = flow
        .call(bucket_call("replicas", "vault.acme"))
        .await
        .unwrap();

    let dseqs: Vec<&Value> = replicas["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|replica| &replica["lease"]["dseq"])
        .collect();
    assert_eq!(dseqs, [&json!("11"), &json!("12")]);
    assert_eq!(replicas["replicas"][0]["replica_state"], json!("voting"));
    assert_eq!(replicas["replicas"][0]["mode"], json!("sync"));
    assert_eq!(replicas["summary"]["address"], json!("docs.acme"));
    assert_eq!(one["replicas"].as_array().unwrap().len(), 1);
}

#[scenario]
async fn bucket_keys_refuses_a_bucket_that_is_not_of_custody_owner() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(bucket_call("keys", "docs.acme"))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("bucket_custody_not_owner", "conflict")
    );
    assert!(refused.message.contains("docs.acme"), "{refused:?}");
}

#[scenario]
async fn bucket_keys_shows_the_records_and_the_tags_of_an_owner_bucket() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "vault.acme")).await.unwrap();

    assert_eq!(keys["epoch"], json!("2"));
    assert_eq!(keys["max_recipients"], json!(256));
    let records = keys["records"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["epoch"], json!("2"));
    assert_eq!(records[1]["previous_epoch"], json!("1"));
    assert_eq!(records[1]["key_check"].as_str().unwrap().len(), 64);
    assert_eq!(keys["wrapped_keys"]["epoch"], json!("2"));
    assert_eq!(
        keys["wrapped_keys"]["tags"],
        json!(["a1".repeat(16), "b2".repeat(16)])
    );
    assert_eq!(keys["repeated_tags"], json!([]));
    assert_eq!(keys["epochs_disagree"], json!(false));
}

#[scenario]
async fn bucket_keys_names_the_tags_that_repeat_and_wrapped_keys_of_another_epoch() {
    let world = ExampleWorld::new();
    let wrapped = |fill: u8| WrappedKey {
        enc: vec![fill; 32].into(),
        ciphertext: vec![fill; 48].into(),
        tag: vec![fill; 16].into(),
    };
    let id = world.xs3.script_bucket(
        "acme",
        Bucket {
            name: "twice".to_owned(),
            r#ref: "btwicetwicetwicetwicetwic".to_owned(),
            custody: Custody::Owner as i32,
            epoch: 3,
            ..Bucket::default()
        },
    );
    world.xs3.script_keys(
        id,
        vec![EpochKey {
            epoch: 3,
            key_check: vec![3; 32].into(),
            previous: vec![3; 72].into(),
            previous_epoch: 2,
        }],
        WrappedKeys {
            epoch: 2,
            wrapped_keys: vec![wrapped(7), wrapped(8), wrapped(7)],
        },
    );
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "twice.acme")).await.unwrap();

    assert_eq!(keys["repeated_tags"], json!(["07".repeat(16)]));
    assert_eq!(keys["epochs_disagree"], json!(true));
    assert_eq!(keys["wrapped_keys"]["tags"].as_array().unwrap().len(), 3);
}

#[scenario]
async fn an_owner_bucket_before_its_first_key_has_no_records_and_no_keys() {
    let world = ExampleWorld::new();
    world.xs3.script_bucket(
        "acme",
        Bucket {
            name: "fresh".to_owned(),
            r#ref: "bfreshfreshfreshfreshfres".to_owned(),
            custody: Custody::Owner as i32,
            ..Bucket::default()
        },
    );
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "fresh.acme")).await.unwrap();

    assert_eq!(keys["summary"]["state"], json!("new"));
    assert_eq!(keys["epoch"], json!("0"));
    assert_eq!(keys["records"], json!([]));
    assert_eq!(keys["wrapped_keys"], json!({"epoch": "0", "tags": []}));
}

#[scenario]
async fn no_read_of_the_router_changes_anything() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    for (operation, request, key) in [
        ("s3.query.ls", json!({}), Some("alice")),
        (
            "s3.bucket.query.show",
            json!({"bucket": "xs3://docs.acme"}),
            None,
        ),
        (
            "s3.bucket.query.replicas",
            json!({"bucket": "xs3://docs.acme"}),
            None,
        ),
        (
            "s3.bucket.query.keys",
            json!({"bucket": "xs3://vault.acme"}),
            None,
        ),
    ] {
        flow.call(call(operation, request, key)).await.unwrap();
    }

    assert!(!world.network.calls().is_empty());
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// A bucket of `acme` the world scripted for the scenario: the number it got.
fn scripted(world: &ExampleWorld, name: &str, r#ref: &str, bucket: Bucket) -> u64 {
    world.xs3.script_bucket(
        "acme",
        Bucket {
            name: name.to_owned(),
            r#ref: r#ref.to_owned(),
            custody: if bucket.custody == 0 {
                Custody::Platform as i32
            } else {
                bucket.custody
            },
            ..bucket
        },
    )
}

/// A replica of `bucket_id` at the lease `dseq`, in `state` and `mode`, retained until `until`.
fn replica_of(
    bucket_id: u64,
    dseq: u64,
    state: ReplicaState,
    mode: ReplicaMode,
    until: Option<i64>,
) -> Replica {
    let mut replica = Replica {
        bucket_id,
        lease: Some(LeaseId {
            owner: "aura1owner".to_owned(),
            dseq,
            gseq: 1,
            oseq: 1,
            provider: "aura1provider".to_owned(),
            bseq: 0,
        }),
        state: state as i32,
        mode: mode as i32,
        ..Replica::default()
    };
    if let Some(seconds) = until {
        replica.retained_until = Some(Default::default());
        if let Some(time) = replica.retained_until.as_mut() {
            time.seconds = seconds;
        }
    }

    replica
}

fn read_only_since(bucket: &mut Bucket, seconds: i64) {
    bucket.read_only_since = Some(Default::default());
    if let Some(time) = bucket.read_only_since.as_mut() {
        time.seconds = seconds;
    }
}

const LATER: i64 = ExampleWorld::ARCHIVE_READ_ONLY_SINCE + 30 * 24 * 60 * 60;

#[scenario]
async fn an_active_bucket_with_a_retained_replica_shows_no_end_of_grace() {
    let world = ExampleWorld::new();
    world.xs3.script_replicas(
        1,
        vec![
            replica_of(1, 11, ReplicaState::Voting, ReplicaMode::Sync, None),
            replica_of(
                1,
                15,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(LATER),
            ),
        ],
    );
    let flow = flow_on(&world);

    let shown = flow.call(bucket_call("show", "docs.acme")).await.unwrap();

    assert_eq!(shown["summary"]["state"], json!("active"));
    assert_eq!(shown["grace_ends_at"], Value::Null);
    assert_eq!(
        shown["replicas"][1]["retained_until"],
        json!("2027-01-07T12:00:00.000000000Z")
    );
}

#[scenario]
async fn a_read_only_bucket_with_a_voting_async_replica_and_a_retained_one_shows_no_end_of_grace() {
    let world = ExampleWorld::new();
    let mut bucket = Bucket {
        term: 2,
        min_copies: 2,
        epoch: 1,
        ..Bucket::default()
    };
    read_only_since(&mut bucket, ExampleWorld::ARCHIVE_READ_ONLY_SINCE);
    let id = scripted(&world, "pair", "bpairpairpairpairpairpair", bucket);
    world.xs3.script_replicas(
        id,
        vec![
            replica_of(id, 21, ReplicaState::Voting, ReplicaMode::Async, None),
            replica_of(
                id,
                22,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(LATER),
            ),
        ],
    );
    let flow = flow_on(&world);

    let shown = flow.call(bucket_call("show", "pair.acme")).await.unwrap();

    assert_eq!(shown["summary"]["state"], json!("read_only"));
    assert_eq!(shown["grace_ends_at"], Value::Null);
}

#[scenario]
async fn a_deleted_bucket_is_deleted_and_its_grace_ends_with_its_last_replica() {
    let world = ExampleWorld::new();
    let id = scripted(
        &world,
        "gone",
        "bgonegonegonegonegonegone",
        Bucket {
            term: 2,
            epoch: 1,
            deleted: true,
            ..Bucket::default()
        },
    );
    world.xs3.script_replicas(
        id,
        vec![
            replica_of(
                id,
                31,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(LATER),
            ),
            replica_of(
                id,
                32,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(LATER + 86_400),
            ),
        ],
    );
    let flow = flow_on(&world);

    let shown = flow.call(bucket_call("show", "gone.acme")).await.unwrap();
    let listed = flow
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap();

    assert_eq!(shown["summary"]["state"], json!("deleted"));
    assert_eq!(
        shown["grace_ends_at"],
        json!("2027-01-08T12:00:00.000000000Z")
    );
    assert!(
        addresses(&listed).contains(&"gone.acme"),
        "a deleted bucket is listed"
    );
}

#[scenario]
async fn a_tombstone_is_destroyed_and_is_shown_by_its_ref() {
    let world = ExampleWorld::new();
    scripted(
        &world,
        "dead",
        "bdeaddeaddeaddeaddeaddead",
        Bucket {
            term: 2,
            epoch: 1,
            destroyed: true,
            ..Bucket::default()
        },
    );
    let flow = flow_on(&world);

    let shown = flow
        .call(bucket_call("show", "bdeaddeaddeaddeaddeaddead"))
        .await
        .unwrap();

    assert_eq!(shown["summary"]["state"], json!("destroyed"));
    assert_eq!(shown["grace_ends_at"], Value::Null);
    assert_eq!(shown["replicas"], json!([]));
}

#[scenario]
async fn a_chain_bucket_name_that_is_no_label_is_node_answer_unreadable() {
    let world = ExampleWorld::new();
    scripted(
        &world,
        "Not A Label",
        "bbadbadbadbadbadbadbadbad",
        Bucket {
            epoch: 1,
            ..Bucket::default()
        },
    );
    let flow = flow_on(&world);

    let shown = flow
        .call(bucket_call("show", "bbadbadbadbadbadbadbadbad"))
        .await
        .unwrap_err();
    let listed = flow
        .call(call("s3.query.ls", json!({}), Some("alice")))
        .await
        .unwrap_err();

    assert_eq!(shown.code, "node_answer_unreadable", "{shown:?}");
    assert_eq!(listed.code, "node_answer_unreadable", "{listed:?}");
}

#[scenario]
async fn a_negative_time_or_height_from_the_chain_is_node_answer_unreadable() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let mut height = replica_of(1, 11, ReplicaState::Voting, ReplicaMode::Sync, None);
    height.voting_since = -1;
    let mut nanos = replica_of(
        3,
        13,
        ReplicaState::Retained,
        ReplicaMode::Sync,
        Some(LATER),
    );
    if let Some(time) = nanos.retained_until.as_mut() {
        time.nanos = -1;
    }
    let mut before = replica_of(3, 13, ReplicaState::Retained, ReplicaMode::Sync, Some(-5));
    before.bucket_id = 3;
    world.xs3.script_replicas(1, vec![height]);
    world.xs3.script_replicas(3, vec![nanos]);

    let negative_height = flow
        .call(bucket_call("show", "docs.acme"))
        .await
        .unwrap_err();
    let negative_nanos = flow
        .call(bucket_call("replicas", "archive.acme"))
        .await
        .unwrap_err();
    world.xs3.script_replicas(3, vec![before]);
    let negative_seconds = flow
        .call(bucket_call("show", "archive.acme"))
        .await
        .unwrap_err();

    for refused in [negative_height, negative_nanos, negative_seconds] {
        assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
    }
}

#[scenario]
async fn a_negative_time_of_a_bucket_is_node_answer_unreadable() {
    let world = ExampleWorld::new();
    let mut bucket = Bucket {
        term: 2,
        epoch: 1,
        ..Bucket::default()
    };
    read_only_since(&mut bucket, 1);
    if let Some(time) = bucket.read_only_since.as_mut() {
        time.nanos = -7;
    }
    scripted(&world, "late", "blatelatelatelatelatelate", bucket);
    let flow = flow_on(&world);

    let refused = flow
        .call(bucket_call("show", "late.acme"))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
}

#[scenario]
async fn a_tag_that_is_not_16_bytes_or_a_check_that_is_not_32_is_node_answer_unreadable() {
    let world = ExampleWorld::new();
    let bucket = |name: &str, r#ref: &str| {
        scripted(
            &world,
            name,
            r#ref,
            Bucket {
                custody: Custody::Owner as i32,
                epoch: 1,
                ..Bucket::default()
            },
        )
    };
    let key = |tag: usize| WrappedKey {
        enc: vec![1; 32].into(),
        ciphertext: vec![1; 48].into(),
        tag: vec![1; tag].into(),
    };
    let short_tag = bucket("shorttag", "bshorttagshorttagshorttag");
    world.xs3.script_keys(
        short_tag,
        vec![EpochKey {
            epoch: 1,
            key_check: vec![1; 32].into(),
            ..EpochKey::default()
        }],
        WrappedKeys {
            epoch: 1,
            wrapped_keys: vec![key(15)],
        },
    );
    let short_check = bucket("shortcheck", "bshortcheckshortcheckshor");
    world.xs3.script_keys(
        short_check,
        vec![EpochKey {
            epoch: 1,
            key_check: vec![1; 31].into(),
            ..EpochKey::default()
        }],
        WrappedKeys {
            epoch: 1,
            wrapped_keys: vec![key(16)],
        },
    );
    let flow = flow_on(&world);

    let tag = flow
        .call(bucket_call("keys", "shorttag.acme"))
        .await
        .unwrap_err();
    let check = flow
        .call(bucket_call("keys", "shortcheck.acme"))
        .await
        .unwrap_err();

    assert_eq!(tag.code, "node_answer_unreadable", "{tag:?}");
    assert_eq!(check.code, "node_answer_unreadable", "{check:?}");
}

#[scenario]
async fn a_name_that_is_no_address_and_no_ref_says_both_forms() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow.call(bucket_call("show", "docs")).await.unwrap_err();

    assert_eq!(refused.code, "bucket_ref_invalid");
    assert!(
        refused.message.contains("<name>.<organization>"),
        "{refused:?}"
    );
    assert!(refused.message.contains("ref"), "{refused:?}");
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn a_name_over_32_characters_is_refused_before_the_chain_is_asked() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(bucket_call("show", &format!("{}.acme", "a".repeat(33))))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_address_invalid", "{refused:?}");
    assert!(world.network.calls().is_empty());
}

/// The wrapped keys of `vault.acme` as the chain keeps them, for a handler that answers them in
/// place of the node's: epoch `epoch`, the two tags of the world.
fn wrapped_of_epoch(epoch: u64) -> QueryWrappedKeysResponse {
    let key = |fill: u8| WrappedKey {
        enc: vec![fill; 32].into(),
        ciphertext: vec![fill; 48].into(),
        tag: vec![fill; 16].into(),
    };

    QueryWrappedKeysResponse {
        wrapped_keys: Some(WrappedKeys {
            epoch,
            wrapped_keys: vec![key(0xa1), key(0xb2)],
        }),
    }
}

#[scenario]
async fn wrapped_keys_of_a_rotation_between_the_reads_are_read_again_and_agree() {
    let world = ExampleWorld::new();
    let asked = Rc::new(std::cell::Cell::new(0));
    let counter = asked.clone();
    // The first answer is of the epoch before the rotation, the second of the bucket's own.
    world
        .node
        .answer_query(x_ports::chain::xs3::WRAPPED_KEYS, move |_request| {
            counter.set(counter.get() + 1);

            Ok(wrapped_of_epoch(if counter.get() == 1 { 1 } else { 2 }))
        });
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "vault.acme")).await.unwrap();

    assert_eq!(asked.get(), 2, "read once more");
    assert_eq!(keys["epochs_disagree"], json!(false));
    assert_eq!(keys["wrapped_keys"]["epoch"], json!("2"));
}

#[scenario]
async fn wrapped_keys_that_still_disagree_after_a_second_read_are_reported() {
    let world = ExampleWorld::new();
    let asked = Rc::new(std::cell::Cell::new(0));
    let counter = asked.clone();
    world
        .node
        .answer_query(x_ports::chain::xs3::WRAPPED_KEYS, move |_request| {
            counter.set(counter.get() + 1);

            Ok(wrapped_of_epoch(1))
        });
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "vault.acme")).await.unwrap();

    assert_eq!(asked.get(), 2, "read once more, and no more");
    assert_eq!(keys["epochs_disagree"], json!(true));
}

#[scenario]
async fn a_read_only_bucket_with_a_learning_replica_and_a_retained_one_shows_no_end_of_grace() {
    let world = ExampleWorld::new();
    let mut bucket = Bucket {
        term: 2,
        epoch: 1,
        ..Bucket::default()
    };
    read_only_since(&mut bucket, ExampleWorld::ARCHIVE_READ_ONLY_SINCE);
    let id = scripted(&world, "learn", "blearnlearnlearnlearnlear", bucket);
    world.xs3.script_replicas(
        id,
        vec![
            replica_of(id, 41, ReplicaState::Learning, ReplicaMode::Sync, None),
            replica_of(
                id,
                42,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(LATER),
            ),
        ],
    );
    let flow = flow_on(&world);

    let shown = flow.call(bucket_call("show", "learn.acme")).await.unwrap();

    assert_eq!(shown["summary"]["state"], json!("read_only"));
    assert_eq!(shown["grace_ends_at"], Value::Null);
}

#[scenario]
async fn a_time_of_a_second_or_more_of_nanoseconds_is_node_answer_unreadable() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let at = |nanos: i32| {
        let mut replica = replica_of(
            3,
            13,
            ReplicaState::Retained,
            ReplicaMode::Sync,
            Some(LATER),
        );
        if let Some(time) = replica.retained_until.as_mut() {
            time.nanos = nanos;
        }

        vec![replica]
    };

    world.xs3.script_replicas(3, at(999_999_999));
    let last = flow
        .call(bucket_call("show", "archive.acme"))
        .await
        .unwrap();
    world.xs3.script_replicas(3, at(1_000_000_000));
    let second = flow
        .call(bucket_call("replicas", "archive.acme"))
        .await
        .unwrap_err();
    world.xs3.script_replicas(3, at(i32::MAX));
    let more = flow
        .call(bucket_call("show", "archive.acme"))
        .await
        .unwrap_err();

    assert_eq!(
        last["grace_ends_at"],
        json!("2027-01-07T12:00:00.999999999Z")
    );
    assert_eq!(second.code, "node_answer_unreadable", "{second:?}");
    assert_eq!(more.code, "node_answer_unreadable", "{more:?}");
}

/// The keys of `vault.acme` as a rotation between the reads leaves them: the first wrapped keys
/// are of epoch 1 and so disagree with the bucket of epoch 2, and when the three are read again
/// the bucket, its records and its wrapped keys answer as after a rotation to epoch 3 (a third
/// record). Every query of the module is answered by the test, so a
/// read that is not made again keeps the answer before the rotation.
#[scenario]
async fn a_rotation_between_the_reads_changes_the_bucket_the_records_and_the_keys_read_again() {
    let world = ExampleWorld::new();
    let before = world.xs3.bucket(2).unwrap();
    let after = Bucket {
        epoch: 3,
        ..before.clone()
    };
    let record = |epoch: u64| EpochKey {
        epoch,
        key_check: vec![epoch as u8; 32].into(),
        previous: if epoch == 1 {
            Vec::new().into()
        } else {
            vec![epoch as u8; 72].into()
        },
        previous_epoch: epoch - 1,
    };
    let calls = Rc::new(std::cell::Cell::new(0));
    let counter = calls.clone();
    world
        .node
        .answer_query(x_ports::chain::xs3::BUCKET, move |_request| {
            Ok(QueryBucketResponse {
                bucket: Some(after.clone()),
                stale: false,
            })
        });
    world
        .node
        .answer_query(x_ports::chain::xs3::EPOCH_KEYS, move |_request| {
            counter.set(counter.get() + 1);
            let epochs = if counter.get() == 1 { 2 } else { 3 };

            Ok(QueryEpochKeysResponse {
                epoch_keys: (1..=epochs).map(record).collect(),
                pagination: None,
            })
        });
    let asked = Rc::new(std::cell::Cell::new(0));
    let wrapped = asked.clone();
    world
        .node
        .answer_query(x_ports::chain::xs3::WRAPPED_KEYS, move |_request| {
            wrapped.set(wrapped.get() + 1);

            Ok(wrapped_of_epoch(if wrapped.get() == 1 { 1 } else { 3 }))
        });
    let flow = flow_on(&world);

    let keys = flow.call(bucket_call("keys", "vault.acme")).await.unwrap();

    assert_eq!(
        (calls.get(), asked.get()),
        (2, 2),
        "all three read once more"
    );
    assert_eq!(keys["epoch"], json!("3"), "the bucket of the second read");
    assert_eq!(keys["records"].as_array().unwrap().len(), 3);
    assert_eq!(keys["wrapped_keys"]["epoch"], json!("3"));
    assert_eq!(keys["epochs_disagree"], json!(false));
}

#[scenario]
async fn a_bare_address_or_ref_is_refused_with_the_hint_that_names_the_form() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let bare = |operation: &str, bucket: &str| {
        call(
            &format!("s3.bucket.query.{operation}"),
            json!({ "bucket": bucket }),
            None,
        )
    };

    for operation in ["show", "replicas", "keys"] {
        let address = flow.call(bare(operation, "docs.acme")).await.unwrap_err();
        let reference = flow
            .call(bare(operation, "bvaultvaultvaultvaultvaul"))
            .await
            .unwrap_err();

        assert_eq!(address.code, "bucket_uri_invalid", "{operation}");
        assert!(
            address.message.contains("`xs3://docs.acme`"),
            "{operation}: {address:?}"
        );
        assert_eq!(reference.code, "bucket_uri_invalid", "{operation}");
        assert!(
            reference
                .message
                .contains("`xs3://bvaultvaultvaultvaultvaul`"),
            "{operation}: {reference:?}"
        );
    }
    // A text that is no target either gets the form with an example, and the wrong schemes too.
    let nothing = flow.call(bare("show", "docs")).await.unwrap_err();
    let upper = flow
        .call(bare("show", "XS3://docs.acme"))
        .await
        .unwrap_err();
    let other = flow
        .call(bare("show", "https://docs.acme"))
        .await
        .unwrap_err();
    for refused in [&nothing, &upper, &other] {
        assert_eq!(refused.code, "bucket_uri_invalid", "{refused:?}");
        assert!(refused.message.contains("`xs3://docs.acme`"), "{refused:?}");
    }
    // The bare form was refused before the chain was asked.
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn a_bucket_uri_with_a_key_or_no_target_is_refused_before_the_chain_is_asked() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let with_key = flow
        .call(bucket_call("show", "docs.acme/umowy/q4.pdf"))
        .await
        .unwrap_err();
    let trailing = flow
        .call(bucket_call("show", "docs.acme/"))
        .await
        .unwrap_err();
    let empty = flow.call(bucket_call("show", "")).await.unwrap_err();
    let upper = flow
        .call(bucket_call("show", "Docs.acme"))
        .await
        .unwrap_err();

    assert_eq!(with_key.code, "bucket_uri_invalid", "{with_key:?}");
    assert!(
        with_key.message.contains("bucket-uri-has-key"),
        "{with_key:?}"
    );
    assert_eq!(trailing.code, "bucket_uri_invalid", "{trailing:?}");
    assert_eq!(empty.code, "bucket_address_invalid", "{empty:?}");
    assert!(empty.message.contains("empty-target"), "{empty:?}");
    assert_eq!(upper.code, "bucket_address_invalid", "{upper:?}");
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn an_xs3_uri_names_a_bucket_by_address_or_by_ref() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let by_address = flow.call(bucket_call("show", "vault.acme")).await.unwrap();
    let by_ref = flow
        .call(bucket_call("show", "bvaultvaultvaultvaultvaul"))
        .await
        .unwrap();

    assert_eq!(by_address, by_ref);
    assert_eq!(
        by_address["summary"]["ref"],
        json!("bvaultvaultvaultvaultvaul")
    );
}

#[scenario]
async fn the_refusal_of_a_long_address_says_what_the_spec_shows() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(bucket_call(
            "show",
            "customer-support-agent-memory-01.international-holdings-of-europe",
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_address_too_long");
    assert_eq!(
        refused.message,
        "customer-support-agent-memory-01.international-holdings-of-europe has 65 characters; \
         S3 allows 63. This organization leaves 30 characters for a bucket name. Use a shorter \
         name."
    );
    assert!(world.network.calls().is_empty());
}
