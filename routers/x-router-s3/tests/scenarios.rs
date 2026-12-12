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
//! - `mb` plans a new bucket (XS-39): every flag resolved, with its defaults and where each came
//!   from (XS-75, `platform` and `true`), the address boundary, the notes and warnings of XS-29
//!   and XS-30, the hosting grant shown when it is missing, and the refusals that need no chain
//!   first, `min_copies_without_backup` among them;
//! - the command makes the bucket through the hosting account, with `min_copies`, custody and
//!   `require_tee` written out; swaps exactly the ACT the hosting account lacks, by the active key
//!   directly (BU-30), and waits for the module's epoch; the plan shows the gas and fee of each
//!   transaction and binds the shortfall and the ceiling of the burn at a price at most 1% below
//!   the oracle's (decision H1), so a price that stays in its cell is no `plan_changed` and one
//!   that falls past the ceiling is `swap_price_moved`; it reports a swap the module cancels, one
//!   that falls short, a create over its assumed gas or refused after the swap,
//!   `swap_not_settled`, a missing, narrow or lapsed grant, a disabled identity and a key that
//!   cannot pay its fees; refuses a plan that changed; and leaves no swap behind when a check
//!   refuses it;
//! - no read signs, sends or needs a port but the chain's.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::Custody;
use aura_chain_sdk::aura::xs3::v1::{
    Bucket, EpochKey, LeaseId, Params, QueryBucketResponse, QueryEpochKeysResponse,
    QueryWrappedKeysResponse, Replica, ReplicaMode, ReplicaState, WrappedKey, WrappedKeys,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde_json::{Value, json};
use x_core::{Cancellation, KeyLabel};
use x_flow::{
    CallFlow, CallOptions, Consent, ConsentAnswer, ConsentQuestion, PersonAtHost, example_calls,
    run_example,
};
use x_ports::clock::UnixTime;
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::xs3::default_params;
use x_router_s3::XS3Router;
use x_router_s3::key_check::S3KeyCheck;
use x_router_s3::swap::{Rule, parse_price};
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
    assert_eq!(
        operations.len(),
        6,
        "ls, show, replicas, keys, and mb with its plan"
    );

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
        ("s3.query.mb", mb_request(json!({})), Some("alice")),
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

/// The request of `mb` for a new bucket `logs.acme`, with the one field that has no default and
/// no flag but its own, and `changes` merged over it.
fn mb_request(changes: Value) -> Value {
    let mut request = json!({
        "bucket": "xs3://logs.acme",
        "quota": "10GiB",
    });
    for (field, value) in changes.as_object().unwrap() {
        request[field] = value.clone();
    }

    request
}

async fn plan(
    world: &ExampleWorld,
    changes: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call("s3.query.mb", mb_request(changes), Some(key)))
        .await
}

fn provider(label: &str) -> String {
    substitute_public_key(label).address().to_string()
}

#[scenario]
async fn mb_plans_a_bucket_with_every_default_resolved_and_where_it_came_from() {
    let world = ExampleWorld::new();

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(planned["address"], json!("logs.acme"));
    assert_eq!(
        planned["address_boundary"],
        json!({"characters": 9, "limit": 63, "room_for_name": 32})
    );
    assert_eq!(planned["identity"], json!("acme"));
    assert_eq!(planned["custody"], json!("platform"));
    assert_eq!(planned["require_tee"], json!(true));
    assert_eq!(
        planned["deposit"],
        json!({"amount": "1000000", "denom": "uakt"})
    );
    // The deposit is in AKT, which the hosting account holds: it needs no ACT and no swap.
    assert_eq!(
        planned["funding"],
        json!({"act_needed": "0", "act_held": "0", "act_shortfall": "0", "swap": null})
    );
    assert_eq!(
        planned["quota"],
        json!({"bytes": "10737418240", "text": "10 GiB"})
    );
    assert_eq!(planned["min_copies"], json!(1));
    // The identity's single service, `acme:public`, runs in the lease of `provider-a`.
    assert_eq!(
        planned["primary"],
        json!({"provider": provider("provider-a"), "mode": "sync", "chosen_by": "service_lease"})
    );
    // The bids are not read: the default backup has no provider yet.
    assert_eq!(
        planned["backups"],
        json!([{"provider": null, "mode": "sync", "chosen_by": "cheapest_bid"}])
    );
    assert_eq!(planned["hosting"]["grant"], json!("not_needed"));
    assert_eq!(planned["hosting"]["lacking"], json!([]));
    assert_eq!(
        planned["note"],
        json!(
            "the storage providers of this bucket see file names, sizes and times; contents \
             and user metadata are encrypted."
        )
    );
    assert_eq!(warning_codes(&planned), ["bucket_without_replicas"]);
    assert_eq!(planned["plan"]["consent"], json!("required"));
    let steps = planned["plan"]["steps"].as_array().unwrap();
    let step = |text: &str| {
        steps
            .iter()
            .any(|step| step.as_str().unwrap().contains(text))
    };
    // No swap was asked for, so none is planned; the replicas are not this command's yet.
    assert!(!step("MsgMintACT"));
    assert!(step("MsgCreateBucket through MsgHostingExec"));
    assert!(step("NOT YET, a later step: the primary replica"));
    assert!(step(
        "NOT YET, a later step: set the primary with MsgUpdateBucket"
    ));
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn mb_takes_the_flags_as_given_and_says_they_were() {
    let world = ExampleWorld::new();

    let planned = plan(
        &world,
        json!({
            "bucket": "xs3://vault2.acme",
            "quota": "2TiB",
            "custody": "owner",
            "require_tee": "true",
            "primary": provider("provider-b"),
            "backup": [
                format!("{}:sync", provider("provider-c")),
                format!("{}:async", provider("provider-d")),
            ],
            "min_copies": 2,
        }),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(planned["custody"], json!("owner"));
    assert_eq!(planned["min_copies"], json!(2));
    assert_eq!(planned["quota"]["text"], json!("2 TiB"));
    assert_eq!(
        planned["primary"],
        json!({"provider": provider("provider-b"), "mode": "sync", "chosen_by": "flag"})
    );
    assert_eq!(
        planned["backups"],
        json!([
            {"provider": provider("provider-c"), "mode": "sync", "chosen_by": "flag"},
            {"provider": provider("provider-d"), "mode": "async", "chosen_by": "flag"},
        ])
    );
    // A bucket of custody `owner` ends with its first rotation from the vault (XS-56).
    let steps = planned["plan"]["steps"].as_array().unwrap();
    assert!(
        steps
            .last()
            .unwrap()
            .as_str()
            .unwrap()
            .contains("first rotation")
    );
}

#[scenario]
async fn mb_near_a_service_takes_the_provider_that_runs_it() {
    let world = ExampleWorld::new();

    let planned = plan(&world, json!({"near": "acme:public"}), "alice")
        .await
        .unwrap();
    let unknown = plan(&world, json!({"near": "acme:nothing"}), "alice")
        .await
        .unwrap_err();

    assert_eq!(
        planned["primary"],
        json!({"provider": provider("provider-a"), "mode": "sync", "chosen_by": "near"})
    );
    assert_eq!(unknown.code, "service_not_found");
}

#[scenario]
async fn mb_without_a_service_to_be_near_is_near_unknown() {
    let world = ExampleWorld::new();
    // `acme/xyz` has no service: nothing says where its bucket goes.
    let none = plan(
        &world,
        json!({"bucket": "xs3://logs.acme", "identity": "acme/xyz"}),
        "alice",
    )
    .await
    .unwrap_err();
    // Two services of one identity: none is the one.
    world.aura.add_service("acme/xyz", "one", "xmcp", &[1; 32]);
    world.aura.add_service("acme/xyz", "two", "xmcp", &[2; 32]);
    let many = plan(&world, json!({"identity": "acme/xyz"}), "alice")
        .await
        .unwrap_err();
    // A service that runs nowhere.
    let nowhere = plan(
        &world,
        json!({"identity": "acme/xyz", "near": "acme/xyz:one"}),
        "alice",
    )
    .await
    .unwrap_err();
    // A named primary needs no service.
    let named = plan(
        &world,
        json!({"identity": "acme/xyz", "primary": provider("provider-b")}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(none.code, "near_unknown", "{none:?}");
    assert!(none.message.contains("has no service"), "{none:?}");
    assert!(none.message.contains("--primary"), "{none:?}");
    assert_eq!(many.code, "near_unknown", "{many:?}");
    assert!(many.message.contains("2 services"), "{many:?}");
    assert_eq!(nowhere.code, "near_unknown", "{nowhere:?}");
    assert!(nowhere.message.contains("no live binding"), "{nowhere:?}");
    assert_eq!(named["identity"], json!("acme/xyz"));
    assert_eq!(named["primary"]["provider"], json!(provider("provider-b")));
}

#[scenario]
async fn mb_with_two_copies_and_no_backups_is_refused_before_any_query() {
    let world = ExampleWorld::new();

    let refused = plan(
        &world,
        json!({"min_copies": 2, "no_backups": true}),
        "alice",
    )
    .await
    .unwrap_err();

    assert_eq!(refused.code, "min_copies_without_backup");
    // The node was not asked anything: the identity of the key, the buckets, the services and the
    // grants come after this refusal.
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn mb_refuses_what_the_request_says_wrong_before_the_chain_is_asked() {
    let world = ExampleWorld::new();
    let a_provider = provider("provider-b");
    let cases = [
        (json!({"min_copies": 3}), "min_copies_invalid"),
        (json!({"quota": "0GiB"}), "quota_invalid"),
        (json!({"quota": "10"}), "quota_invalid"),
        (json!({"quota": "10GB"}), "quota_invalid"),
        (json!({"quota": "33TiB"}), "quota_invalid"),
        (json!({"quota": "99999999999999999999GiB"}), "quota_invalid"),
        (
            json!({"no_backups": true, "backup": [format!("{a_provider}:sync")]}),
            "backups_and_no_backups",
        ),
        (
            json!({"primary": a_provider, "near": "acme:public"}),
            "primary_and_near",
        ),
        (json!({"primary": "not-an-address"}), "provider_invalid"),
        (json!({"backup": ["no-mode"]}), "provider_invalid"),
        (
            json!({"backup": [format!("{a_provider}:later")]}),
            "provider_invalid",
        ),
        (json!({"bucket": "docs.acme"}), "bucket_uri_invalid"),
        (
            json!({"bucket": "xs3://bvaultvaultvaultvaultvaul"}),
            "bucket_name_required",
        ),
        (
            json!({"bucket": "xs3://Logs.acme"}),
            "bucket_address_invalid",
        ),
        (
            json!({"bucket": format!("xs3://{}.{}", "a".repeat(32), "b".repeat(31))}),
            "bucket_address_too_long",
        ),
    ];

    for (changes, code) in cases {
        let refused = plan(&world, changes.clone(), "alice").await.unwrap_err();

        assert_eq!(refused.code, code, "{changes}: {refused:?}");
    }
    let asked: Vec<String> = world
        .network
        .calls()
        .iter()
        .map(|call| String::from_utf8_lossy(&call.body).into_owned())
        .collect();
    assert!(
        asked
            .iter()
            .all(|body| !body.contains("aura.xs3") && !body.contains("aura.service")),
        "{asked:?}"
    );
}

#[scenario]
async fn mb_needs_a_quota_and_takes_platform_and_true_for_the_two_it_defaults() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let mut request = mb_request(json!({}));
    request.as_object_mut().unwrap().remove("quota");
    let without_quota = flow
        .call(call("s3.query.mb", request, Some("alice")))
        .await
        .unwrap_err();
    // `--require-tee` is the text `true` or `false`, never a bare yes or no of JSON.
    let boolean = flow
        .call(call(
            "s3.query.mb",
            mb_request(json!({"require_tee": true})),
            Some("alice"),
        ))
        .await
        .unwrap_err();
    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(without_quota.code, "invalid_request", "{without_quota:?}");
    assert_eq!(boolean.code, "invalid_request", "{boolean:?}");
    // Absent, they are what XS-39 says, and the plan shows them, so the command sends them.
    assert_eq!(planned["custody"], json!("platform"));
    assert_eq!(planned["require_tee"], json!(true));
}

#[scenario]
async fn mb_with_require_tee_false_and_without_backups_warns() {
    let world = ExampleWorld::new();

    let planned = plan(
        &world,
        json!({"require_tee": "false", "no_backups": true}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(
        warning_codes(&planned),
        ["require_tee_false", "no_backups", "bucket_without_replicas"]
    );
    assert!(
        planned["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with(
                "require_tee false gives the bucket key also to service instances without a TEE;"
            )
    );
    assert_eq!(planned["require_tee"], json!(false));
    assert_eq!(planned["backups"], json!([]));
    assert_eq!(planned["min_copies"], json!(1));
}

#[scenario]
async fn mb_of_an_owner_bucket_warns_when_the_identity_is_at_the_level_assisted() {
    let world = ExampleWorld::new();

    let platform = plan(&world, json!({}), "alice").await.unwrap();
    let before = plan(&world, json!({"custody": "owner"}), "alice")
        .await
        .unwrap();
    world.aura.add_attestation("acme", "security.assisted");
    let owner = plan(&world, json!({"custody": "owner"}), "alice")
        .await
        .unwrap();
    // The level matters for a key the operator could take: a bucket whose key the platform makes
    // has no such risk to add.
    let still_platform = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(warning_codes(&before), ["bucket_without_replicas"]);
    assert_eq!(warning_codes(&platform), ["bucket_without_replicas"]);
    assert_eq!(warning_codes(&still_platform), ["bucket_without_replicas"]);
    assert_eq!(owner["warnings"][0]["code"], json!("assisted_identity"));
    assert!(
        owner["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the identity acme is at the level assisted")
    );
}

#[scenario]
async fn mb_shows_the_grant_of_the_hosting_account_when_it_is_missing() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);

    let by_bob = json!({"identity": "acme/bob", "primary": provider("provider-b")});
    let missing = plan(&world, by_bob.clone(), "bob").await.unwrap();
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let given = plan(&world, by_bob, "bob").await.unwrap();

    assert_eq!(missing["hosting"]["grant"], json!("missing"));
    assert_eq!(missing["hosting"]["signer"], json!(provider("alice")));
    assert_eq!(
        missing["hosting"]["account"],
        json!(x_ports::chain::identity::hosting_account(1).to_string())
    );
    assert_eq!(
        missing["hosting"]["lacking"],
        json!(["/aura.xs3.v1.MsgCreateBucket"])
    );
    assert!(
        missing["plan"]["steps"][0]
            .as_str()
            .unwrap()
            .starts_with("FIRST, outside this plan:")
    );
    assert_eq!(given["hosting"]["grant"], json!("present"));
    assert_eq!(given["hosting"]["lacking"], json!([]));
    assert!(
        !given["plan"]["steps"][0]
            .as_str()
            .unwrap()
            .starts_with("FIRST")
    );
}

#[scenario]
async fn mb_refuses_a_name_that_is_taken_an_identity_that_is_not_there_and_another_organization() {
    let world = ExampleWorld::new();

    let taken = plan(&world, json!({"bucket": "xs3://docs.acme"}), "alice")
        .await
        .unwrap_err();
    let unknown = plan(&world, json!({"identity": "acme/nobody"}), "alice")
        .await
        .unwrap_err();
    let other_organization = plan(&world, json!({"bucket": "xs3://logs.globex"}), "alice")
        .await
        .unwrap_err();
    let other_identity = plan(&world, json!({"identity": "globex"}), "alice")
        .await
        .unwrap_err();
    let no_identity = plan(&world, json!({}), "bob").await.unwrap_err();

    assert_eq!(taken.code, "bucket_name_taken");
    assert_eq!(unknown.code, "identity_not_found");
    assert_eq!(other_organization.code, "bucket_organization_mismatch");
    assert_eq!(other_identity.code, "bucket_organization_mismatch");
    assert_eq!(no_identity.code, "key_without_identity");
}

#[scenario]
async fn mb_refuses_a_provider_that_would_hold_two_replicas() {
    let world = ExampleWorld::new();
    let one = provider("provider-b");

    let backup_is_primary = plan(
        &world,
        json!({"primary": one, "backup": [format!("{one}:sync")]}),
        "alice",
    )
    .await
    .unwrap_err();
    let backups_repeat = plan(
        &world,
        json!({"backup": [format!("{one}:sync"), format!("{one}:async")]}),
        "alice",
    )
    .await
    .unwrap_err();
    // The default primary is the provider of the service: a backup there is refused too.
    let backup_at_the_service = plan(
        &world,
        json!({"backup": [format!("{}:sync", provider("provider-a"))]}),
        "alice",
    )
    .await
    .unwrap_err();

    for refused in [backup_is_primary, backups_repeat, backup_at_the_service] {
        assert_eq!(refused.code, "provider_repeated", "{refused:?}");
    }
}

fn warning_codes(planned: &Value) -> Vec<&str> {
    planned["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect()
}

/// A call of the command `s3.command.mb`, with the consent given in advance (`--yes`).
fn command(changes: Value, key: &str) -> CallOptions {
    CallOptions {
        person: PersonAtHost {
            show_who_acts: None,
            consent: Consent::GivenInAdvance,
        },
        ..call("s3.command.mb", mb_request(changes), Some(key))
    }
}

async fn make(
    world: &ExampleWorld,
    changes: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world).call(command(changes, key)).await
}

/// What the hosting account of `acme` holds of `denom` in the world.
fn hosting_holds(world: &ExampleWorld, denom: &str) -> u128 {
    let account = x_ports::chain::identity::hosting_account(1);

    world
        .node
        .account(&account)
        .and_then(|held| {
            held.balances
                .iter()
                .find(|(held_denom, _)| held_denom == denom)
                .map(|(_, amount)| *amount)
        })
        .unwrap_or(0)
}

#[scenario]
async fn mb_makes_the_bucket_with_min_copies_custody_and_require_tee_as_sent() {
    let world = ExampleWorld::new();

    let made = make(
        &world,
        json!({"custody": "owner", "require_tee": "false", "min_copies": 2}),
        "alice",
    )
    .await
    .unwrap();

    let id: u64 = made["bucket"]["id"].as_str().unwrap().parse().unwrap();
    let held = world.xs3.bucket(id).unwrap();
    assert_eq!(held.name, "logs");
    assert_eq!(held.custody, Custody::Owner as i32);
    assert!(!held.require_tee);
    assert_eq!(held.min_copies, 2);
    assert_eq!(made["bucket"]["address"], json!("logs.acme"));
    assert_eq!(made["bucket"]["custody"], json!("owner"));
    assert_eq!(made["bucket"]["require_tee"], json!(false));
    assert_eq!(made["bucket"]["state"], json!("new"));
    assert_eq!(made["min_copies"], json!(2));
    assert_eq!(made["swap"], json!(null));
    // The hosting account paid the deposit, and the acting key only the fee.
    assert_eq!(hosting_holds(&world, "uakt"), 10_000_000 - 1_000_000);
    // The bucket exists and its replicas do not: the response says so, and nothing completes it.
    assert_eq!(made["unfinished"]["code"], json!("bucket_without_replicas"));
    assert_eq!(made["unfinished"]["completed_by"], json!("nothing"));
    assert_eq!(
        world
            .network
            .calls()
            .iter()
            .filter(|call| call.changing)
            .count(),
        1,
        "one transaction"
    );
}

#[scenario]
async fn mb_sends_platform_and_true_when_the_flags_are_absent() {
    let world = ExampleWorld::new();

    let made = make(&world, json!({}), "alice").await.unwrap();

    let id: u64 = made["bucket"]["id"].as_str().unwrap().parse().unwrap();
    let held = world.xs3.bucket(id).unwrap();
    // The chain refuses a `require_tee` that is not written out, so the bucket's own value is
    // what the message said, and so is the custody.
    assert_eq!(held.custody, Custody::Platform as i32);
    assert!(held.require_tee);
    assert_eq!(held.min_copies, 1);
}

/// The module names the deposit of a bucket in ACT, `uact`: the hosting account then needs ACT
/// for it, and holds `uakt` and `uact` as given.
fn deposit_in_act(world: &ExampleWorld, deposit: u128, uakt: u128, uact: u128) {
    world.xs3.set_params(Params {
        bucket_deposit: Some(ChainCoin {
            denom: "uact".to_owned(),
            amount: deposit.to_string(),
        }),
        ..default_params()
    });
    let account = x_ports::chain::identity::hosting_account(1);
    world.node.set_account(
        &account,
        NodeAccount::base(
            9,
            0,
            vec![("uakt".to_owned(), uakt), ("uact".to_owned(), uact)],
        ),
    );
}

/// What a burn of `burn` `uakt` gives at `price` micro-dollars an AKT and 25 basis points of
/// spread: the account gets the mint less the spread, both truncated, as the chain's `bme`
/// computes it.
fn received_of(burn: u128, price: u128) -> u128 {
    let minted = burn * price / 1_000_000;
    let spread = burn * price * 25 / (1_000_000 * 10_000);

    minted - spread
}

/// The least `uakt` that gives `wanted` `uact` at that price, found the slow way: every burn from
/// a little under the first that could give it, since the received amount is under `burn * price`.
fn least_burn(wanted: u128, price: u128) -> u128 {
    let first = (wanted * 1_000_000 / price).saturating_sub(2).max(1);

    (first..)
        .find(|burn| received_of(*burn, price) >= wanted)
        .unwrap()
}

/// What the account `address` holds of `uakt` in the world.
fn akt_of(world: &ExampleWorld, address: &x_core::Address) -> u128 {
    world
        .node
        .account(address)
        .and_then(|held| {
            held.balances
                .iter()
                .find(|(denom, _)| denom == "uakt")
                .map(|(_, amount)| *amount)
        })
        .unwrap_or(0)
}

fn gas_of(transaction: &Value) -> u64 {
    let gas = &transaction["gas"];

    gas.as_u64()
        .or_else(|| gas.as_str().and_then(|text| text.parse().ok()))
        .unwrap()
}

fn amount_of(coin: &Value) -> u128 {
    coin["amount"].as_str().unwrap().parse().unwrap()
}

/// Nothing was signed, and no swap waits.
fn nothing_was_sent(world: &ExampleWorld) {
    assert!(world.network.calls().iter().all(|call| !call.changing));
    assert_eq!(world.bme.pending(), 0);
}

/// The price in micro-dollars, of a price below `price` that the bound of the plan treats as the
/// same: the smallest one in its cell.
fn price_in_the_same_cell(price: u128) -> u128 {
    let bound = |micro: u128| {
        Rule {
            price: micro * 1_000_000_000_000,
            mint_spread_bps: 25,
            min_mint: 0,
        }
        .bound(x_router_s3::swap::PRICE_THRESHOLD_BPS)
        .unwrap()
        .price
    };

    (price - 6_000..price)
        .find(|micro| bound(*micro) == bound(price))
        .unwrap()
}

/// The oracle answers `first` as the price of AKT, in micro-dollars, to its first `times`
/// questions and `then` to every one after: a price that moves while the command works.
fn oracle_moves(world: &ExampleWorld, times: u32, first: u128, then: u128) {
    use aura_chain_sdk::aura::oracle::v1::{
        AggregatedPrice, PriceHealth, QueryAggregatedPriceResponse,
    };

    let asked = Cell::new(0);
    world
        .node
        .answer_query(x_ports::chain::oracle::AGGREGATED_PRICE, move |_| {
            asked.set(asked.get() + 1);
            let price = if asked.get() <= times { first } else { then };

            Ok(QueryAggregatedPriceResponse {
                aggregated_price: Some(AggregatedPrice {
                    denom: x_ports::chain::oracle::AKT.to_owned(),
                    twap: format!("{}.{:06}000000000000", price / 1_000_000, price % 1_000_000),
                    ..Default::default()
                }),
                price_health: Some(PriceHealth {
                    denom: x_ports::chain::oracle::AKT.to_owned(),
                    is_healthy: true,
                    ..Default::default()
                }),
            })
        });
}

#[scenario]
async fn mb_swaps_nothing_when_the_hosting_account_holds_the_act_it_needs() {
    let world = ExampleWorld::new();
    deposit_in_act(&world, 20_000_000, 10_000_000, 25_000_000);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["funding"],
        json!({
            "act_needed": "20000000",
            "act_held": "25000000",
            "act_shortfall": "0",
            "swap": null,
        })
    );
    assert!(!planned["plan"]["steps"].to_string().contains("MsgMintACT"));
    assert_eq!(made["swap"], json!(null));
    assert_eq!(
        world
            .network
            .calls()
            .iter()
            .filter(|call| call.changing)
            .count(),
        1,
        "the bucket alone"
    );
    assert_eq!(
        hosting_holds(&world, "uact"),
        5_000_000,
        "the deposit was paid"
    );
    assert_eq!(
        hosting_holds(&world, "uakt"),
        10_000_000,
        "no AKT was spent"
    );
}

#[scenario]
async fn mb_swaps_exactly_the_shortfall_and_the_account_then_covers_the_deposit() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let burn = least_burn(20_000_000, 1_000_000);
    assert_eq!(burn, 20_050_125, "the continuous solution is 20050125.3");

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    // The plan binds what the account lacks and the most the swap may burn, which is the burn at
    // a price at most 1% below the oracle's (decision H1 of the owner), not the burn of the
    // moment: that moves with the oracle.
    assert_eq!(planned["funding"]["act_shortfall"], json!("20000000"));
    let swap = &planned["funding"]["swap"];
    let ceiling = amount_of(&swap["burn_ceiling"]);
    assert_eq!(swap["burn_ceiling"]["denom"], json!("uakt"));
    assert!(
        ceiling > burn && ceiling * 99 <= burn * 100 + 99,
        "{ceiling}"
    );
    assert_eq!(swap["price_threshold_bps"], json!(100));
    assert_eq!(swap["mint_spread_bps"], json!(25));
    assert_eq!(swap["min_mint"], json!("10000000"));
    assert_eq!(swap["raised_to_min_mint"], json!(false));
    let bound = parse_price(swap["price_bound"].as_str().unwrap()).unwrap();
    let one = parse_price("1").unwrap();
    assert!(
        bound <= one - one / 200 && bound * 100 >= one * 99,
        "{bound}"
    );
    assert!(swap.get("burn").is_none() && swap.get("price").is_none());
    // The command swapped the burn of its moment, waited for the epoch, and made the bucket.
    assert_eq!(
        made["swap"]["amount"],
        json!({"amount": burn.to_string(), "denom": "uakt"})
    );
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(hosting_holds(&world, "uakt"), 100_000_000 - burn);
    assert_eq!(
        hosting_holds(&world, "uact"),
        0,
        "the ACT it got paid the deposit exactly"
    );
    let created = made["transaction"]["height"].as_u64().unwrap();
    assert!(created > made["swap"]["transaction"]["height"].as_u64().unwrap() + 1);
    assert!(
        world
            .xs3
            .bucket(made["bucket"]["id"].as_str().unwrap().parse().unwrap())
            .is_some()
    );
}

#[scenario]
async fn mb_sizes_the_swap_by_the_oracles_price_and_leaves_what_the_truncations_leave() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    world.bme.set_akt_price(2_000_000);
    let burn = least_burn(20_000_000, 2_000_000);
    assert_eq!(burn, 10_025_063);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    let swap = &planned["funding"]["swap"];
    let ceiling = amount_of(&swap["burn_ceiling"]);
    assert!(
        ceiling > burn && ceiling * 99 <= burn * 100 + 99,
        "{ceiling}"
    );
    assert_eq!(made["swap"]["amount"]["amount"], json!(burn.to_string()));
    // The truncations leave one ACT over: 20000001 arrived for a deposit of 20000000.
    assert_eq!(received_of(burn, 2_000_000), 20_000_001);
    assert_eq!(hosting_holds(&world, "uact"), 1);
}

#[scenario]
async fn mb_sizes_the_swap_at_a_price_that_is_no_whole_number_of_dollars() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    world.bme.set_akt_price(1_234_567);
    let burn = least_burn(20_000_000, 1_234_567);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    let swap = &planned["funding"]["swap"];
    let bound = parse_price(swap["price_bound"].as_str().unwrap()).unwrap();
    let price = parse_price("1.234567").unwrap();
    assert!(
        bound <= price - price / 200 && bound * 100 >= price * 99,
        "{bound}"
    );
    let ceiling = amount_of(&swap["burn_ceiling"]);
    assert!(
        ceiling > burn && ceiling * 99 <= burn * 100 + 99,
        "{ceiling}"
    );
    assert_eq!(made["swap"]["amount"]["amount"], json!(burn.to_string()));
    assert!(received_of(burn, 1_234_567) >= 20_000_000);
    assert!(received_of(burn - 1, 1_234_567) < 20_000_000, "the least");
    assert_eq!(
        hosting_holds(&world, "uact"),
        received_of(burn, 1_234_567) - 20_000_000
    );
}

#[scenario]
async fn mb_swaps_the_least_at_a_price_of_ten_to_fifty_cents_and_under_a_tenth_of_a_cent() {
    // $0.10, $0.30 and $0.50 an AKT, and $0.0005: a swap of the shortfall burns many times more
    // AKT than ACT it gets, and the least is still the least.
    for price in [100_000, 300_000, 500_000, 500] {
        let world = ExampleWorld::new();
        world.node.set_blocks_with_time(true);
        deposit_in_act(&world, 20_000_000, 100_000_000_000_000, 0);
        world.bme.set_akt_price(price);
        let burn = least_burn(20_000_000, price);

        let planned = plan(&world, json!({}), "alice").await.unwrap();
        let made = make(&world, json!({}), "alice").await.unwrap();

        let ceiling = amount_of(&planned["funding"]["swap"]["burn_ceiling"]);
        assert!(
            ceiling > burn && ceiling * 99 <= burn * 100 + 99,
            "{price}: {ceiling}"
        );
        assert_eq!(
            made["swap"]["amount"]["amount"],
            json!(burn.to_string()),
            "{price}"
        );
        assert!(received_of(burn, price) >= 20_000_000, "{price}");
        assert!(
            received_of(burn - 1, price) < 20_000_000,
            "{price}: the least"
        );
        assert_eq!(
            hosting_holds(&world, "uact"),
            received_of(burn, price) - 20_000_000,
            "{price}"
        );
    }
}

#[scenario]
async fn mb_swaps_the_minimum_mint_when_the_shortfall_is_below_it() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    // The module cancels a mint below 10 ACT, so a swap for 3 ACT would give nothing: x swaps the
    // 10 ACT that the minimum asks for, and 6975000 of what the account gets stay over.
    deposit_in_act(&world, 3_000_000, 100_000_000, 0);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    let swap = &planned["funding"]["swap"];
    assert_eq!(planned["funding"]["act_shortfall"], json!("3000000"));
    let ceiling = amount_of(&swap["burn_ceiling"]);
    assert!(
        ceiling >= 10_000_000 && ceiling * 99 <= 10_000_000 * 100 + 99,
        "{ceiling}"
    );
    assert_eq!(swap["raised_to_min_mint"], json!(true));
    assert!(
        planned["plan"]["steps"][0]
            .as_str()
            .unwrap()
            .contains("cancels a mint below its minimum of 10000000")
    );
    assert_eq!(made["swap"]["amount"]["amount"], json!("10000000"));
    assert_eq!(hosting_holds(&world, "uact"), 6_975_000);
    // With no minimum the swap is the shortfall's own.
    let world = ExampleWorld::new();
    deposit_in_act(&world, 3_000_000, 100_000_000, 0);
    world.bme.set_min_mint(0);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        planned["funding"]["swap"]["raised_to_min_mint"],
        json!(false)
    );
    let burn = least_burn(3_000_000, 1_000_000);
    let ceiling = amount_of(&planned["funding"]["swap"]["burn_ceiling"]);
    assert!(
        ceiling > burn && ceiling * 99 <= burn * 100 + 99,
        "{ceiling}"
    );
}

#[scenario]
async fn mb_with_too_little_akt_is_funds_insufficient_before_anything_is_sent() {
    let world = ExampleWorld::new();
    deposit_in_act(&world, 20_000_000, 5_000_000, 0);

    let planned = plan(&world, json!({}), "alice").await.unwrap_err();
    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    for refusal in [&planned, &refused] {
        assert_eq!(
            refusal.code, "hosting_account_funds_insufficient",
            "{refusal:?}"
        );
        // The shape of `service create` (SV-9): the account, its organization, what it can
        // spend, and what is needed and for what: the most the swap may burn, the ceiling of the
        // plan, not the burn of the moment.
        assert!(
            refusal.message.starts_with("the hosting account aura1"),
            "{refusal:?}"
        );
        assert!(
            refusal.message.contains(
                "of the organization acme can spend 5000000 uakt, and 20153334 uakt is needed \
                 (the most the swap that supplies the ACT of the bucket's deposit may burn)"
            ),
            "{refusal:?}"
        );
        assert!(
            refusal.message.ends_with("nothing was signed"),
            "{refusal:?}"
        );
    }
    nothing_was_sent(&world);
}

#[scenario]
async fn mb_says_the_amount_is_for_the_deposit_when_no_swap_is_needed() {
    let world = ExampleWorld::new();
    let account = x_ports::chain::identity::hosting_account(1);
    world.node.set_account(
        &account,
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 400_000)]),
    );

    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(
        refused.code, "hosting_account_funds_insufficient",
        "{refused:?}"
    );
    assert!(
        refused
            .message
            .contains("can spend 400000 uakt, and 1000000 uakt is needed (the bucket's deposit):"),
        "{refused:?}"
    );
}

#[scenario]
async fn mb_cannot_size_a_swap_at_a_price_the_oracle_does_not_stand_behind() {
    let world = ExampleWorld::new();
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    world.bme.set_price_healthy(false);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_price_unavailable", "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn mb_reports_a_swap_the_module_cancels_and_leaves_no_bucket() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // The module's minimum rises while the swap waits for its epoch: the chain cancels it.
    let bme = world.bme.clone();
    world.node.on_end_block(move |_height, _bank| {
        if bme.pending() > 0 {
            bme.set_min_mint(u128::MAX);
        }
    });

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_cancelled", "{refused:?}");
    assert!(refused.message.contains("minimum"), "{refused:?}");
    assert!(refused.message.contains("20050125 uakt"), "{refused:?}");
    assert_eq!(
        hosting_holds(&world, "uakt"),
        100_000_000,
        "the coins are back"
    );
    assert_eq!(hosting_holds(&world, "uact"), 0);
    assert!(world.xs3.bucket(1).is_none(), "no bucket was made");
}

#[scenario]
async fn mb_gives_up_on_a_swap_that_never_settles() {
    let world = ExampleWorld::without_buckets();
    // The node's blocks do not come with time here, so no epoch block comes while it waits.
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_not_settled", "{refused:?}");
    assert_eq!(world.bme.pending(), 1);
    assert!(world.xs3.bucket(1).is_none());
}

#[scenario]
async fn a_refusal_before_the_swap_leaves_no_swap_behind() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let cases = [
        // The name is too long, the organization is not the identity's, the name is taken.
        (
            json!({"bucket": format!("xs3://{}.acme", "n".repeat(60))}),
            "bucket_address_invalid",
        ),
        (
            json!({"bucket": "xs3://logs.globex"}),
            "bucket_organization_mismatch",
        ),
        (json!({"bucket": "xs3://docs.acme"}), "bucket_name_taken"),
    ];

    for (changes, code) in cases {
        let refused = make(&world, changes.clone(), "alice").await.unwrap_err();

        assert_eq!(refused.code, code, "{changes}: {refused:?}");
    }
    assert!(world.network.calls().iter().all(|call| !call.changing));
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(hosting_holds(&world, "uakt"), 100_000_000);
}

#[scenario]
async fn mb_with_two_copies_and_no_backups_signs_nothing_either() {
    let world = ExampleWorld::new();

    let refused = make(
        &world,
        json!({"min_copies": 2, "no_backups": true}),
        "alice",
    )
    .await
    .unwrap_err();

    assert_eq!(refused.code, "min_copies_without_backup");
    assert!(
        world.network.calls().is_empty(),
        "the node was not asked anything"
    );
}

#[scenario]
async fn mb_without_the_hosting_grant_signs_nothing_and_with_it_makes_the_bucket() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    let changes = json!({
        "bucket": "xs3://bobs.acme",
        "identity": "acme/bob",
        "primary": provider("provider-b"),
    });

    let refused = make(&world, changes.clone(), "bob").await.unwrap_err();
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert!(refused.message.contains("MsgHostingExec"));
    assert!(world.network.calls().iter().all(|call| !call.changing));

    // The grant of the organization's active key opens the hosting account to bob's key: the
    // transaction is bob's `MsgExec` of the `MsgHostingExec` of alice's key (ID-74).
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let made = make(&world, changes, "bob").await.unwrap();

    assert_eq!(made["bucket"]["address"], json!("bobs.acme"));
    assert_eq!(made["bucket"]["identity"], json!("acme/bob"));
    assert_eq!(hosting_holds(&world, "uakt"), 10_000_000 - 1_000_000);
}

#[scenario]
async fn mb_with_a_plan_that_changed_since_the_person_saw_it_is_plan_changed() {
    let world = ExampleWorld::new();
    let owner = json!({"custody": "owner"});
    let seen = plan(&world, owner.clone(), "alice").await.unwrap();
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&seen)).unwrap();
    // The identity falls to the level assisted after the person saw the plan: a new warning.
    world.aura.add_attestation("acme", "security.assisted");

    let refused = make(
        &world,
        json!({"custody": "owner", "plan_digest": digest}),
        "alice",
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));

    // The plan as it is now, seen and confirmed, makes the bucket.
    let now = plan(&world, owner, "alice").await.unwrap();
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&now)).unwrap();
    make(
        &world,
        json!({"custody": "owner", "plan_digest": digest}),
        "alice",
    )
    .await
    .unwrap();
}

/// A person who answers `answer` and keeps the plan they saw.
fn person_answering(answer: ConsentAnswer) -> (Consent, Rc<RefCell<Option<ConsentQuestion>>>) {
    let seen = Rc::new(RefCell::new(None));
    let keeps = seen.clone();
    let consent = Consent::Ask(Box::new(move |question| {
        *keeps.borrow_mut() = Some(question);

        Box::pin(async move { answer })
    }));

    (consent, seen)
}

/// The command `s3.command.mb` for a person who is asked, or nobody.
fn command_with(changes: Value, key: &str, consent: Consent) -> CallOptions {
    CallOptions {
        person: PersonAtHost {
            show_who_acts: None,
            consent,
        },
        ..call("s3.command.mb", mb_request(changes), Some(key))
    }
}

/// `bob`, a key of the identity `acme/bob`, and the plan's request for it.
fn bob_of_acme(world: &ExampleWorld) -> (x_core::Address, Value) {
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);

    (
        bob,
        json!({
            "bucket": "xs3://bobs.acme",
            "identity": "acme/bob",
            "primary": provider("provider-b"),
        }),
    )
}

#[scenario]
async fn mb_shows_the_gas_and_fee_of_each_transaction_and_the_key_pays_exactly_that() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let alice = substitute_public_key("alice").address();
    let before = akt_of(&world, &alice);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let transactions = planned["transactions"].as_array().unwrap();

    // The swap is simulated; the create that follows it cannot be, so its gas is the plan's
    // assumption, and the plan says so.
    assert_eq!(transactions.len(), 2);
    assert_eq!(transactions[0]["what"], json!("swap"));
    assert_eq!(transactions[0]["gas_assumed"], json!(false));
    assert_eq!(transactions[1]["what"], json!("create"));
    assert_eq!(transactions[1]["gas_assumed"], json!(true));
    for transaction in transactions {
        assert!(gas_of(transaction) > 0);
        assert_eq!(transaction["fee"]["denom"], json!("uakt"));
        assert!(amount_of(&transaction["fee"]) > 0);
    }
    assert!(gas_of(&transactions[1]) >= 170_000);
    let fees: u128 = transactions
        .iter()
        .map(|each| amount_of(&each["fee"]))
        .sum();

    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&planned)).unwrap();
    make(&world, json!({"plan_digest": digest}), "alice")
        .await
        .unwrap();

    assert_eq!(
        before - akt_of(&world, &alice),
        fees,
        "the acting key pays the fees the plan showed, and no more"
    );
    // Without a swap the one transaction is simulated.
    let world = ExampleWorld::new();
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let transactions = planned["transactions"].as_array().unwrap();
    assert_eq!(transactions.len(), 1);
    assert_eq!(transactions[0]["what"], json!("create"));
    assert_eq!(transactions[0]["gas_assumed"], json!(false));
}

#[scenario]
async fn mb_refuses_a_key_that_cannot_pay_the_fees_before_it_signs() {
    let world = ExampleWorld::new();
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // The hosting account is rich; the acting key holds almost nothing.
    world.node.set_account(
        &substitute_public_key("alice").address(),
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), 100)]),
    );

    let planned = plan(&world, json!({}), "alice").await.unwrap_err();
    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "signer_funds_insufficient", "{refusal:?}");
        assert!(
            refusal.message.contains("can spend 100 uakt"),
            "{refusal:?}"
        );
        assert!(
            refusal.message.ends_with("nothing was signed"),
            "{refusal:?}"
        );
    }
    nothing_was_sent(&world);
}

#[scenario]
async fn a_swap_by_a_grantee_or_a_delegated_key_is_refused_with_the_hint_before_anything_is_sent() {
    let world = ExampleWorld::new();
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let (bob, by_bob) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let hosting = account_of_hosting();

    // The grantee holds a grant of `MsgHostingExec`, which would let it create the bucket, and
    // the chain reverts a swap through it (BU-30).
    for (key, changes) in [
        ("bob", by_bob.clone()),
        (ExampleWorld::HOSTING_KEY, json!({})),
    ] {
        let planned = plan(&world, changes.clone(), key).await.unwrap_err();
        let refused = make(&world, changes, key).await.unwrap_err();

        for refusal in [&planned, &refused] {
            assert_eq!(refusal.code, "swap_needs_active_key", "{key}: {refusal:?}");
            assert!(
                refusal.message.contains("x account swap"),
                "{key}: {refusal:?}"
            );
            assert!(refusal.message.contains("BU-30"), "{refusal:?}");
            assert!(
                refusal.message.contains(&provider("alice")),
                "it names the active key: {refusal:?}"
            );
            assert!(
                refusal.message.ends_with("nothing was signed"),
                "{refusal:?}"
            );
        }
    }
    nothing_was_sent(&world);
    assert_eq!(akt_of(&world, &hosting), 100_000_000);
}

/// The hosting account of `acme`.
fn account_of_hosting() -> x_core::Address {
    x_ports::chain::identity::hosting_account(1)
}

#[scenario]
async fn mb_refuses_a_disabled_identity_and_a_tombstone_of_the_bucket_and_of_the_acting_key() {
    let world = ExampleWorld::new();
    let (_bob, by_bob) = bob_of_acme(&world);
    let by_xyz = json!({"identity": "acme/xyz", "primary": provider("provider-b")});

    // The bucket's identity.
    world.aura.disable_identity("acme/xyz");
    let planned = plan(&world, by_xyz.clone(), "alice").await.unwrap_err();
    let refused = make(&world, by_xyz.clone(), "alice").await.unwrap_err();
    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "identity_disabled", "{refusal:?}");
        assert!(refusal.message.contains("acme/xyz"), "{refusal:?}");
    }
    world.aura.delete_identity("acme/xyz");
    let planned = plan(&world, by_xyz.clone(), "alice").await.unwrap_err();
    let refused = make(&world, by_xyz, "alice").await.unwrap_err();
    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "identity_not_found", "{refusal:?}");
        assert!(refusal.message.contains("acme/xyz"), "{refusal:?}");
    }

    // The acting key's identity: bob's, for a bucket of the organization's own identity.
    let by_acme = json!({"bucket": "xs3://bobs.acme", "identity": "acme"});
    world.aura.disable_identity("acme/bob");
    let planned = plan(&world, by_acme.clone(), "bob").await.unwrap_err();
    let refused = make(&world, by_acme.clone(), "bob").await.unwrap_err();
    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "identity_disabled", "{refusal:?}");
        assert!(refusal.message.contains("acme/bob"), "{refusal:?}");
    }
    world.aura.delete_identity("acme/bob");
    let planned = plan(&world, by_bob, "bob").await.unwrap_err();
    assert!(
        ["identity_not_found", "key_without_identity"].contains(&planned.code.as_str()),
        "{planned:?}"
    );
    nothing_was_sent(&world);
}

#[scenario]
async fn the_chain_refusing_the_create_after_the_swap_is_said_with_the_swap_that_stays() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // Someone else takes the name `logs.acme` in the block that settles the swap: nothing in the
    // plan could know it.
    let xs3 = world.xs3.clone();
    let bme = world.bme.clone();
    let first_epoch = bme.next_epoch();
    let taken = Cell::new(false);
    world.node.on_end_block(move |_height, _bank| {
        if !taken.get() && bme.next_epoch() > first_epoch {
            taken.set(true);
            xs3.script_bucket(
                "acme",
                Bucket {
                    name: "logs".to_owned(),
                    r#ref: "blogsblogsblogsblogsblogs".to_owned(),
                    custody: Custody::Platform as i32,
                    ..Bucket::default()
                },
            );
        }
    });

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "create_refused_after_swap", "{refused:?}");
    assert!(refused.message.contains("logs.acme"), "{refused:?}");
    assert!(refused.message.contains("20050125 uakt"), "{refused:?}");
    assert!(
        refused
            .message
            .contains("the ACT of the swap stays on the hosting account"),
        "{refused:?}"
    );
    // The swap is done and stays; the bucket is the other one's.
    assert_eq!(hosting_holds(&world, "uakt"), 100_000_000 - 20_050_125);
    assert_eq!(hosting_holds(&world, "uact"), 20_000_000);
    assert_eq!(
        world.xs3.bucket(1).unwrap().r#ref,
        "blogsblogsblogsblogsblogs"
    );
    assert!(world.xs3.bucket(2).is_none());
}

#[scenario]
async fn a_price_that_moves_within_the_threshold_is_no_plan_changed_and_the_swap_goes_ahead() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let lower = price_in_the_same_cell(1_000_000);
    assert!(lower < 1_000_000);

    // The person saw the plan at $1.00; the oracle then says a lower price of the same cell.
    let seen = plan(&world, json!({}), "alice").await.unwrap();
    world.bme.set_akt_price(lower);
    let now = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        seen["plan"]["digest"], now["plan"]["digest"],
        "one cell, one digest"
    );
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&seen)).unwrap();

    let made = make(&world, json!({"plan_digest": digest}), "alice")
        .await
        .unwrap();

    let burn = least_burn(20_000_000, lower);
    assert!(burn > 20_050_125);
    assert_eq!(made["swap"]["amount"]["amount"], json!(burn.to_string()));
    assert!(burn <= amount_of(&seen["funding"]["swap"]["burn_ceiling"]));
    assert_eq!(
        hosting_holds(&world, "uact"),
        received_of(burn, lower) - 20_000_000
    );
}

#[scenario]
async fn a_price_that_moves_within_the_threshold_while_the_command_works_still_swaps() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let lower = price_in_the_same_cell(1_000_000);
    // The plan of the command reads $1.00, and the quote before signing the lower price.
    oracle_moves(&world, 1, 1_000_000, lower);

    let made = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        made["swap"]["amount"]["amount"],
        json!(least_burn(20_000_000, lower).to_string())
    );
}

#[scenario]
async fn a_price_that_falls_past_the_ceiling_is_swap_price_moved_with_nothing_signed() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // The plan of the command reads $1.00 and the quote before signing $0.95: 5% lower, past the
    // 1% the plan allows.
    oracle_moves(&world, 1, 1_000_000, 950_000);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_price_moved", "{refused:?}");
    assert!(
        refused.message.contains("nothing was signed"),
        "{refused:?}"
    );
    assert!(
        refused.message.contains("21105395"),
        "the burn at $0.95: {refused:?}"
    );
    nothing_was_sent(&world);
    assert_eq!(hosting_holds(&world, "uakt"), 100_000_000);
    assert!(world.xs3.bucket(1).is_none() || world.xs3.bucket(1).unwrap().name != "logs");
}

#[scenario]
async fn a_price_that_falls_past_a_cell_between_the_plan_and_the_command_is_plan_changed() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let seen = plan(&world, json!({}), "alice").await.unwrap();
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&seen)).unwrap();
    world.bme.set_akt_price(950_000);

    let refused = make(&world, json!({"plan_digest": digest}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    nothing_was_sent(&world);
}

#[scenario]
async fn a_swap_that_settles_with_less_than_the_steps_take_is_swap_fell_short() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // The price falls while the swap waits for its epoch: the module mints at the price of the
    // settlement.
    let bme = world.bme.clone();
    world.node.on_end_block(move |_height, _bank| {
        if bme.pending() > 0 {
            bme.set_akt_price(900_000);
        }
    });

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_fell_short", "{refused:?}");
    let held = received_of(20_050_125, 900_000);
    assert!(held < 20_000_000);
    assert!(
        refused.message.contains(&format!("holds {held} ACT")),
        "{refused:?}"
    );
    assert!(refused.message.contains("20000000"), "{refused:?}");
    assert!(world.xs3.bucket(1).is_none(), "no bucket was made");
    assert_eq!(hosting_holds(&world, "uact"), held, "the ACT stays");
}

#[scenario]
async fn a_create_that_would_use_more_gas_than_the_plan_assumed_is_refused_after_the_swap() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    // The simulation of the swap in the plan, then the one of the create after it: 400000 gas,
    // over the 170000 the plan assumed.
    world.node.script_simulated_gas(vec![100_000, 400_000]);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "create_gas_over_expected", "{refused:?}");
    assert!(refused.message.contains("400000 gas"), "{refused:?}");
    assert!(refused.message.contains("170000"), "{refused:?}");
    assert!(
        refused.message.contains("stays on the hosting account"),
        "{refused:?}"
    );
    assert!(world.xs3.bucket(1).is_none());
    assert_eq!(
        hosting_holds(&world, "uact"),
        20_000_000,
        "the swap was done"
    );
}

#[scenario]
async fn mb_reads_the_grant_as_it_is_narrow_expired_or_unreadable() {
    let world = ExampleWorld::new();
    let (bob, by_bob) = bob_of_acme(&world);
    let alice = substitute_public_key("alice").address();
    let create = <aura_chain_sdk::aura::xs3::v1::MsgCreateBucket as prost::Name>::type_url();

    // A `HostingExecAuthorization` that lists another type does not let the create through.
    world.node.set_hosting_exec_grant(
        &alice,
        &bob,
        &["/aura.service.v1.MsgCreateService".to_owned()],
        None,
    );
    let narrow = plan(&world, by_bob.clone(), "bob").await.unwrap();
    let refused = make(&world, by_bob.clone(), "bob").await.unwrap_err();
    assert_eq!(narrow["hosting"]["grant"], json!("missing"));
    assert_eq!(narrow["hosting"]["lacking"], json!([create]));
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));

    // One that lists it does.
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, std::slice::from_ref(&create), None);
    let wide = plan(&world, by_bob.clone(), "bob").await.unwrap();
    assert_eq!(wide["hosting"]["grant"], json!("present"));
    assert_eq!(wide["hosting"]["lacking"], json!([]));

    // A grant that lapses is none.
    let now = world.node.block_time();
    world.node.set_grant(
        &alice,
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        Some(UnixTime {
            seconds: now.seconds + 5,
            nanoseconds: 0,
        }),
    );
    let before = plan(&world, by_bob.clone(), "bob").await.unwrap();
    world.node.commit_block_at(UnixTime {
        seconds: now.seconds + 10,
        nanoseconds: 0,
    });
    let after = plan(&world, by_bob.clone(), "bob").await.unwrap();
    assert_eq!(before["hosting"]["grant"], json!("present"));
    assert_eq!(after["hosting"]["grant"], json!("missing"));
    assert_eq!(after["hosting"]["lacking"], json!([create]));

    // A grant of the type that the chain gave and x cannot read is no grant to default over.
    world
        .node
        .set_unreadable_hosting_exec_grant(&alice, &bob, &[0xff, 0xff, 0xff]);
    let unreadable = plan(&world, by_bob, "bob").await.unwrap_err();
    assert_eq!(unreadable.code, "node_answer_unreadable", "{unreadable:?}");
}

#[scenario]
async fn mb_takes_a_deposit_the_chain_does_not_name_as_node_answer_unreadable() {
    let world = ExampleWorld::new();
    // A chain that answers params with no deposit (the substitute's module refuses to hold them).
    world.node.answer_query(x_ports::chain::xs3::PARAMS, |_| {
        Ok(aura_chain_sdk::aura::xs3::v1::QueryParamsResponse {
            params: Some(Params {
                bucket_deposit: None,
                ..default_params()
            }),
        })
    });

    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
}

#[scenario]
async fn mb_warns_of_an_assisted_identity_by_the_identity_of_the_bucket_or_the_organization() {
    let world = ExampleWorld::new();
    let by_xyz = json!({
        "custody": "owner",
        "identity": "acme/xyz",
        "primary": provider("provider-b"),
    });

    // The bucket's identity is not the organization: its own level counts, and an attestation
    // that is no longer valid counts for nothing.
    world
        .aura
        .add_invalid_attestation("acme/xyz", "security.assisted");
    let invalid = plan(&world, by_xyz.clone(), "alice").await.unwrap();
    world.aura.add_attestation("acme/xyz", "security.assisted");
    let of_the_identity = plan(&world, by_xyz.clone(), "alice").await.unwrap();
    // The organization's level counts too, once.
    world.aura.add_attestation("acme", "security.assisted");
    let of_both = plan(&world, by_xyz, "alice").await.unwrap();

    assert_eq!(warning_codes(&invalid), ["bucket_without_replicas"]);
    assert_eq!(
        warning_codes(&of_the_identity),
        ["assisted_identity", "bucket_without_replicas"]
    );
    assert!(
        of_the_identity["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the identity acme/xyz is at the level assisted")
    );
    assert_eq!(
        warning_codes(&of_both),
        ["assisted_identity", "bucket_without_replicas"]
    );
    let world = ExampleWorld::new();
    world.aura.add_attestation("acme", "security.assisted");
    let of_the_organization = plan(
        &world,
        json!({"custody": "owner", "identity": "acme/xyz", "primary": provider("provider-b")}),
        "alice",
    )
    .await
    .unwrap();
    assert!(
        of_the_organization["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the identity acme is at the level assisted")
    );
}

#[scenario]
async fn mb_ignores_a_binding_that_is_not_live() {
    use aura_chain_sdk::aura::service::v1::LeaseId;

    let world = ExampleWorld::new();
    let one = world.aura.add_service("acme/xyz", "one", "xmcp", &[1; 32]);
    let lease = |label: &str| LeaseId {
        owner: "aura1owner".to_owned(),
        dseq: 5,
        gseq: 1,
        oseq: 1,
        provider: provider(label),
        bseq: 0,
    };
    let near = json!({"identity": "acme/xyz", "near": "acme/xyz:one"});

    world.aura.add_dead_binding(one, lease("provider-b"));
    let dead = plan(&world, near.clone(), "alice").await.unwrap_err();
    world.aura.add_binding(one, lease("provider-c"));
    let live = plan(&world, near, "alice").await.unwrap();

    assert_eq!(dead.code, "near_unknown", "{dead:?}");
    assert_eq!(live["primary"]["provider"], json!(provider("provider-c")));
    assert_eq!(live["primary"]["chosen_by"], json!("near"));
}

#[scenario]
async fn mb_asks_the_person_the_plan_with_its_swap_and_makes_the_bucket_after_a_yes() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let (consent, seen) = person_answering(ConsentAnswer::Given);

    let made = flow_on(&world)
        .call(command_with(json!({}), "alice", consent))
        .await
        .unwrap();

    let question = seen.borrow().clone().unwrap();
    assert_eq!(question.plan_id, "s3.query.mb");
    assert_eq!(question.plan["plan"]["consent"], json!("required"));
    assert_eq!(question.plan["funding"]["act_shortfall"], json!("20000000"));
    assert!(question.plan["funding"]["swap"]["burn_ceiling"].is_object());
    assert_eq!(made["swap"]["amount"]["amount"], json!("20050125"));
    assert_eq!(made["bucket"]["address"], json!("logs.acme"));
}

#[scenario]
async fn mb_with_a_no_or_with_nobody_to_ask_changes_nothing() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let (consent, _seen) = person_answering(ConsentAnswer::Refused);

    let no = flow_on(&world)
        .call(command_with(json!({}), "alice", consent))
        .await
        .unwrap_err();
    let nobody = flow_on(&world)
        .call(command_with(json!({}), "alice", Consent::NobodyToAsk))
        .await
        .unwrap_err();
    let nobody_asked = flow_on(&world)
        .call(command_with(
            json!({}),
            "alice",
            Consent::Ask(Box::new(|_| Box::pin(async { ConsentAnswer::NobodyToAsk }))),
        ))
        .await
        .unwrap_err();

    assert_eq!(no.code, "consent_refused", "{no:?}");
    assert_eq!(nobody.code, "consent_required", "{nobody:?}");
    assert_eq!(nobody_asked.code, "consent_required", "{nobody_asked:?}");
    nothing_was_sent(&world);
    assert_eq!(hosting_holds(&world, "uakt"), 100_000_000);
}

#[scenario]
async fn a_key_that_pays_the_create_but_not_the_create_and_the_swap_is_signer_funds_insufficient() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    let alice = substitute_public_key("alice").address();
    let seen = plan(&world, json!({}), "alice").await.unwrap();
    let fees: Vec<u128> = seen["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| amount_of(&each["fee"]))
        .collect();
    let (swap, create) = (fees[0], fees[1]);
    assert!(swap > 0 && create > 0);

    // Enough for the create alone, one short of both.
    world.node.set_account(
        &alice,
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), create + swap - 1)]),
    );
    let planned = plan(&world, json!({}), "alice").await.unwrap_err();
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "signer_funds_insufficient", "{refusal:?}");
        assert!(
            refusal.message.contains(&format!("{} uakt", create + swap)),
            "{refusal:?}"
        );
    }
    nothing_was_sent(&world);

    // Exactly both is enough.
    world.node.set_account(
        &alice,
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), create + swap)]),
    );
    make(&world, json!({}), "alice").await.unwrap();
}

#[scenario]
async fn mb_takes_a_deposit_whose_amount_cannot_be_read_as_node_answer_unreadable() {
    let world = ExampleWorld::new();
    world.node.answer_query(x_ports::chain::xs3::PARAMS, |_| {
        Ok(aura_chain_sdk::aura::xs3::v1::QueryParamsResponse {
            params: Some(Params {
                bucket_deposit: Some(ChainCoin {
                    denom: "uakt".to_owned(),
                    amount: "a lot".to_owned(),
                }),
                ..default_params()
            }),
        })
    });

    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
}

#[scenario]
async fn mb_swaps_the_least_at_a_spread_that_does_not_divide_ten_thousand() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    deposit_in_act(&world, 20_000_000, 100_000_000, 0);
    world.bme.set_mint_spread(33);
    let received =
        |burn: u128| burn * 1_000_000 / 1_000_000 - burn * 1_000_000 * 33 / (1_000_000 * 10_000);
    let burn = (20_000_000u128..)
        .find(|burn| received(*burn) >= 20_000_000)
        .unwrap();
    assert_eq!(burn, 20_066_218);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(planned["funding"]["swap"]["mint_spread_bps"], json!(33));
    let ceiling = amount_of(&planned["funding"]["swap"]["burn_ceiling"]);
    assert!(
        ceiling > burn && ceiling * 99 <= burn * 100 + 99,
        "{ceiling}"
    );
    assert_eq!(made["swap"]["amount"]["amount"], json!(burn.to_string()));
    assert_eq!(hosting_holds(&world, "uact"), received(burn) - 20_000_000);
}
