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
//! - `cp xs3://<bucket>/<key>[?v=<n>] <path>` downloads an object or a version of a bucket of
//!   custody `owner` to a file as a stream with progress items, through a part file and its state
//!   (module `objects::cp`, over the server inside the process);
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
use x_ports::clock::{Clock, UnixTime};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::market::MIN_DEPOSIT;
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
        18,
        "ls, show, replicas, keys, mb, rb, bucket update, bucket fund, bucket primary, bucket suspend and cp, each with its plan"
    );

    let mut mismatches = Vec::new();
    for example in example_calls(&operations) {
        let world = ExampleWorld::new();
        let flow = flow_on(&world);

        if let Err(mismatch) =
            run_example(&flow, &example, ExampleWorld::NETWORK, ExampleWorld::KEY).await
        {
            mismatches.push(format!("{mismatch}"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} examples differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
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
/// The key of `acme/xyz`, which nobody here holds, lets `alice` send the `MsgUpdateBucket` of a
/// bucket of `acme/xyz` (XS-41): the identity's active key signs it, and here through this grant.
fn xyz_lets_alice_update_its_buckets(world: &ExampleWorld) {
    use prost::Name;

    world.node.set_grant(
        &substitute_public_key("xyz-active").address(),
        &substitute_public_key("alice").address(),
        &aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        None,
    );
}

fn mb_request(changes: Value) -> Value {
    let mut request = json!({
        "bucket": "xs3://logs.acme",
        "quota": "10GiB",
        // A price the scripted providers of the world bid under (9, 8 and 7 `uact`), so that the
        // replicas get their leases as the scenarios that are about something else expect; the
        // scenarios of the replicas name their own.
        "max_price": "10uact",
        // An hour of 10 `uact` a block is under the chain's least deposit, so the scenarios that
        // are about something else keep the deposit of the minimum; the scenarios of the prepay
        // name their own period, or `null` for the default.
        "prepay": "1h",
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

/// A placement of a plan without the deployment it makes, which the scenarios of the replicas
/// read.
fn placed(placement: &Value) -> Value {
    let mut placement = placement.clone();
    placement.as_object_mut().unwrap().remove("deployment");

    placement
}

/// The types of the messages `mb` runs inside `MsgHostingExec`, as the hosting grant must list them.
fn inner_types() -> Value {
    json!([
        "/aura.xs3.v1.MsgCreateBucket",
        "/aura.deployment.v1beta4.MsgCreateDeployment",
        "/aura.market.v1beta5.MsgCreateLease",
        "/aura.deployment.v1beta4.MsgCloseDeployment",
        "/aura.xs3.v1.MsgDeclareReplica",
    ])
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
    // The deposit of the bucket is in AKT, which the hosting account holds; the two deployments
    // take the least deposit of the genesis, 0.5 ACT each, and the ceiling of the reserve of each
    // is 4.32 ACT (10 `uact` a block for 432000 blocks), which it holds too: no swap.
    assert_eq!(
        planned["funding"],
        json!({
            "act_needed": (2 * (MIN_DEPOSIT + 4_320_000)).to_string(),
            "act_held": "20000000",
            "act_incoming": "0",
            "pending_swaps": [],
            "act_shortfall": "0",
            "swap": null
        })
    );
    assert_eq!(
        planned["quota"],
        json!({"bytes": "10737418240", "text": "10 GiB"})
    );
    assert_eq!(planned["min_copies"], json!(1));
    // The identity's single service, `acme:public`, runs in the lease of `provider-a`.
    assert_eq!(
        placed(&planned["primary"]),
        json!({"provider": provider("provider-a"), "mode": "sync", "chosen_by": "service_lease"})
    );
    // The bids are not read: the default backup has no provider yet.
    assert_eq!(
        placed(&planned["backups"][0]),
        json!({"provider": null, "mode": "sync", "chosen_by": "cheapest_bid"})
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
    assert_eq!(warning_codes(&planned), Vec::<&str>::new());
    assert_eq!(planned["plan"]["consent"], json!("required"));
    let steps = planned["plan"]["steps"].as_array().unwrap();
    let step = |text: &str| {
        steps
            .iter()
            .any(|step| step.as_str().unwrap().contains(text))
    };
    // No swap was asked for, so none is planned.
    assert!(!step("MsgMintACT"));
    assert!(step("MsgCreateBucket through MsgHostingExec"));
    assert!(step(
        "create the deployments of the replicas with MsgCreateDeployment"
    ));
    let at = |text: &str| {
        steps
            .iter()
            .position(|step| step.as_str().unwrap().contains(text))
            .unwrap()
    };
    assert!(at("wait for the bids on them, at most 60 s") > at("create the deployments"));
    assert!(
        at("ONLY IF a named provider does not bid") < at("with MsgCreateLease, without a manifest"),
        "the closes come before the leases"
    );
    assert!(
        at("declare each replica with MsgDeclareReplica")
            > at("with MsgCreateLease, without a manifest")
    );
    assert!(
        at("wait for the votes of the replicas, at most 120 s")
            > at("declare each replica with MsgDeclareReplica")
    );
    assert!(
        at("set the primary with MsgUpdateBucket, a plain transaction, not of the hosting account")
            > at("declare each replica with MsgDeclareReplica"),
        "the primary after the declarations"
    );
    assert!(
        at("set the primary with MsgUpdateBucket, a plain transaction, not of the hosting account")
            < at("wait for the votes of the replicas"),
        "and before the votes, so that the first leader is the primary"
    );
    assert!(!step("NOT YET, a later step: declare") && !step("NOT YET, a later step: set"));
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
            // Three replicas at the default price would take more ACT than the account holds.
            "max_price": "1uact",
            "custody": "owner",
            "require_tee": "true",
            "primary": provider("provider-b"),
            "backup": [
                format!("{}:sync", provider("provider-c")),
                format!("{}:sync", provider("provider-a")),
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
        placed(&planned["primary"]),
        json!({"provider": provider("provider-b"), "mode": "sync", "chosen_by": "flag"})
    );
    assert_eq!(
        [
            placed(&planned["backups"][0]),
            placed(&planned["backups"][1])
        ],
        [
            json!({"provider": provider("provider-c"), "mode": "sync", "chosen_by": "flag"}),
            json!({"provider": provider("provider-a"), "mode": "sync", "chosen_by": "flag"}),
        ]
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
        placed(&planned["primary"]),
        json!({"provider": provider("provider-a"), "mode": "sync", "chosen_by": "near"})
    );
    assert_eq!(unknown.code, "service_not_found");
}

#[scenario]
async fn mb_without_a_service_to_be_near_is_near_unknown() {
    let world = ExampleWorld::new();
    xyz_lets_alice_update_its_buckets(&world);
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
        (json!({"max_price": "10"}), "max_price_invalid"),
        (json!({"max_price": "10uakt"}), "max_price_invalid"),
        (json!({"max_price": "-1uact"}), "max_price_invalid"),
        (json!({"max_price": "1e3uact"}), "max_price_invalid"),
        (
            json!({"max_price": "0.1234567890123456789uact"}),
            "max_price_invalid",
        ),
        (json!({"max_price": "10000001uact"}), "max_price_invalid"),
        (json!({"prepay": ""}), "period_invalid"),
        (json!({"prepay": "30"}), "period_invalid"),
        (json!({"prepay": "0d"}), "period_invalid"),
        (json!({"prepay": "1.5d"}), "period_invalid"),
        (json!({"prepay": "30D"}), "period_invalid"),
        (json!({"prepay": "99999999999999999999d"}), "period_invalid"),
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
        if code == "period_invalid" {
            assert!(refused.message.starts_with("--prepay: "), "{refused:?}");
        }
    }
    let asked: Vec<String> = world
        .network
        .calls()
        .iter()
        .map(|call| String::from_utf8_lossy(&call.body).into_owned())
        .collect();
    assert!(
        asked.iter().all(|body| !body.contains("aura.xs3")
            && !body.contains("aura.service")
            && !body.contains("aura.deployment")),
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
    // The price of a replica is money too: it has no default either.
    let mut request = mb_request(json!({}));
    request.as_object_mut().unwrap().remove("max_price");
    let without_price = flow
        .call(call("s3.query.mb", request, Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(without_price.code, "invalid_request", "{without_price:?}");
    assert!(world.network.calls().is_empty(), "refused before any query");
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

    assert_eq!(warning_codes(&planned), ["require_tee_false", "no_backups"]);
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

    assert_eq!(warning_codes(&before), Vec::<&str>::new());
    assert_eq!(warning_codes(&platform), Vec::<&str>::new());
    assert_eq!(warning_codes(&still_platform), Vec::<&str>::new());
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
    assert_eq!(missing["hosting"]["lacking"], inner_types());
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

    // A bucket of the organization whose control epoch is no longer the organization's, the
    // seller's after a takeover (XS-57), is another organization's.
    world
        .xs3
        .script_settings(1, |bucket| bucket.control_epoch += 1);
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
        json!({"backup": [format!("{one}:sync"), format!("{one}:sync")]}),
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
        json!({"custody": "owner", "require_tee": "false", "min_copies": 2, "max_price": "10uact"}),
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
    // The bucket, its replicas and its primary are done, and the owner's bucket has no first epoch
    // key from the vault yet.
    assert_eq!(made["unfinished"]["code"], json!("bucket_key_missing"));
    assert_eq!(
        world
            .network
            .calls()
            .iter()
            .filter(|call| call.changing)
            .count(),
        6,
        "the bucket, the deployments, a lease for each of the two replicas, the declarations and \
         the primary"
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

/// What the two replicas of a default request hold the hosting account to at most besides the
/// deposits of their deployments: the ceiling of their reserves at the default price of 10 `uact`
/// a block (432000 blocks each, XS-15).
const REPLICAS_ACT: u128 = 2 * 4_320_000;

/// What the two replicas of a default request take as their reserves once they are declared (XS-15):
/// the price of each lease, 9 and 7 `uact` a block of the default providers a and c, times the 432000
/// blocks of the grace.
const RESERVES: u128 = (9 + 7) * 432_000;

/// What the ceilings of the reserves leave on the account after the declarations: the surplus
/// stays.
const LEFT_BY_THE_CEILINGS: u128 = REPLICAS_ACT - RESERVES;

/// The ACT of the plan, which the swaps these scenarios size, is the deposits of the two
/// deployments, `deposits` `uact` together (each is half of them, the least deposit of the
/// market), and the ceilings of the reserves. The bucket's deposit is in `uakt` alone (C-3) and
/// the genesis of these scenarios sets it to nothing, so that it adds no AKT to the sums. The
/// account holds `uakt` and `uact` besides what the reserves' ceilings need ([`REPLICAS_ACT`]).
fn replica_deposits_in_act(world: &ExampleWorld, deposits: u128, uakt: u128, uact: u128) {
    world.market.set_min_deposit(deposits / 2);
    world.xs3.set_params(Params {
        bucket_deposit: Some(ChainCoin {
            denom: "uakt".to_owned(),
            amount: "0".to_owned(),
        }),
        ..default_params()
    });
    let account = x_ports::chain::identity::hosting_account(1);
    world.node.set_account(
        &account,
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), uakt),
                ("uact".to_owned(), uact + REPLICAS_ACT),
            ],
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
    replica_deposits_in_act(&world, 20_000_000, 10_000_000, 25_000_000);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let made = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["funding"],
        json!({
            "act_needed": (20_000_000 + REPLICAS_ACT).to_string(),
            "act_held": (25_000_000 + REPLICAS_ACT).to_string(),
            "act_incoming": "0",
            "pending_swaps": [],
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
        6,
        "the bucket, the deployments, a lease for each of the two, the declarations and the \
         primary: no swap"
    );
    assert_eq!(
        hosting_holds(&world, "uact"),
        5_000_000 + LEFT_BY_THE_CEILINGS,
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
        LEFT_BY_THE_CEILINGS,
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    assert_eq!(hosting_holds(&world, "uact"), LEFT_BY_THE_CEILINGS + 1);
}

#[scenario]
async fn mb_sizes_the_swap_at_a_price_that_is_no_whole_number_of_dollars() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
        received_of(burn, 1_234_567) - 20_000_000 + LEFT_BY_THE_CEILINGS
    );
}

#[scenario]
async fn mb_swaps_the_least_at_a_price_of_ten_to_fifty_cents_and_under_a_tenth_of_a_cent() {
    // $0.10, $0.30 and $0.50 an AKT, and $0.0005: a swap of the shortfall burns many times more
    // AKT than ACT it gets, and the least is still the least.
    for price in [100_000, 300_000, 500_000, 500] {
        let world = ExampleWorld::new();
        world.node.set_blocks_with_time(true);
        replica_deposits_in_act(&world, 20_000_000, 100_000_000_000_000, 0);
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
            received_of(burn, price) - 20_000_000 + LEFT_BY_THE_CEILINGS,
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
    replica_deposits_in_act(&world, 3_000_000, 100_000_000, 0);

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
    assert_eq!(
        hosting_holds(&world, "uact"),
        6_975_000 + LEFT_BY_THE_CEILINGS
    );
    // With no minimum the swap is the shortfall's own.
    let world = ExampleWorld::new();
    replica_deposits_in_act(&world, 3_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 5_000_000, 0);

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
                 (the most the swap that supplies the ACT of the replicas' deposits and the \
                 ceilings of their reserves may burn)"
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
    world.market.set_min_deposit(0);
    world.node.set_account(
        &account,
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 400_000),
                // The ceilings of the reserves and the two deposits of the hour's prepay.
                ("uact".to_owned(), REPLICAS_ACT + 2 * 6_000),
            ],
        ),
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
async fn a_bucket_deposit_in_uakt_adds_to_the_burn_ceiling_in_the_akt_check_and_stays_out_of_the_act_shortfall()
 {
    // The genesis names the bucket's deposit in uakt (C-3): 1 AKT here. The ACT of the plan is
    // the reserves' ceilings and the two deposits of the hour's prepay, 6 000 each.
    let world = ExampleWorld::new();
    world.market.set_min_deposit(0);
    let hosting = |uakt: u128| {
        world.node.set_account(
            &x_ports::chain::identity::hosting_account(1),
            NodeAccount::base(9, 0, vec![("uakt".to_owned(), uakt)]),
        );
    };
    hosting(100_000_000);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["deposit"],
        json!({"amount": "1000000", "denom": "uakt"})
    );
    assert_eq!(
        planned["funding"]["act_needed"],
        json!((REPLICAS_ACT + 12_000).to_string()),
        "the deposit in uakt is no ACT: {planned}"
    );
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!((REPLICAS_ACT + 12_000).to_string())
    );
    let ceiling = amount_of(&planned["funding"]["swap"]["burn_ceiling"]);

    hosting(1_000_000 + ceiling - 1);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(
        refused.code, "hosting_account_funds_insufficient",
        "{refused:?}"
    );
    assert!(
        refused.message.contains(&format!(
            "can spend {} uakt, and {} uakt is needed (1000000 uakt for the bucket's deposit and \
             {ceiling} uakt, the most the swap that supplies the ACT of the replicas' deposits \
             and the ceilings of their reserves may burn)",
            1_000_000 + ceiling - 1,
            1_000_000 + ceiling
        )),
        "{refused:?}"
    );

    hosting(1_000_000 + ceiling);
    plan(&world, json!({}), "alice").await.unwrap();
}

#[scenario]
async fn mb_cannot_size_a_swap_at_a_price_the_oracle_does_not_stand_behind() {
    let world = ExampleWorld::new();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    world.bme.set_price_healthy(false);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_price_unavailable", "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn mb_reports_a_swap_the_module_cancels_and_leaves_no_bucket() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    assert_eq!(hosting_holds(&world, "uact"), REPLICAS_ACT);
    assert!(world.xs3.bucket(1).is_none(), "no bucket was made");
}

#[scenario]
async fn a_swap_whose_broadcast_is_not_answered_is_an_error_that_names_its_hash() {
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let rpc = world.networks()[0].rpc.clone();
    world
        .network
        .place(&rpc, Rc::new(BroadcastNeverAnswered(world.node.clone())));

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "request_timed_out", "{refused:?}");
    assert!(
        names_a_transaction_hash(&refused.message),
        "the error names the swap that may be on the chain: {}",
        refused.message
    );
    assert!(world.xs3.bucket(1).is_none(), "no bucket was made");
}

#[scenario]
async fn mb_gives_up_on_a_swap_that_never_settles() {
    let world = ExampleWorld::without_buckets();
    // The node's blocks do not come with time here, so no epoch block comes while it waits.
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "swap_not_settled", "{refused:?}");
    assert_eq!(world.bme.pending(), 1);
    assert!(world.xs3.bucket(1).is_none());
}

#[scenario]
async fn a_refusal_before_the_swap_leaves_no_swap_behind() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    // The seller's bucket after a takeover is another organization's.
    world
        .xs3
        .script_settings(1, |bucket| bucket.control_epoch += 1);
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
    // The grantee's steps all went through: its `MsgExec` carried the hosting account's
    // declarations too, and nothing is left to do.
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(made["replicas"][0]["replica_state"], json!("voting"));
    assert_eq!(made["replicas"][0]["primary"], json!(true));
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
async fn mb_shows_the_most_each_transaction_costs_and_the_key_pays_the_fee_of_the_gas_it_signs() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let alice = substitute_public_key("alice").address();
    let before = akt_of(&world, &alice);

    let request = json!({"max_price": "10uact"});
    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    let transactions = planned["transactions"].as_array().unwrap();

    // The swap is simulated; the create that follows it cannot be, nor can the transactions of
    // the replicas, so their gas is the plan's assumption, and the plan says so.
    let kinds: Vec<_> = transactions
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "swap",
            "create",
            "create_deployments",
            "close_deployment",
            "close_deployment",
            "create_lease",
            "create_lease",
            "declare_replicas",
            "update_bucket",
        ]
    );
    // Every gas the plan shows is its bound (G2), the swap's and the create's too.
    assert!(
        transactions
            .iter()
            .all(|each| each["gas_assumed"] == json!(true))
    );
    for transaction in transactions {
        assert!(gas_of(transaction) > 0);
        assert_eq!(transaction["fee"]["denom"], json!("uakt"));
        assert!(amount_of(&transaction["fee"]) > 0);
    }
    assert!(gas_of(&transactions[1]) >= 170_000);
    // Every bid came, so the conditional close is not sent and its fee is not paid.
    let fees: u128 = transactions
        .iter()
        .filter(|each| each["conditional"] == json!(false))
        .map(|each| amount_of(&each["fee"]))
        .sum();

    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&planned)).unwrap();
    make(
        &world,
        json!({"max_price": "10uact", "plan_digest": digest}),
        "alice",
    )
    .await
    .unwrap();

    // The plan shows the most each transaction costs; the key signs the gas of the simulation
    // of the moment (G2), so it pays the fees that were delivered, which are no more.
    let paid = before - akt_of(&world, &alice);
    let delivered: u128 = world
        .node
        .delivered_fees()
        .iter()
        .flat_map(|fee| fee.amount.iter())
        .map(|coin| coin.amount.parse::<u128>().unwrap())
        .sum();
    assert_eq!(
        paid, delivered,
        "the acting key pays the fees that were taken"
    );
    assert!(
        paid <= fees,
        "{paid} is more than the {fees} the plan showed"
    );
    assert!(
        paid < fees,
        "a simulation below the bounds signs less than they"
    );
    // Without a swap the create is simulated too, for a refusal of the chain, and the plan still
    // shows its bound.
    let world = ExampleWorld::new();
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let transactions = planned["transactions"].as_array().unwrap();
    assert_eq!(transactions[0]["what"], json!("create"));
    assert_eq!(transactions[0]["gas_assumed"], json!(true));
}

#[scenario]
async fn mb_refuses_a_key_that_cannot_pay_the_fees_before_it_signs() {
    let world = ExampleWorld::new();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    assert_eq!(hosting_holds(&world, "uact"), 20_000_000 + REPLICAS_ACT);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
        received_of(burn, lower) - 20_000_000 + LEFT_BY_THE_CEILINGS
    );
}

#[scenario]
async fn a_price_that_moves_within_the_threshold_while_the_command_works_still_swaps() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    let held = received_of(20_050_125, 900_000) + REPLICAS_ACT;
    assert!(held < 20_000_000 + REPLICAS_ACT);
    assert!(
        refused.message.contains(&format!("holds {held} ACT")),
        "{refused:?}"
    );
    assert!(refused.message.contains("28640000"), "{refused:?}");
    assert!(world.xs3.bucket(1).is_none(), "no bucket was made");
    assert_eq!(hosting_holds(&world, "uact"), held, "the ACT stays");
}

#[scenario]
async fn a_create_that_would_use_more_gas_than_the_plan_assumed_is_refused_after_the_swap() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
        20_000_000 + REPLICAS_ACT,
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
    assert_eq!(narrow["hosting"]["lacking"], inner_types());
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));

    // One that lists every type of `mb` does.
    let every: Vec<String> = inner_types()
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each.as_str().unwrap().to_owned())
        .collect();
    assert!(every.contains(&create));
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, &every, None);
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
            seconds: now.seconds + 3600,
            nanoseconds: 0,
        }),
    );
    let before = plan(&world, by_bob.clone(), "bob").await.unwrap();
    world.node.commit_block_at(UnixTime {
        seconds: now.seconds + 3610,
        nanoseconds: 0,
    });
    let after = plan(&world, by_bob.clone(), "bob").await.unwrap();
    assert_eq!(before["hosting"]["grant"], json!("present"));
    assert_eq!(after["hosting"]["grant"], json!("missing"));
    assert_eq!(after["hosting"]["lacking"], inner_types());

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

/// C-3: the bucket deposit is in `uakt` alone (`DepositDenom` of the SDK, which `Params.Validate`
/// holds a proposal to), and the hosting account pays it in AKT. A chain that answers it in another
/// denomination, `uact` included, is no chain XS3 knows: `x` keeps no path for it.
#[scenario]
async fn mb_takes_a_bucket_deposit_in_another_denomination_than_uakt_as_node_answer_unreadable() {
    for denom in ["uact", "ibc/AB"] {
        let world = ExampleWorld::new();
        world
            .node
            .answer_query(x_ports::chain::xs3::PARAMS, move |_| {
                Ok(aura_chain_sdk::aura::xs3::v1::QueryParamsResponse {
                    params: Some(Params {
                        bucket_deposit: Some(ChainCoin {
                            denom: denom.to_owned(),
                            amount: "1000000".to_owned(),
                        }),
                        ..default_params()
                    }),
                })
            });

        let planned = plan(&world, json!({}), "alice").await.unwrap_err();
        let refused = make(&world, json!({}), "alice").await.unwrap_err();

        for refusal in [&planned, &refused] {
            assert_eq!(
                refusal.code, "node_answer_unreadable",
                "{denom}: {refusal:?}"
            );
            assert!(refusal.message.contains(denom), "{refusal:?}");
        }
        nothing_was_sent(&world);
    }
}

#[scenario]
async fn mb_warns_of_an_assisted_identity_by_the_identity_of_the_bucket_or_the_organization() {
    let world = ExampleWorld::new();
    xyz_lets_alice_update_its_buckets(&world);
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

    assert_eq!(warning_codes(&invalid), Vec::<&str>::new());
    assert_eq!(warning_codes(&of_the_identity), ["assisted_identity"]);
    assert!(
        of_the_identity["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the identity acme/xyz is at the level assisted")
    );
    assert_eq!(warning_codes(&of_both), ["assisted_identity"]);
    let world = ExampleWorld::new();
    xyz_lets_alice_update_its_buckets(&world);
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
    xyz_lets_alice_update_its_buckets(&world);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let alice = substitute_public_key("alice").address();
    let seen = plan(&world, json!({}), "alice").await.unwrap();
    let transactions = seen["transactions"].as_array().unwrap();
    assert!(transactions.len() == 9 && transactions.iter().all(|each| amount_of(&each["fee"]) > 0));
    let fee_of = |what: &str, replica: Option<u64>| -> u128 {
        transactions
            .iter()
            .filter(|each| each["what"] == json!(what) && each["replica"] == json!(replica))
            .map(|each| amount_of(&each["fee"]))
            .sum()
    };
    // The worst case: the swap, the create, the deployments, the declarations and the update, and
    // for each replica the dearer of its lease and its close, since it sends exactly one of them.
    let total: u128 = fee_of("swap", None)
        + fee_of("create", None)
        + fee_of("create_deployments", None)
        + fee_of("declare_replicas", None)
        + fee_of("update_bucket", None)
        + (0..2)
            .map(|replica| {
                fee_of("create_lease", Some(replica)).max(fee_of("close_deployment", Some(replica)))
            })
            .sum::<u128>();
    assert!(
        total
            < transactions
                .iter()
                .map(|each| amount_of(&each["fee"]))
                .sum::<u128>(),
        "not the sum of all of them"
    );

    // One short of the worst case.
    world.node.set_account(
        &alice,
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), total - 1)]),
    );
    let planned = plan(&world, json!({}), "alice").await.unwrap_err();
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    for refusal in [&planned, &refused] {
        assert_eq!(refusal.code, "signer_funds_insufficient", "{refusal:?}");
        assert!(
            refusal.message.contains(&format!("{total} uakt")),
            "{refusal:?}"
        );
    }
    nothing_was_sent(&world);

    // Exactly the worst case is enough.
    world.node.set_account(
        &alice,
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), total)]),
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
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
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
    assert_eq!(
        hosting_holds(&world, "uact"),
        received(burn) - 20_000_000 + LEFT_BY_THE_CEILINGS
    );
}

// Step 13a: the deployments, bids and leases of the replicas (XS-12, XS-13, XS-16).

use x_ports_substitute::market::ScriptedBid;
use x_router_s3::gas::{Path, Step};

/// What `printf 'aura/xs3/replica/v1\x00\x00\x00\x00\x00\x00\x00\x01' | shasum -a 256` prints: the
/// hash of XS-8 for the bucket 1, made outside Rust (the SDK's own test has the same vector).
const HASH_OF_BUCKET_1: &str = "235082e15b6faa6513ccd40860b49ccc3c67439bcdf187eb4563387ff42f505a";

fn bids_of(world: &ExampleWorld, label: &str, price: u128, after_blocks: Option<u64>) {
    world.market.script_bid(
        &substitute_public_key(label).address(),
        ScriptedBid {
            price,
            window: Some(std::time::Duration::from_secs(7 * 24 * 60 * 60)),
            fraction: 0,
            after_blocks,
        },
    );
}

/// The provider of each deployment's lease, in the order the deployments were made.
fn lease_providers(world: &ExampleWorld) -> Vec<Option<String>> {
    world
        .market
        .deployments()
        .iter()
        .map(|held| {
            world
                .market
                .bids_on(held.dseq)
                .into_iter()
                .find(|bid| {
                    bid.state == aura_chain_sdk::aura::market::v1beta5::bid::State::Active as i32
                })
                .map(|bid| bid.id.unwrap().provider)
        })
        .collect()
}

#[scenario]
async fn mb_makes_each_replica_a_deployment_of_the_fixed_group_with_the_hash_of_xs_8() {
    let world = ExampleWorld::without_buckets();
    let made = make(&world, json!({"max_price": "9.5uact"}), "alice")
        .await
        .unwrap();

    let id: u64 = made["bucket"]["id"].as_str().unwrap().parse().unwrap();
    let deployments = world.market.deployments();
    assert_eq!(
        deployments.len(),
        2,
        "the primary and the one default backup"
    );
    for (index, held) in deployments.iter().enumerate() {
        assert_eq!(
            held.owner,
            x_ports::chain::identity::hosting_account(1).to_string()
        );
        assert_eq!(hex::encode(&held.hash), HASH_OF_BUCKET_1);
        assert_eq!(id, 1);
        // The rule of the dseq: the latest block at execution, the bucket's creation, and the
        // replica's place under 256, so no two replicas of one bucket share one; the bucket's
        // identifier is no part of it.
        let created: u64 = made["transaction"]["height"].as_u64().unwrap();
        let batch: u64 = made["replica_transactions"][0]["height"].as_u64().unwrap();
        let height = held.dseq >> 8;
        assert!(
            created <= height && height < batch,
            "the latest block when the batch was made: {created} <= {height} < {batch}"
        );
        assert_eq!(held.dseq & 0xff, index as u64);
        assert_eq!(
            held.dseq >> 8,
            deployments[0].dseq >> 8,
            "one block for all"
        );
        assert_eq!(
            held.reclamation_min_window,
            Some(std::time::Duration::from_secs(7 * 24 * 60 * 60))
        );
        assert_eq!(
            held.escrow(),
            MIN_DEPOSIT,
            "the deposit of the params, in uact"
        );
        let group = &held.group;
        let attributes: Vec<_> = group
            .requirements
            .iter()
            .flat_map(|requirements| requirements.attributes.iter())
            .map(|attribute| (attribute.key.as_str(), attribute.value.as_str()))
            .collect();
        assert_eq!(attributes, [("capabilities/aura/xs3", "true")]);
        // The group is named after its place, which the continuation matches it by.
        assert_eq!(
            group.name,
            if index == 0 {
                "primary".to_owned()
            } else {
                format!("backup-{index}")
            }
        );
        assert_eq!(group.resources.len(), 1);
        let unit = &group.resources[0];
        assert_eq!(unit.count, 1);
        let volume = &unit.resource.as_ref().unwrap().storage;
        assert_eq!(volume.len(), 1);
        let number =
            |value: &Option<aura_chain_sdk::aura::base::resources::v1beta4::ResourceValue>| {
                String::from_utf8(value.as_ref().unwrap().val.to_vec()).unwrap()
            };
        assert_eq!(
            number(&volume[0].quantity),
            "10737418240",
            "the quota in bytes"
        );
        let volume_attributes: Vec<_> = volume[0]
            .attributes
            .iter()
            .map(|attribute| (attribute.key.as_str(), attribute.value.as_str()))
            .collect();
        assert_eq!(
            volume_attributes,
            [("class", "xs3"), ("persistent", "true")]
        );
        let resources = unit.resource.as_ref().unwrap();
        assert_eq!(number(&resources.cpu.as_ref().unwrap().units), "10");
        assert_eq!(
            number(&resources.memory.as_ref().unwrap().quantity),
            "1048576"
        );
        let price = unit.price.as_ref().unwrap();
        assert_eq!(
            (price.denom.as_str(), price.amount.as_str()),
            ("uact", "9500000000000000000"),
            "the price is --max-price"
        );
    }
    assert_ne!(deployments[0].dseq, deployments[1].dseq);
}

#[scenario]
async fn the_default_backup_takes_the_cheapest_bid_of_another_provider_never_the_primarys() {
    let world = ExampleWorld::without_buckets();
    // The primary's provider bids the least of all, 5; the others 8 and 7.
    bids_of(&world, "provider-a", 5, Some(0));

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(
        lease_providers(&world),
        [Some(provider("provider-a")), Some(provider("provider-c"))],
        "{made}"
    );
    assert_eq!(made["unfinished"], json!(null), "{made}");

    // Two bids at one price: the lower address wins, so the choice is the same on every run.
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-b", 7, Some(0));
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    let lower = provider("provider-b").min(provider("provider-c"));
    assert_eq!(lease_providers(&world)[1], Some(lower));
}

#[scenario]
async fn a_named_provider_that_never_bids_has_its_deployment_closed_and_its_deposit_back() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-a", 9, None);
    let before = hosting_holds(&world, "uact");
    let started = world.clock.monotonic();

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    // It waited the 60 s of the plan, on the clock the pauses move.
    assert!(world.clock.monotonic() - started >= std::time::Duration::from_secs(60));
    assert_eq!(made["unfinished"]["code"], json!("replica_bid_missing"));
    assert_eq!(
        made["unfinished"]["completed_by"],
        json!("repeating_the_command")
    );
    assert_eq!(
        made["missing_bids"][0]["provider"],
        json!(provider("provider-a")),
        "{made}"
    );
    let deployments = world.market.deployments();
    assert!(
        !deployments[0].open && deployments[0].escrow() == 0,
        "the primary's deployment closed"
    );
    assert!(deployments[1].open, "the backup's stays");
    assert_eq!(
        lease_providers(&world),
        [None, Some(provider("provider-c"))]
    );
    assert_eq!(
        before - hosting_holds(&world, "uact"),
        MIN_DEPOSIT,
        "only the backup's deposit is held; the other came back"
    );
}

/// The flow of the world with the chain's waits as the host sets them, in one place.
fn flow_limited(world: &ExampleWorld, limits: x_ports::chain::ChainLimits) -> CallFlow {
    CallFlow::on_ports(
        x_ports::port_set::PortSet::with_chain_limits(world.simple_ports(), limits),
        world.networks(),
    )
    .with_key_check(Rc::new(S3KeyCheck))
    .mount::<XS3Router>()
}

#[scenario]
async fn the_wait_for_bids_is_the_limit_the_host_set() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-a", 9, None);
    let limits = x_ports::chain::ChainLimits {
        bid_wait: std::time::Duration::from_secs(7),
        ..Default::default()
    };
    let started = world.clock.monotonic();

    let made = flow_limited(&world, limits)
        .call(command(json!({"max_price": "10uact"}), "alice"))
        .await
        .unwrap();

    let waited = world.clock.monotonic() - started;
    assert!(
        waited >= std::time::Duration::from_secs(7) && waited < std::time::Duration::from_secs(30),
        "the wait ended at the host's 7 s, not at a constant of the router: {waited:?}"
    );
    assert_eq!(made["unfinished"]["code"], json!("replica_bid_missing"));
    assert!(
        made["missing_bids"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("within 7 s"),
        "{made}"
    );
}

#[scenario]
async fn the_plan_shows_the_bid_wait_of_the_host_s_limits() {
    let world = ExampleWorld::new();
    let limits = x_ports::chain::ChainLimits {
        bid_wait: std::time::Duration::from_secs(90),
        ..Default::default()
    };

    let planned = flow_limited(&world, limits)
        .call(call("s3.query.mb", mb_request(json!({})), Some("alice")))
        .await
        .unwrap();

    let steps = planned["plan"]["steps"].as_array().unwrap();
    let waiting = steps
        .iter()
        .map(|step| step.as_str().unwrap())
        .find(|step| step.starts_with("wait for the bids"))
        .unwrap();
    assert!(
        waiting.contains("at most 90 s") && waiting.contains("the whole 90 s"),
        "{waiting}"
    );
    assert!(!waiting.contains("60 s"), "{waiting}");
}

#[scenario]
async fn a_default_backup_that_finds_no_bid_is_a_missing_bid_too() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-b", 8, None);
    bids_of(&world, "provider-c", 7, None);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(made["unfinished"]["code"], json!("replica_bid_missing"));
    assert_eq!(made["missing_bids"][0]["provider"], json!(null), "{made}");
    assert!(
        made["missing_bids"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("capabilities/aura/xs3")
    );
    assert_eq!(
        lease_providers(&world),
        [Some(provider("provider-a")), None]
    );
}

#[scenario]
async fn the_plan_shows_each_deployment_and_binds_the_deposit_and_the_reserve_ceiling_to_the_act() {
    let world = ExampleWorld::new();
    // 1.000001 uact a block for 432000 blocks is 432000.432: the keeper rounds up.
    let planned = plan(&world, json!({"max_price": "1.000001uact"}), "alice")
        .await
        .unwrap();

    for replica in [&planned["primary"], &planned["backups"][0]] {
        let deployment = &replica["deployment"];
        assert_eq!(
            deployment["requirement"],
            json!("capabilities/aura/xs3=true")
        );
        assert_eq!(deployment["price"], json!("1.000001uact"));
        assert_eq!(
            deployment["deposit"],
            json!({"amount": MIN_DEPOSIT.to_string(), "denom": "uact"})
        );
        assert_eq!(
            deployment["reserve_ceiling"],
            json!({"amount": "432001", "denom": "uact"})
        );
        assert_eq!(deployment["volume"]["bytes"], json!("10737418240"));
    }
    // The deposit of the bucket is in uakt: ACT is two deposits and two reserves.
    assert_eq!(
        planned["funding"]["act_needed"],
        json!((2 * (MIN_DEPOSIT + 432_001)).to_string())
    );
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"));

    // A price that costs less than a unit a block still rounds up to a whole one.
    let cheap = plan(&world, json!({"max_price": "0.0000015uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        cheap["primary"]["deployment"]["reserve_ceiling"]["amount"],
        json!("1")
    );
}

#[scenario]
async fn the_swap_covers_each_deposit_and_each_reserve_ceiling_and_the_surplus_stays() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 10_000_000, 100_000_000, 0);
    let request = json!({"max_price": "10uact"});
    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    let needed = 2 * (5_000_000 + 4_320_000);
    assert_eq!(planned["funding"]["act_needed"], json!(needed.to_string()));
    // The account holds what the two reserves ceilings need, which `replica_deposits_in_act`
    // gives it.
    let shortfall = needed - REPLICAS_ACT;
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!(shortfall.to_string())
    );
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&planned)).unwrap();
    let made = make(
        &world,
        json!({"max_price": "10uact", "plan_digest": digest}),
        "alice",
    )
    .await
    .unwrap();

    let burned = amount_of(&made["swap"]["amount"]);
    assert_eq!(burned, least_burn(shortfall, 1_000_000));
    // The two deposits of the deployments left the account; the reserves did not, since the
    // declaration of 13b takes them, and the surplus stays.
    assert_eq!(
        hosting_holds(&world, "uact"),
        received_of(burned, 1_000_000) + LEFT_BY_THE_CEILINGS - 10_000_000
    );
}

#[scenario]
async fn the_plan_shows_the_gas_and_fee_of_the_replica_transactions_and_the_close_as_conditional() {
    let world = ExampleWorld::new();

    let planned = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    let transactions = planned["transactions"].as_array().unwrap();

    let kinds: Vec<_> = transactions
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "create",
            "create_deployments",
            "close_deployment",
            "close_deployment",
            "create_lease",
            "create_lease",
            "declare_replicas",
            "update_bucket",
        ],
        "the closes come before the leases: they return deposits"
    );
    let conditional: Vec<_> = transactions
        .iter()
        .map(|each| each["conditional"].as_bool().unwrap())
        .collect();
    assert_eq!(
        conditional,
        [false, false, true, true, false, false, false, false]
    );
    assert_eq!(
        transactions
            .iter()
            .map(|each| each["replica"].clone())
            .collect::<Vec<_>>(),
        [
            json!(null),
            json!(null),
            json!(0),
            json!(1),
            json!(0),
            json!(1),
            json!(null),
            json!(null)
        ]
    );
    for each in &transactions[1..] {
        assert_eq!(each["gas_assumed"], json!(true));
        assert!(gas_of(each) > 0 && amount_of(&each["fee"]) > 0);
    }
    // Two replicas: the gas is the measured function of n = 2.
    assert!(gas_of(&transactions[1]) >= Step::CreateDeployments.expected_gas(Path::Direct, 2, 20));
    // One lease: the base and the 19 losing bids of an order of 20; a close, up to 20 open ones.
    assert!(gas_of(&transactions[4]) >= Step::CreateLease.expected_gas(Path::Direct, 2, 20));
    assert!(gas_of(&transactions[2]) >= Step::CloseDeployment.expected_gas(Path::Direct, 2, 20));
}

#[scenario]
async fn a_replica_transaction_over_the_gas_the_plan_assumed_is_replicas_gas_over_expected() {
    for (step, scripted, named, gas) in [
        (
            "create the deployments",
            vec![100_000, 900_000],
            "creating the deployments",
            "900000",
        ),
        (
            "create a lease",
            vec![100_000, 100_000, 3_000_000],
            "creating a lease",
            "3000000",
        ),
    ] {
        let world = ExampleWorld::without_buckets();
        world.node.script_simulated_gas(scripted);

        // The bucket exists, so this is an answer, and the cause is in it.
        let made = make(&world, json!({"max_price": "10uact"}), "alice")
            .await
            .unwrap();

        assert_eq!(
            made["unfinished"]["code"],
            json!("replica_steps_interrupted"),
            "{step}: {made}"
        );
        assert_eq!(
            made["failure"]["code"],
            json!("replicas_gas_over_expected"),
            "{step}: {made}"
        );
        let message = made["failure"]["message"].as_str().unwrap();
        assert!(message.contains(named), "{message}");
        assert!(message.contains(gas), "{message}");
        assert_eq!(made["bucket"]["address"], json!("logs.acme"));
    }
}

#[scenario]
async fn mb_refuses_two_replicas_at_one_provider_before_any_transaction() {
    let world = ExampleWorld::new();
    let one = provider("provider-b");

    for changes in [
        json!({"primary": one, "backup": [format!("{one}:sync")]}),
        json!({"backup": [format!("{one}:sync"), format!("{one}:sync")]}),
    ] {
        let refused = make(&world, changes, "alice").await.unwrap_err();

        assert_eq!(refused.code, "provider_repeated", "{refused:?}");
    }
    nothing_was_sent(&world);
}

#[scenario]
async fn the_gas_of_a_lease_follows_the_order_max_bids_of_the_markets_params() {
    async fn lease_gas(max: u32) -> (Value, u64) {
        let world = ExampleWorld::new();
        world.market.set_order_max_bids(max);
        let planned = plan(&world, json!({"max_price": "10uact"}), "alice")
            .await
            .unwrap();
        let lease = planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|each| each["what"] == json!("create_lease"))
            .unwrap()
            .clone();

        (planned["order_max_bids"].clone(), gas_of(&lease))
    }

    let (twenty, gas_20) = lease_gas(20).await;
    let (thirty, gas_30) = lease_gas(30).await;

    assert_eq!((twenty, thirty), (json!(20), json!(30)));
    assert!(gas_30 > gas_20, "{gas_20} {gas_30}");
    assert!(gas_30 >= Step::CreateLease.expected_gas(Path::Direct, 2, 30));
}

#[scenario]
async fn a_plan_over_the_blocks_gas_limit_is_refused_and_no_limit_passes() {
    let world = ExampleWorld::new();
    let lease_bound = Step::CreateLease.expected_gas(Path::Direct, 2, 20);

    // No limit (-1), the default.
    let unlimited = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(unlimited["block_max_gas"], json!(null));

    // A limit one below the lease's bound, which is the most it asks (G2).
    world
        .node
        .set_block_max_gas(i64::try_from(lease_bound - 1).unwrap());
    let refused = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert!(
        refused.message.contains("the lease of a replica"),
        "{refused:?}"
    );
    assert!(
        refused.message.contains(&lease_bound.to_string()),
        "{refused:?}"
    );
    let command = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();
    assert_eq!(command.code, "transaction_over_block_gas");
    nothing_was_sent(&world);

    // A limit above everything passes and is part of the plan.
    world.node.set_block_max_gas(100_000_000);
    let fits = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(fits["block_max_gas"], json!("100000000"));
}

/// Registers `count` providers of XS3 under the labels `backup-1`, `backup-2`, …, and gives their
/// addresses.
fn xs3_providers(world: &ExampleWorld, count: usize) -> Vec<String> {
    (1..=count)
        .map(|number| {
            let address = substitute_public_key(&format!("backup-{number}")).address();
            world.market.add_provider(
                &address,
                &[
                    ("capabilities/aura/xs3", "true"),
                    ("capabilities/storage/1/class", "xs3"),
                    ("capabilities/storage/1/persistent", "true"),
                ],
            );

            address.to_string()
        })
        .collect()
}

#[scenario]
async fn mb_takes_a_quota_from_5_mib_the_least_the_chain_takes_for_a_volume() {
    let world = ExampleWorld::new();
    let five = 5 * 1024 * 1024;

    for (quota, accepted) in [
        (format!("{}B", five - 1), false),
        ("5119KiB".to_owned(), false),
        ("4MiB".to_owned(), false),
        (format!("{five}B"), true),
        ("5MiB".to_owned(), true),
        ("5120KiB".to_owned(), true),
    ] {
        let outcome = plan(&world, json!({"quota": quota}), "alice").await;

        match (accepted, outcome) {
            (true, Ok(planned)) => assert_eq!(planned["quota"]["bytes"], json!(five.to_string())),
            (false, Err(refused)) => {
                assert_eq!(refused.code, "quota_invalid", "{quota}: {refused:?}");
                assert!(refused.message.contains("5 MiB"), "{refused:?}");
            }
            (accepted, outcome) => panic!("{quota}: accepted {accepted}, outcome {outcome:?}"),
        }
    }
}

#[scenario]
async fn mb_takes_at_most_eight_replicas_and_refuses_more_before_the_chain_is_asked() {
    let world = ExampleWorld::new();
    // Eight deployments and their reserves take more ACT than the world's account holds.
    world.node.set_account(
        &x_ports::chain::identity::hosting_account(1),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), ExampleWorld::HOSTING_FUNDS),
                ("uact".to_owned(), 1_000_000_000),
            ],
        ),
    );
    let backups = xs3_providers(&world, 8);
    let named = |count: usize| -> Vec<String> {
        backups[..count]
            .iter()
            .map(|provider| format!("{provider}:sync"))
            .collect()
    };

    // The primary and 7 backups: 8.
    let planned = plan(&world, json!({"backup": named(7)}), "alice")
        .await
        .unwrap();
    assert_eq!(planned["backups"].as_array().unwrap().len(), 7);

    // The primary and 8 backups: 9, refused before any query.
    let before = world.network.calls().len();
    let refused = plan(&world, json!({"backup": named(8)}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "replicas_too_many", "{refused:?}");
    assert!(refused.message.contains('9'), "{refused:?}");
    let refused = make(&world, json!({"backup": named(8)}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "replicas_too_many", "{refused:?}");
    assert_eq!(
        world.network.calls().len(),
        before,
        "no query, no transaction"
    );
}

#[scenario]
async fn mb_refuses_an_async_backup_in_stage_1a_before_the_chain_is_asked() {
    let world = ExampleWorld::new();
    let backup = format!("{}:async", provider("provider-d"));

    for refused in [
        plan(&world, json!({"backup": [backup]}), "alice")
            .await
            .unwrap_err(),
        make(&world, json!({"backup": [backup]}), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "backup_mode_unsupported", "{refused:?}");
        assert!(refused.message.contains("stage 1a"), "{refused:?}");
        assert!(
            refused.message.contains(&provider("provider-d")),
            "{refused:?}"
        );
    }
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn mb_refuses_a_max_price_of_zero_since_the_chain_takes_no_bid_of_zero() {
    let world = ExampleWorld::new();

    for price in ["0uact", "0.0uact", "0.000000000000000000uact"] {
        let refused = plan(&world, json!({"max_price": price}), "alice")
            .await
            .unwrap_err();

        assert_eq!(refused.code, "max_price_invalid", "{price}: {refused:?}");
        assert!(refused.message.contains("zero"), "{refused:?}");
    }
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn mb_refuses_a_provider_that_can_never_bid_before_any_transaction() {
    use aura_chain_sdk::aura::service::v1::LeaseId;

    let world = ExampleWorld::new();
    xyz_lets_alice_update_its_buckets(&world);
    let lease = |label: &str| LeaseId {
        owner: "aura1owner".to_owned(),
        dseq: 5,
        gseq: 1,
        oseq: 1,
        provider: provider(label),
        bseq: 0,
    };
    // `provider-d` is a provider of hosting, none of XS3; `nobody` is no provider at all.
    let hosting_only = provider("provider-d");
    let nobody = provider("nobody");
    let one = world.aura.add_service("acme/xyz", "one", "xmcp", &[1; 32]);
    world.aura.add_binding(one, lease("provider-d"));

    for (changes, how) in [
        (
            json!({"backup": [format!("{hosting_only}:sync")]}),
            "named with --backup",
        ),
        (json!({"primary": hosting_only}), "named with --primary"),
        (
            json!({"identity": "acme/xyz", "near": "acme/xyz:one"}),
            "runs the service of --near",
        ),
        (
            json!({"identity": "acme/xyz"}),
            "the lease of the identity's single service",
        ),
    ] {
        for refused in [
            plan(&world, changes.clone(), "alice").await.unwrap_err(),
            make(&world, changes.clone(), "alice").await.unwrap_err(),
        ] {
            assert_eq!(refused.code, "provider_not_xs3", "{changes}: {refused:?}");
            assert!(refused.message.contains(&hosting_only), "{refused:?}");
            assert!(refused.message.contains(how), "{how}: {refused:?}");
            assert!(
                refused.message.contains("capabilities/aura/xs3=true"),
                "{refused:?}"
            );
        }
    }
    let unknown = plan(&world, json!({"primary": nobody}), "alice")
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "provider_not_xs3", "{unknown:?}");
    assert!(
        unknown.message.contains("is no registered provider"),
        "{unknown:?}"
    );
    nothing_was_sent(&world);

    // A provider of XS3 named in the same places is taken.
    let planned = plan(
        &world,
        json!({"primary": provider("provider-b"), "backup": [format!("{}:sync", provider("provider-c"))]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(
        planned["backups"][0]["provider"],
        json!(provider("provider-c"))
    );
}

#[scenario]
async fn mb_refuses_a_reclamation_window_the_market_does_not_allow_before_any_transaction() {
    let days = |days: u64| std::time::Duration::from_secs(days * 24 * 60 * 60);

    // The deployments ask for 7 days: a market whose minimum is 8 or whose maximum is 3 refuses
    // them, and the whole of `mb` after the swap and the bucket would fail.
    for (min, max) in [(days(8), days(30)), (days(1), days(3))] {
        let world = ExampleWorld::new();
        world.market.set_reclamation_bounds(min, max);

        for refused in [
            plan(&world, json!({}), "alice").await.unwrap_err(),
            make(&world, json!({}), "alice").await.unwrap_err(),
        ] {
            assert_eq!(
                refused.code, "reclamation_window_not_allowed",
                "{min:?} {max:?}: {refused:?}"
            );
            assert!(refused.message.contains("7 days"), "{refused:?}");
            assert!(
                refused
                    .message
                    .contains(&format!("{} to {}", min.as_secs(), max.as_secs())),
                "{refused:?}"
            );
        }
        nothing_was_sent(&world);
    }

    // Exactly 7 days is inside.
    let world = ExampleWorld::new();
    world.market.set_reclamation_bounds(days(7), days(7));
    plan(&world, json!({}), "alice").await.unwrap();
}

#[scenario]
async fn a_default_backup_waits_the_full_60_seconds_and_takes_the_cheapest_bid_of_them_all() {
    let world = ExampleWorld::without_buckets();
    // The primary's provider bids at once, and so does `provider-b` for 8; `provider-c`, which
    // asks 7, bids 30 blocks after the order, 30 s on the steered clock.
    bids_of(&world, "provider-a", 9, Some(1));
    bids_of(&world, "provider-b", 8, Some(1));
    bids_of(&world, "provider-c", 7, Some(30));
    let started = world.clock.monotonic();

    let made = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        lease_providers(&world),
        [Some(provider("provider-a")), Some(provider("provider-c"))],
        "the cheapest bid of the whole window, not the first that came: {made}"
    );
    assert!(
        world.clock.monotonic() - started >= std::time::Duration::from_secs(60),
        "the default backup takes the full window"
    );
}

#[scenario]
async fn the_wait_ends_as_soon_as_every_named_provider_has_a_bid() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, Some(1));
    bids_of(&world, "provider-c", 7, Some(2));
    let started = world.clock.monotonic();
    let backup = format!("{}:sync", provider("provider-c"));

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .unwrap();

    assert_eq!(
        lease_providers(&world),
        [Some(provider("provider-a")), Some(provider("provider-c"))],
        "{made}"
    );
    assert!(
        world.clock.monotonic() - started < std::time::Duration::from_secs(10),
        "both named providers bid within 2 blocks, and the wait does not go on to 60 s"
    );
}

/// The `unfinished` code, the `failure` code and the deployments of an answer, as the person sees
/// them: `(dseq state, lease provider)` for each replica.
fn replicas_of(made: &Value) -> Vec<(String, Option<String>)> {
    made["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|replica| {
            (
                replica["state"].as_str().unwrap().to_owned(),
                replica["provider"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

#[scenario]
async fn a_lease_the_chain_refuses_ends_in_an_answer_with_what_is_on_chain() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, Some(1));
    bids_of(&world, "provider-c", 7, Some(1));
    // Once the lease of the primary is on the chain, `provider-c` withdraws the bid the second
    // lease would take: that lease is refused.
    let market = world.market.clone();
    let withdrawn = Rc::new(Cell::new(false));
    let done = withdrawn.clone();
    let provider_c = substitute_public_key("provider-c").address();
    world.node.on_end_block(move |_height, bank| {
        let deployments = market.deployments();
        let leased = deployments.first().is_some_and(|first| {
            market.bids_on(first.dseq).iter().any(|bid| {
                bid.state == aura_chain_sdk::aura::market::v1beta5::bid::State::Active as i32
            })
        });
        if leased && !done.get() {
            done.set(true);
            market
                .withdraw_bid(
                    bank,
                    &provider_c,
                    &deployments[1].owner,
                    deployments[1].dseq,
                )
                .unwrap();
        }
    });
    let backup = format!("{}:sync", provider("provider-c"));

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .expect("the bucket exists, so the answer is no error");

    assert!(withdrawn.get());
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(
        made["unfinished"]["completed_by"],
        json!("repeating_the_command")
    );
    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("bid not open"),
        "{made}"
    );
    // Everything that is on the chain: the bucket, both deployments, the first lease.
    assert_eq!(made["bucket"]["address"], json!("logs.acme"));
    assert_eq!(made["swap"], json!(null));
    assert_eq!(
        replicas_of(&made),
        [
            ("open".to_owned(), Some(provider("provider-a"))),
            ("open".to_owned(), None)
        ]
    );
    assert_eq!(
        made["replica_transactions"].as_array().unwrap().len(),
        2,
        "the deployments and the one lease"
    );
}

#[scenario]
async fn a_deployments_batch_the_chain_refuses_is_an_answer_with_the_bucket_and_no_deployments() {
    let world = ExampleWorld::without_buckets();
    // The ACT of the hosting account is gone once the bucket is made: the batch of deployments
    // is refused when the key simulates it.
    let account = x_ports::chain::identity::hosting_account(1);
    let xs3 = world.xs3.clone();
    world.node.on_end_block(move |_height, bank| {
        if xs3.bucket(1).is_some() {
            bank.take(&account, "uact", 20_000_000).ok();
        }
    });

    let made = make(&world, json!({}), "alice").await.expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    assert_eq!(made["bucket"]["address"], json!("logs.acme"));
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert!(world.market.deployments().is_empty());
}

#[scenario]
async fn a_read_that_fails_while_the_bids_are_waited_for_is_an_answer_with_the_open_deployments() {
    let world = ExampleWorld::without_buckets();
    world.node.answer_query(x_ports::chain::market::BIDS, |_| {
        Err(x_ports_substitute::chain_node::NodeRefusal::status(
            x_ports_substitute::chain_node::GrpcCode::Internal,
            "the node is down",
        ))
    });

    let made = make(&world, json!({}), "alice").await.expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert!(made["failure"]["code"].is_string(), "{made}");
    assert_eq!(
        replicas_of(&made),
        [("open".to_owned(), None), ("open".to_owned(), None)],
        "both deployments are on the chain, with their deposits in escrow"
    );
    assert_eq!(made["replica_transactions"].as_array().unwrap().len(), 1);
}

#[scenario]
async fn a_cancel_while_the_bids_are_waited_for_is_an_answer_too() {
    let world = ExampleWorld::without_buckets();
    // No provider bids; the blocks come with time, and the person cancels 5 blocks after the
    // deployments.
    world.node.set_blocks_with_time(true);
    for label in ["provider-a", "provider-b", "provider-c"] {
        bids_of(&world, label, 9, None);
    }
    let cancellation = Cancellation::new();
    let to_cancel = cancellation.clone();
    let market = world.market.clone();
    world.node.on_end_block(move |height, _bank| {
        if market
            .deployments()
            .first()
            .is_some_and(|first| height >= first.created_at + 5)
        {
            to_cancel.cancel();
        }
    });

    let made = flow_on(&world)
        .call(CallOptions {
            cancellation,
            ..command(json!({}), "alice")
        })
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("cancelled"), "{made}");
    assert_eq!(
        replicas_of(&made),
        [("open".to_owned(), None), ("open".to_owned(), None)]
    );
}

#[scenario]
async fn a_close_that_returns_deposits_is_sent_before_the_leases() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    bids_of(&world, "provider-c", 7, Some(1));
    let backup = format!("{}:sync", provider("provider-c"));
    // The block in which each step shows on the chain.
    let market = world.market.clone();
    let closed_at = Rc::new(Cell::new(0u64));
    let leased_at = Rc::new(Cell::new(0u64));
    let (closed, leased) = (closed_at.clone(), leased_at.clone());
    world.node.on_end_block(move |height, _bank| {
        let deployments = market.deployments();
        if deployments.len() == 2 {
            if closed.get() == 0 && !deployments[0].open {
                closed.set(height);
            }
            let has_lease = market.bids_on(deployments[1].dseq).iter().any(|bid| {
                bid.state == aura_chain_sdk::aura::market::v1beta5::bid::State::Active as i32
            });
            if leased.get() == 0 && has_lease {
                leased.set(height);
            }
        }
    });

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .unwrap();

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_bid_missing"),
        "{made}"
    );
    assert!(closed_at.get() > 0 && leased_at.get() > 0, "{made}");
    assert!(
        closed_at.get() < leased_at.get(),
        "the close of the deployment without a bid, which returns its deposit, comes first: \
         {} {}",
        closed_at.get(),
        leased_at.get()
    );
}

#[scenario]
async fn the_blocks_gas_limit_takes_gas_wanted_equal_to_it_and_the_conditional_close_counts() {
    let world = ExampleWorld::new();
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let gas_wanted = |what: &str| -> u64 {
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|each| each["what"] == json!(what))
            .map(gas_of)
            .max()
            .unwrap()
    };
    let (deployments, lease, close) = (
        gas_wanted("create_deployments"),
        gas_wanted("create_lease"),
        gas_wanted("close_deployment"),
    );
    assert!(
        deployments < lease && lease < close,
        "{deployments} {lease} {close}: the close is the heaviest, and only it is conditional"
    );
    let limit = |gas: u64| world.node.set_block_max_gas(i64::try_from(gas).unwrap());

    // The block takes a transaction that asks exactly its limit (it refuses only above it).
    limit(close);
    let fits = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(fits["block_max_gas"], json!(close.to_string()));

    // A limit that takes the deployments and the lease and not the close is refused through the
    // conditional close alone: it is sent when a provider does not bid, so it must fit too.
    limit(close - 1);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert!(
        refused
            .message
            .contains("the conditional close of a deployment"),
        "{refused:?}"
    );
    limit(lease);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert!(
        refused
            .message
            .contains("the conditional close of a deployment"),
        "{refused:?}"
    );
    // And the lease, when the limit is under its gas but over the deployments'.
    limit(lease - 1);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert!(
        refused.message.contains("the lease of a replica")
            || refused.message.contains("conditional"),
        "{refused:?}"
    );
}

#[scenario]
async fn a_simulation_at_the_plans_bound_passes_and_the_bound_counts_every_replica() {
    let two = Step::CreateDeployments.expected_gas(Path::Direct, 2, 20);
    let one = Step::CreateDeployments.expected_gas(Path::Direct, 1, 20);
    assert!(one < two);

    // Exactly the bound of the steps for two replicas passes: the command refuses only above it.
    let world = ExampleWorld::without_buckets();
    world.node.script_simulated_gas(vec![
        100_000,
        two,
        Step::CreateLease.expected_gas(Path::Direct, 2, 20),
    ]);
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");

    // A simulation between the bound for one replica and the bound for two is within the plan's
    // two replicas.
    let world = ExampleWorld::without_buckets();
    world
        .node
        .script_simulated_gas(vec![100_000, one + (two - one) / 2]);
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");

    // One above the bound is refused.
    let world = ExampleWorld::without_buckets();
    world.node.script_simulated_gas(vec![100_000, two + 1]);
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
}

// Step 13a, third fix round: the answer once the bucket exists (D1), the truth of `missing_bids`,
// the hash of an unknown step, the provider the market matches, the collision of a `dseq`.

/// Whether `text` holds the hash of a transaction as the node names it: 64 upper-case hex digits.
fn names_a_transaction_hash(text: &str) -> bool {
    text.split(|each: char| !each.is_ascii_hexdigit())
        .any(|word| word.len() == 64 && word == word.to_ascii_uppercase())
}

/// A read of the bucket by its identifier that always fails, counting the reads. The command
/// reads a bucket by its identifier only after the create.
fn bucket_reads_fail(world: &ExampleWorld) -> Rc<Cell<u32>> {
    let reads = Rc::new(Cell::new(0));
    let counted = reads.clone();
    world
        .node
        .answer_query(x_ports::chain::xs3::BUCKET, move |_| {
            counted.set(counted.get() + 1);
            Err(x_ports_substitute::chain_node::NodeRefusal::status(
                x_ports_substitute::chain_node::GrpcCode::Internal,
                "the node is down",
            ))
        });

    reads
}

#[scenario]
async fn a_bucket_read_that_fails_after_the_create_is_an_answer_with_the_replicas_made() {
    let world = ExampleWorld::without_buckets();
    let reads = bucket_reads_fail(&world);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("the bucket exists, so the answer is no error");

    // The router reads the bucket twice, once for the update with the primary, which carries
    // every setting of the bucket as the chain holds it, and once for the answer: the network port
    // retries a reading call that failed transiently, the router writes no retry loop. The answer
    // says what x sent.
    assert_eq!(reads.get(), 2, "{made}");
    assert!(made["failure"]["code"].is_string(), "{made}");
    assert_eq!(
        made["bucket"],
        json!({
            "id": "1",
            "ref": null,
            "address": "logs.acme",
            "identity": "acme",
            "custody": "platform",
            "require_tee": true,
            "state": "new",
            "stale": false,
        }),
        "the bucket as x sent it, with the id of the create's result and no ref"
    );
    assert_eq!(made["min_copies"], json!(1));
    assert!(made["transaction"]["hash"].is_string(), "{made}");
    // The replicas are made, and the answer keeps them.
    assert_eq!(
        replicas_of(&made),
        [
            ("open".to_owned(), Some(provider("provider-a"))),
            ("open".to_owned(), Some(provider("provider-c")))
        ]
    );
    assert_eq!(
        made["replica_transactions"].as_array().unwrap().len(),
        4,
        "the deployments, the two leases and the declarations: the primary waits for the read"
    );
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    // The votes are not waited for: the read that the update needs failed first.
    assert_eq!(made["replicas"][0]["replica_state"], json!("learning"));
    assert_eq!(made["replicas"][0]["primary"], json!(false));
}

#[scenario]
async fn a_bucket_read_that_fails_after_the_closes_and_the_leases_keeps_all_of_them() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    bids_of(&world, "provider-c", 7, Some(1));
    bucket_reads_fail(&world);
    let backup = format!("{}:sync", provider("provider-c"));

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .expect("an answer");

    assert!(made["failure"]["code"].is_string(), "{made}");
    assert_eq!(made["bucket"]["ref"], json!(null));
    assert_eq!(
        replicas_of(&made),
        [
            ("closed".to_owned(), None),
            ("open".to_owned(), Some(provider("provider-c")))
        ]
    );
    assert_eq!(
        made["missing_bids"][0]["provider"],
        json!(provider("provider-a"))
    );
    assert_eq!(
        made["replica_transactions"].as_array().unwrap().len(),
        3,
        "the deployments, the close and the lease"
    );
    assert_eq!(made["unfinished"]["code"], json!("replica_bid_missing"));
}

#[scenario]
async fn a_create_result_that_cannot_be_decoded_is_an_answer_with_no_replica_steps() {
    let world = ExampleWorld::without_buckets();
    world
        .aura
        .garble_hosted_response::<aura_chain_sdk::aura::xs3::v1::MsgCreateBucket>()
        .expect("the xs3 module hosts MsgCreateBucket");

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("the bucket exists, so the answer is no error");

    assert!(world.xs3.bucket(1).is_some(), "the bucket is on the chain");
    assert_eq!(made["failure"]["code"], json!("node_answer_unreadable"));
    assert_eq!(
        made["bucket"],
        json!({
            "id": null,
            "ref": null,
            "address": "logs.acme",
            "identity": "acme",
            "custody": "platform",
            "require_tee": true,
            "state": "new",
            "stale": false,
        })
    );
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert!(world.market.deployments().is_empty(), "no replica step");
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    assert!(made["transaction"]["hash"].is_string(), "{made}");
}

#[scenario]
async fn a_create_result_with_no_bucket_id_is_an_answer_with_no_replica_steps() {
    // An empty result decodes to the default message, with the identifier 0, which no bucket has
    // (the chain's identifiers begin at 1): it is no identifier, so no replica step begins.
    let world = ExampleWorld::without_buckets();
    world
        .aura
        .empty_hosted_response::<aura_chain_sdk::aura::xs3::v1::MsgCreateBucket>()
        .expect("the xs3 module hosts MsgCreateBucket");

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("the bucket exists, so the answer is no error");

    assert!(world.xs3.bucket(1).is_some(), "the bucket is on the chain");
    assert_eq!(made["failure"]["code"], json!("node_answer_unreadable"));
    assert_eq!(made["bucket"]["id"], json!(null), "{made}");
    assert_eq!(made["bucket"]["ref"], json!(null), "{made}");
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert!(world.market.deployments().is_empty(), "no replica step");
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
}

#[scenario]
async fn a_create_that_is_in_a_block_but_cannot_be_read_is_an_answer_with_no_id() {
    // The block took the create with code 0 and its messages ran, so the bucket exists; the data
    // of the transaction cannot be read, so there is no identifier and no replica step.
    let world = ExampleWorld::without_buckets();
    world.node.set_inclusions_garbled(true);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("the bucket exists, so the answer is no error");

    assert!(world.xs3.bucket(1).is_some(), "the bucket is on the chain");
    assert_eq!(made["failure"]["code"], json!("node_answer_unreadable"));
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        names_a_transaction_hash(message),
        "the failure names the transaction: {message}"
    );
    assert_eq!(
        made["bucket"],
        json!({
            "id": null,
            "ref": null,
            "address": "logs.acme",
            "identity": "acme",
            "custody": "platform",
            "require_tee": true,
            "state": "new",
            "stale": false,
        }),
        "the bucket as x sent it, with no id and no ref"
    );
    assert_eq!(made["transaction"], json!(null), "{made}");
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert!(world.market.deployments().is_empty(), "no replica step");
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
}

#[scenario]
async fn a_cancel_while_the_create_is_waited_for_is_an_error_that_keeps_its_hash() {
    use sha2::{Digest, Sha256};

    // Nothing proves the bucket exists: the person cancelled before the block was seen, so the
    // command is an error, and it names the transaction that may be on the chain.
    let world = ExampleWorld::without_buckets();
    let cancellation = Cancellation::new();
    let to_cancel = cancellation.clone();
    let xs3 = world.xs3.clone();
    world.node.on_end_block(move |_height, _bank| {
        if xs3.bucket(1).is_some() {
            to_cancel.cancel();
        }
    });

    let refused = flow_on(&world)
        .call(CallOptions {
            cancellation,
            ..command(json!({"max_price": "10uact"}), "alice")
        })
        .await
        .expect_err("the create's outcome is unknown");

    assert_eq!(refused.code, "cancelled", "{refused:?}");
    let hash = hex::encode_upper(Sha256::digest(
        world.node.included_tx_bytes(world.node.height()),
    ));
    assert!(
        refused.message.contains(&hash),
        "the error names the create, {hash}: {refused:?}"
    );
    assert!(world.market.deployments().is_empty(), "no replica step");
}

#[scenario]
async fn a_status_that_fails_when_the_steps_begin_is_an_answer_with_no_deployments() {
    let world = ExampleWorld::without_buckets();
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    world.node.on_end_block(move |_height, _bank| {
        if xs3.bucket(1).is_some() {
            node.set_status_failing(true);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert!(made["failure"]["code"].is_string(), "{made}");
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert!(world.market.deployments().is_empty());
}

#[scenario]
async fn a_read_of_the_default_backups_attributes_that_fails_is_an_answer_with_the_open_deployments()
 {
    use aura_chain_sdk::aura::provider::v1beta4::{Provider, QueryProviderResponse};

    let world = ExampleWorld::without_buckets();
    // The provider reads answer as the world's providers do until the deployments are made; then
    // the node goes down for them.
    let market = world.market.clone();
    world
        .node
        .answer_query(x_ports::chain::provider::PROVIDER, move |request| {
            if !market.deployments().is_empty() {
                return Err(x_ports_substitute::chain_node::NodeRefusal::status(
                    x_ports_substitute::chain_node::GrpcCode::Internal,
                    "the node is down",
                ));
            }
            let attribute =
                |key: &str, value: &str| aura_chain_sdk::aura::base::attributes::v1::Attribute {
                    key: key.to_owned(),
                    value: value.to_owned(),
                };

            Ok(QueryProviderResponse {
                provider: Some(Provider {
                    owner: request.owner,
                    attributes: vec![
                        attribute("capabilities/aura/xs3", "true"),
                        attribute("capabilities/storage/1/class", "xs3"),
                        attribute("capabilities/storage/1/persistent", "true"),
                    ],
                    ..Default::default()
                }),
            })
        });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert!(made["failure"]["code"].is_string(), "{made}");
    assert_eq!(
        replicas_of(&made),
        [("open".to_owned(), None), ("open".to_owned(), None)]
    );
    assert_eq!(made["replica_transactions"].as_array().unwrap().len(), 1);
}

/// Makes the transactions the node takes from now, when `when` says so, hidden from every look
/// for them: their outcome is unknown to the caller.
fn hide_transactions_when(world: &ExampleWorld, when: impl Fn() -> bool + 'static) {
    let node = world.node.clone();
    world.node.on_end_block(move |_height, _bank| {
        if when() {
            node.set_looks_before_inclusion(u32::MAX);
        }
    });
}

/// The node, except that a broadcast of a transaction is never answered: the request reached
/// the node, which took the transaction, and the answer does not come within the host's time.
struct BroadcastNeverAnswered(Rc<x_ports_substitute::SubstituteNode>);

impl x_ports_substitute::SubstituteServer for BroadcastNeverAnswered {
    fn answer(
        &self,
        call: &x_ports_substitute::network::ReceivedCall,
    ) -> x_ports_substitute::network::ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        if parsed["method"] == json!("broadcast_tx_sync") {
            return x_ports_substitute::network::ServerAnswer::Silent;
        }

        self.0.answer(call)
    }
}

#[scenario]
async fn a_create_whose_broadcast_is_not_answered_is_an_error_that_names_its_hash() {
    // No block was seen for the create, so it is not known to exist (D1 answers only a create a
    // block took): an error, with the transaction that may be on the chain.
    let world = ExampleWorld::without_buckets();
    let rpc = world.networks()[0].rpc.clone();
    world
        .network
        .place(&rpc, Rc::new(BroadcastNeverAnswered(world.node.clone())));

    let refused = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect_err("no answer, and no block seen: no bucket is known");

    assert_eq!(refused.code, "request_timed_out", "{refused:?}");
    assert!(
        names_a_transaction_hash(&refused.message),
        "the error names the transaction that may be on the chain: {}",
        refused.message
    );
    assert!(world.market.deployments().is_empty(), "no replica step");
}

#[scenario]
async fn a_deployments_batch_with_an_unknown_outcome_is_unknown_and_keeps_its_hash() {
    let world = ExampleWorld::without_buckets();
    let xs3 = world.xs3.clone();
    hide_transactions_when(&world, move || xs3.bucket(1).is_some());

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("tx_not_included"), "{made}");
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        names_a_transaction_hash(message),
        "the failure names the transaction whose outcome is unknown: {message}"
    );
    assert_eq!(
        replicas_of(&made),
        [("unknown".to_owned(), None), ("unknown".to_owned(), None)]
    );
}

#[scenario]
async fn a_cancel_after_the_batch_was_sent_is_unknown_and_names_the_transaction_that_may_be_on_chain()
 {
    use sha2::{Digest, Sha256};

    let world = ExampleWorld::without_buckets();
    let cancellation = Cancellation::new();
    let to_cancel = cancellation.clone();
    let market = world.market.clone();
    // The block that takes the batch ends, and the person cancels before the first look for it.
    world.node.on_end_block(move |_height, _bank| {
        if market.deployments().len() == 2 {
            to_cancel.cancel();
        }
    });

    let made = flow_on(&world)
        .call(CallOptions {
            cancellation,
            ..command(json!({"max_price": "10uact"}), "alice")
        })
        .await
        .expect("an answer");

    assert_eq!(made["failure"]["code"], json!("cancelled"), "{made}");
    let batch = world.market.deployments()[0].created_at;
    let hash = hex::encode_upper(Sha256::digest(world.node.included_tx_bytes(batch)));
    assert!(
        made["failure"]["message"].as_str().unwrap().contains(&hash),
        "the failure names the batch, {hash}: {made}"
    );
    assert_eq!(
        replicas_of(&made),
        [("unknown".to_owned(), None), ("unknown".to_owned(), None)]
    );
}

#[scenario]
async fn a_close_with_an_unknown_outcome_is_unknown_and_keeps_its_hash() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    let market = world.market.clone();
    hide_transactions_when(&world, move || market.deployments().len() == 2);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("tx_not_included"), "{made}");
    assert!(
        names_a_transaction_hash(made["failure"]["message"].as_str().unwrap()),
        "{made}"
    );
    assert_eq!(
        replicas_of(&made),
        [("unknown".to_owned(), None), ("open".to_owned(), None)],
        "the close of the primary's deployment is unknown, and the other was not tried"
    );
    assert_eq!(
        made["missing_bids"],
        json!([]),
        "a close that is not known to have gone through lists nothing"
    );
}

#[scenario]
async fn a_closed_deployment_is_closed_in_the_answer() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    let backup = format!("{}:sync", provider("provider-c"));

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .unwrap();

    assert_eq!(
        replicas_of(&made),
        [
            ("closed".to_owned(), None),
            ("open".to_owned(), Some(provider("provider-c")))
        ],
        "{made}"
    );
}

/// The simulation of the close of `provider-a`'s deployment is the third of a command with no
/// swap: the create, the deployments, and then the closes in order.
#[scenario]
async fn missing_bids_list_only_the_deployments_whose_close_went_through() {
    let both = |world: &ExampleWorld| {
        world.node.set_blocks_with_time(true);
        bids_of(world, "provider-a", 9, None);
        bids_of(world, "provider-b", 8, None);
        json!({
            "primary": provider("provider-a"),
            "backup": [format!("{}:sync", provider("provider-b"))],
        })
    };

    // Neither named provider bids, and the first close is refused: nothing is closed, so nothing
    // is listed as missing, and both deployments are open.
    let world = ExampleWorld::without_buckets();
    let request = both(&world);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 9_000_000]);
    let made = make(&world, request, "alice").await.expect("an answer");
    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    assert_eq!(made["missing_bids"], json!([]), "{made}");
    assert_eq!(
        replicas_of(&made),
        [("open".to_owned(), None), ("open".to_owned(), None)]
    );
    assert_eq!(made["replica_transactions"].as_array().unwrap().len(), 1);

    // The first close goes through and the second is refused: only the first is listed, and it
    // is the one whose deployment is closed. A failure and a missing bid together are
    // `replica_steps_interrupted`.
    let world = ExampleWorld::without_buckets();
    let request = both(&world);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 100_000, 9_000_000]);
    let made = make(&world, request, "alice").await.expect("an answer");
    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    assert_eq!(made["missing_bids"].as_array().unwrap().len(), 1, "{made}");
    assert_eq!(
        made["missing_bids"][0]["provider"],
        json!(provider("provider-a"))
    );
    assert_eq!(
        replicas_of(&made),
        [("closed".to_owned(), None), ("open".to_owned(), None)]
    );
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "the failure wins over the missing bid: {made}"
    );
}

#[scenario]
async fn a_refused_close_stops_the_steps_so_no_lease_follows() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    bids_of(&world, "provider-c", 7, Some(1));
    let backup = format!("{}:sync", provider("provider-c"));
    // The first close is the third simulation.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 9_000_000]);

    let made = make(&world, json!({"backup": [backup]}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    assert_eq!(
        lease_providers(&world),
        [None, None],
        "the lease of the backup, which had its bid, was not sent"
    );
    assert_eq!(made["replica_transactions"].as_array().unwrap().len(), 1);
}

#[scenario]
async fn a_close_is_checked_against_the_closes_bound_and_signed_with_the_closes_gas() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    let close_bound = Step::CloseDeployment.expected_gas(Path::Direct, 1, 20);
    assert!(close_bound > Step::CreateLease.expected_gas(Path::Direct, 1, 20));
    // The simulation of the close takes exactly the close's bound, which the lease's bound is
    // below.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, close_bound]);
    let planned = plan(&world, json!({"no_backups": true}), "alice")
        .await
        .unwrap();
    let planned_close = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|each| each["what"] == json!("close_deployment"))
        .unwrap();

    // The plan simulated the create once, so the script is for the command.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, close_bound]);
    let made = make(&world, json!({"no_backups": true}), "alice")
        .await
        .expect("an answer");

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(replicas_of(&made), [("closed".to_owned(), None)]);
    let close = &made["replica_transactions"][1];
    assert_eq!(
        close["gas_wanted"].as_u64().unwrap(),
        gas_of(planned_close),
        "the gas the close asked is the close's, not the lease's: {made}"
    );
}

#[scenario]
async fn the_commands_gas_bound_follows_the_order_max_bids_of_the_market() {
    let bound = Step::CreateLease.expected_gas(Path::Direct, 2, 5);
    assert!(bound < Step::CreateLease.expected_gas(Path::Direct, 2, 20));

    // A lease that simulates at the bound for an order of 5 passes.
    let world = ExampleWorld::without_buckets();
    world.market.set_order_max_bids(5);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, bound]);
    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");

    // One above it is refused, though the bound for the default of 20 would take it.
    let world = ExampleWorld::without_buckets();
    world.market.set_order_max_bids(5);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, bound + 1]);
    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
}

/// Registers `label` as a provider with `attributes` that no bid of it is scripted for.
fn provider_with(world: &ExampleWorld, label: &str, attributes: &[(&str, &str)]) -> String {
    let address = substitute_public_key(label).address();
    world.market.add_provider(&address, attributes);

    address.to_string()
}

#[scenario]
async fn a_provider_the_market_would_not_match_is_refused_when_named() {
    let world = ExampleWorld::new();
    let flag = ("capabilities/aura/xs3", "true");
    let class = ("capabilities/storage/1/class", "xs3");
    let persistent = ("capabilities/storage/1/persistent", "true");

    let no_flag = "has not the attribute capabilities/aura/xs3=true";
    let no_volume = "has no persistent volume of class xs3 (one capabilities/storage/<n> group";

    for (label, held, reason, other) in [
        ("flag-only", vec![flag], no_volume, no_flag),
        ("volume-only", vec![class, persistent], no_flag, no_volume),
        (
            "not-persistent",
            vec![flag, class, ("capabilities/storage/1/persistent", "false")],
            no_volume,
            no_flag,
        ),
        (
            "other-class",
            vec![flag, ("capabilities/storage/1/class", "beta3"), persistent],
            no_volume,
            no_flag,
        ),
        (
            "split-in-two-groups",
            vec![flag, class, ("capabilities/storage/2/persistent", "true")],
            no_volume,
            no_flag,
        ),
    ] {
        let address = provider_with(&world, label, &held);
        for changes in [
            json!({"backup": [format!("{address}:sync")]}),
            json!({"primary": address}),
        ] {
            for refused in [
                plan(&world, changes.clone(), "alice").await.unwrap_err(),
                make(&world, changes.clone(), "alice").await.unwrap_err(),
            ] {
                assert_eq!(refused.code, "provider_not_xs3", "{label}: {refused:?}");
                assert!(refused.message.contains(&address), "{refused:?}");
                assert!(
                    refused.message.contains(reason),
                    "{label} is refused for: {reason}: {refused:?}"
                );
                assert!(
                    !refused.message.contains(other),
                    "{label} is not refused for: {other}: {refused:?}"
                );
            }
        }
    }
    nothing_was_sent(&world);

    // The flag with the volume, in any group and among other attributes, is taken.
    let complete = provider_with(
        &world,
        "complete",
        &[
            flag,
            ("capabilities/storage/3/size", "10"),
            ("capabilities/storage/3/class", "xs3"),
            ("capabilities/storage/3/persistent", "true"),
        ],
    );
    let planned = plan(
        &world,
        json!({"backup": [format!("{complete}:sync")]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(planned["backups"][0]["provider"], json!(complete));
}

#[scenario]
async fn a_default_backup_never_takes_a_provider_the_market_would_not_have_matched() {
    let world = ExampleWorld::without_buckets();
    // `provider-c` bids the least, and loses its volume between its bid and the choice, as a
    // provider that updates its attributes does: the market matched it when it bid, and x asks
    // again whom it takes.
    let market = world.market.clone();
    let provider_c = substitute_public_key("provider-c").address();
    world.node.on_end_block(move |_height, _bank| {
        let bid_of_c = market.deployments().get(1).is_some_and(|backup| {
            market.bids_on(backup.dseq).iter().any(|bid| {
                bid.id
                    .as_ref()
                    .is_some_and(|id| id.provider == provider_c.to_string())
            })
        });
        if bid_of_c {
            market.add_provider(&provider_c, &[("capabilities/aura/xs3", "true")]);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(
        lease_providers(&world),
        [Some(provider("provider-a")), Some(provider("provider-b"))],
        "{made}"
    );
}

#[scenario]
async fn another_deployment_of_the_hosting_account_at_x_s_dseq_makes_the_batch_again_after_a_higher_block()
 {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    let (market, xs3) = (world.market.clone(), world.xs3.clone());
    let (created, taken) = (Rc::new(Cell::new(0u64)), Rc::new(Cell::new(0u64)));
    let (first, seen) = (created.clone(), taken.clone());
    // Another deployment of the hosting account takes x's sequence of the block after the one
    // that made the bucket, the latest block when `mb` reads the height (the wait for the
    // create's block commits one): the case of two `mb` of one organization that read the same
    // height.
    world.node.on_end_block(move |height, _bank| {
        if xs3.bucket(1).is_none() {
            return;
        }
        if first.get() == 0 {
            first.set(height);
        }
        if height == first.get() + 1 {
            seen.set(height);
            market.add_foreign_deployment(&owner, height << 8, height);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert!(taken.get() > 0);
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        batch_simulations(&world),
        2,
        "the batch is simulated twice: refused once, then clean"
    );
    assert_eq!(made["unfinished"], json!(null), "{made}");
    let ours: Vec<_> = world
        .market
        .deployments()
        .into_iter()
        .filter(|held| !held.hash.is_empty())
        .collect();
    assert_eq!(ours.len(), 2);
    assert!(
        ours.iter().all(|held| held.dseq >> 8 > taken.get()),
        "the deployments are of a later height than the one that collided"
    );
    assert_eq!(
        made["replica_transactions"].as_array().unwrap().len(),
        5,
        "only the batch that was simulated clean was signed, the two leases, the declarations and \
         the primary"
    );
}

#[scenario]
async fn a_second_collision_of_the_dseq_ends_as_replica_steps_interrupted_with_nothing_signed() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    let (market, xs3) = (world.market.clone(), world.xs3.clone());
    // Another deployment of the hosting account takes the sequence of every block the batch could
    // read.
    world.node.on_end_block(move |height, _bank| {
        if xs3.bucket(1).is_some() && market.deployments().iter().all(|held| held.hash.is_empty()) {
            market.add_foreign_deployment(&owner, height << 8, height);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("Deployment exists"),
        "{made}"
    );
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    assert_eq!(
        batch_simulations(&world),
        2,
        "the batch is simulated twice, and the second refusal ends the steps"
    );
    assert!(
        world
            .market
            .deployments()
            .iter()
            .all(|held| held.hash.is_empty()),
        "only the other deployments are on the chain"
    );
}

/// How many simulations ran a batch of deployments.
fn batch_simulations(world: &ExampleWorld) -> usize {
    use prost::Name;

    let creation = aura_chain_sdk::aura::deployment::v1beta4::MsgCreateDeployment::type_url();
    world
        .node
        .simulated_tx_bytes()
        .iter()
        .filter(|bytes| {
            bytes
                .windows(creation.len())
                .any(|window| window == creation.as_bytes())
        })
        .count()
}

#[scenario]
async fn a_collision_waits_for_a_block_above_the_one_that_collided() {
    // The blocks come slowly: one for every third pause of a caller that waits. A pause of one
    // poll between the reads of the height would read the same block and collide again.
    let world = ExampleWorld::without_buckets();
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    let (market, xs3) = (world.market.clone(), world.xs3.clone());
    let (pauses, collided) = (Rc::new(Cell::new(0u64)), Rc::new(Cell::new(0u64)));
    let (counted, taken) = (pauses.clone(), xs3.clone());
    world.node.commit_blocks_while(move |_height| {
        if taken.bucket(1).is_none() {
            return false;
        }
        counted.set(counted.get() + 1);

        counted.get() % 3 == 0
    });
    let seen = collided.clone();
    world.node.on_end_block(move |height, _bank| {
        if xs3.bucket(1).is_some() && seen.get() == 0 {
            seen.set(height);
            market.add_foreign_deployment(&owner, height << 8, height);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert!(collided.get() > 0);
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(batch_simulations(&world), 2, "{made}");
    assert!(
        world
            .market
            .deployments()
            .iter()
            .filter(|held| !held.hash.is_empty())
            .all(|held| held.dseq >> 8 > collided.get()),
        "the deployments are of a block above the one that collided"
    );
}

#[scenario]
async fn a_block_that_does_not_come_ends_the_wait_after_the_block_wait_as_interrupted() {
    // No block comes after the one that made the bucket: the height never rises, so the wait
    // ends at the block wait of the step (60 s), and the same batch is not simulated again: it is
    // certain to collide.
    let world = ExampleWorld::without_buckets();
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    let (market, xs3) = (world.market.clone(), world.xs3.clone());
    let (clock, placed) = (world.clock.clone(), Rc::new(Cell::new(None)));
    let when = placed.clone();
    world.node.on_end_block(move |height, _bank| {
        if xs3.bucket(1).is_some() && when.get().is_none() {
            when.set(Some((height, clock.monotonic())));
            market.add_foreign_deployment(&owner, height << 8, height);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    let (height, at) = placed.get().expect("the foreign deployment was placed");
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(
        made["failure"]["code"],
        json!("replica_block_missing"),
        "{made}"
    );
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "no block above height {height} within the block wait of 60 s"
        )),
        "{message}"
    );
    assert_eq!(
        batch_simulations(&world),
        1,
        "the batch is not simulated again: {made}"
    );
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
    let waited = world.clock.monotonic() - at;
    assert!(
        waited >= std::time::Duration::from_secs(60)
            && waited <= std::time::Duration::from_secs(60 + 2),
        "the wait for a block above lasted the block wait, and not past it by more than two polls: {waited:?}"
    );
}

#[scenario]
async fn a_status_that_fails_during_the_wait_for_a_higher_block_ends_the_steps_with_that_failure() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    let (market, xs3, node) = (world.market.clone(), world.xs3.clone(), world.node.clone());
    let created = Rc::new(Cell::new(0u64));
    let first = created.clone();
    // Another deployment takes x's sequence of the block after the create's; the block after
    // that one, which the wait's first pause commits, breaks the node's status.
    world.node.on_end_block(move |height, _bank| {
        if xs3.bucket(1).is_none() {
            return;
        }
        if first.get() == 0 {
            first.set(height);
        }
        if height == first.get() + 1 {
            market.add_foreign_deployment(&owner, height << 8, height);
        }
        if height == first.get() + 2 {
            node.set_status_failing(true);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("the node cannot tell its status"),
        "{made}"
    );
    assert_eq!(batch_simulations(&world), 1, "{made}");
    assert_eq!(made["replicas"], json!([]));
    assert_eq!(made["replica_transactions"], json!([]));
}

#[scenario]
async fn a_refusal_of_the_batch_that_is_no_collision_is_not_tried_again() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    // The deposit the market asks rises after the plan: the simulation of the batch is refused.
    let (market, xs3) = (world.market.clone(), world.xs3.clone());
    world.node.on_end_block(move |_height, _bank| {
        if xs3.bucket(1).is_some() {
            market.set_min_deposit(u128::MAX);
        }
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("Deposit too low"),
        "{made}"
    );
    assert_eq!(
        batch_simulations(&world),
        1,
        "refused once, not tried again"
    );
    assert_eq!(made["replicas"], json!([]));
}

// Step 13b: the declaration of the replicas, the wait for their votes, the primary.

/// The lease of the replica made at the deployment `dseq` of the hosting account of `acme`, at
/// the provider `label`, as the chain writes it in a bucket.
fn lease_at(dseq: u64, label: &str) -> LeaseId {
    LeaseId {
        owner: x_ports::chain::identity::hosting_account(1).to_string(),
        dseq,
        gseq: 1,
        oseq: 1,
        provider: provider(label),
        bseq: 0,
    }
}

/// The replicas of the bucket `address` as the router reads them from the chain.
async fn replicas_on_chain(world: &ExampleWorld, address: &str) -> Vec<Value> {
    flow_on(world)
        .call(bucket_call("replicas", address))
        .await
        .unwrap()["replicas"]
        .as_array()
        .unwrap()
        .clone()
}

/// The transactions the node was asked to simulate that carry the message type `name`, each as
/// the set of the types among `of` that it carries.
fn simulations_with(world: &ExampleWorld, name: &str, of: &[String]) -> Vec<Vec<String>> {
    let carries = |bytes: &[u8], type_url: &str| {
        bytes
            .windows(type_url.len())
            .any(|window| window == type_url.as_bytes())
    };

    world
        .node
        .simulated_tx_bytes()
        .iter()
        .filter(|bytes| carries(bytes, name))
        .map(|bytes| {
            of.iter()
                .filter(|type_url| carries(bytes, type_url))
                .cloned()
                .collect()
        })
        .collect()
}

#[scenario]
async fn a_full_mb_declares_the_replicas_waits_for_their_votes_and_sets_the_primary() {
    let world = ExampleWorld::without_buckets();
    let before = hosting_holds(&world, "uact");

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    // Nothing is left to do: no `unfinished`, no failure.
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(made["failure"], json!(null), "{made}");
    let id: u64 = made["bucket"]["id"].as_str().unwrap().parse().unwrap();
    let deployments = world.market.deployments();
    // The chain shows every replica voting, in the mode sync, at the lease that was taken.
    let replicas = replicas_on_chain(&world, "logs.acme").await;
    let seen: Vec<_> = replicas
        .iter()
        .map(|replica| {
            (
                replica["lease"]["provider"].as_str().unwrap().to_owned(),
                replica["lease"]["dseq"].as_str().unwrap().to_owned(),
                replica["replica_state"].as_str().unwrap().to_owned(),
                replica["mode"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                provider("provider-a"),
                deployments[0].dseq.to_string(),
                "voting".to_owned(),
                "sync".to_owned()
            ),
            (
                provider("provider-c"),
                deployments[1].dseq.to_string(),
                "voting".to_owned(),
                "sync".to_owned()
            ),
        ],
        "{made}"
    );
    // The reserves moved from the hosting account: the price of each lease, 9 and 7 `uact` a
    // block, times the 432000 blocks of the grace (XS-15), besides the two deposits.
    assert_eq!(
        before - hosting_holds(&world, "uact"),
        2 * MIN_DEPOSIT + (9 + 7) * 432_000
    );
    assert_eq!(replicas[0]["reserve"]["amount"], json!("3888000"));
    assert_eq!(replicas[1]["reserve"]["amount"], json!("3024000"));
    // The primary is the lease of the primary's replica.
    assert_eq!(
        world.xs3.bucket(id).unwrap().primary,
        Some(lease_at(deployments[0].dseq, "provider-a"))
    );
    // The answer shows what was done: every replica voting, the primary set.
    assert_eq!(made["replicas"][0]["replica_state"], json!("voting"));
    assert_eq!(made["replicas"][1]["replica_state"], json!("voting"));
    assert_eq!(made["replicas"][0]["primary"], json!(true));
    assert_eq!(made["replicas"][1]["primary"], json!(false));
    let sent = world
        .network
        .calls()
        .iter()
        .filter(|call| call.changing)
        .count();
    assert_eq!(
        sent, 6,
        "the bucket, the deployments, two leases, the declarations and the primary"
    );
    assert_eq!(made["replica_transactions"].as_array().unwrap().len(), 5);
}

#[scenario]
async fn a_provider_that_never_confirms_leaves_replicas_not_voting_after_the_vote_wait() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    world
        .xs3
        .script_confirmation(&substitute_public_key("provider-c").address(), None);
    let limits = x_ports::chain::ChainLimits {
        vote_wait: std::time::Duration::from_secs(7),
        ..Default::default()
    };
    let started = world.clock.monotonic();
    // A named backup ends the wait for the bids with its bid, so the wait is the votes'.
    let backup = format!("{}:sync", provider("provider-c"));

    let made = flow_limited(&world, limits)
        .call(command(
            json!({"max_price": "10uact", "backup": [backup]}),
            "alice",
        ))
        .await
        .unwrap();

    // It waited the limit the host set, not a constant of the router.
    let waited = world.clock.monotonic() - started;
    assert!(
        waited >= std::time::Duration::from_secs(7) && waited < std::time::Duration::from_secs(30),
        "{waited:?}"
    );
    assert_eq!(made["unfinished"]["code"], json!("replicas_not_voting"));
    assert_eq!(
        made["unfinished"]["completed_by"],
        json!("repeating_the_command")
    );
    // It names the replica still learning, and the one that voted.
    assert_eq!(made["replicas"][0]["replica_state"], json!("voting"));
    assert_eq!(made["replicas"][1]["replica_state"], json!("learning"));
    assert_eq!(
        made["replicas"][1]["provider"],
        json!(provider("provider-c"))
    );
    assert_eq!(made["failure"], json!(null), "{made}");
    // The primary is set right after the declarations, so a replica that does not vote does not
    // keep it from being the primary.
    let id: u64 = made["bucket"]["id"].as_str().unwrap().parse().unwrap();
    let deployments = world.market.deployments();
    assert_eq!(
        world.xs3.bucket(id).unwrap().primary,
        Some(lease_at(deployments[0].dseq, "provider-a"))
    );
    assert_eq!(made["replicas"][0]["primary"], json!(true));
    assert_eq!(made["replicas"][1]["primary"], json!(false));
    let replicas = replicas_on_chain(&world, "logs.acme").await;
    assert_eq!(replicas[1]["replica_state"], json!("learning"));
    // The wait polled the replicas once a second for the 7 s of the limit, first at once: 8
    // reads, not the 5 of half the limit, whatever else the command spent its time on.
    let reads = world
        .network
        .calls()
        .iter()
        .filter(|call| {
            let body = String::from_utf8_lossy(&call.body);
            body.contains("aura.xs3.v1.Query/Replicas")
        })
        .count();
    assert_eq!(
        reads,
        8 + 1,
        "the polls of the wait, and the read just above"
    );
}

/// The gas bounds of the steps for the two replicas of a default request, as the plan assumes them.
/// `hosted` is the path of the `MsgHostingExec` of the create and the replicas, `updated` the
/// path of the update.
fn bounds_of_two(hosted: Path, updated: Path) -> [u64; 5] {
    [
        Step::CreateDeployments.expected_gas(hosted, 2, 20),
        Step::CreateLease.expected_gas(hosted, 2, 20),
        Step::CreateLease.expected_gas(hosted, 2, 20),
        Step::DeclareReplicas.expected_gas(hosted, 2, 20),
        Step::UpdateBucket.expected_gas(updated, 2, 20),
    ]
}

#[scenario]
async fn the_declarations_and_the_update_are_checked_against_the_measured_gas() {
    let [deployments, lease_a, lease_b, declare, update] =
        bounds_of_two(Path::Direct, Path::Direct);
    // The measured constants by the direct path: 80 000 + 108 000 for each of the two replicas, and
    // 123 000 + 1 125 for each of them.
    assert_eq!(
        (declare, update),
        (80_000 + 2 * 108_000, 123_000 + 2 * 1_125)
    );

    // Exactly the bound passes, for both.
    let world = ExampleWorld::without_buckets();
    world.node.script_simulated_gas(vec![
        100_000,
        deployments,
        lease_a,
        lease_b,
        declare,
        update,
    ]);
    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");

    // One above the bound of the declarations is refused: no replica is declared, and the
    // answer says which step it was.
    let world = ExampleWorld::without_buckets();
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a, lease_b, declare + 1]);
    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(made["failure"]["code"], json!("replicas_gas_over_expected"));
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .starts_with("declaring the replicas"),
        "{made}"
    );
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    assert_eq!(replicas_on_chain(&world, "logs.acme").await.len(), 0);
    // The chain refused the declarations, so it is known that no replica was declared: a replica's
    // state is not "unknown".
    for replica in made["replicas"].as_array().unwrap() {
        assert_eq!(replica["replica_state"], json!(null), "{made}");
    }

    // One above the bound of the update is refused: the replicas are declared, and the primary is
    // not set.
    let world = ExampleWorld::without_buckets();
    world.node.script_simulated_gas(vec![
        100_000,
        deployments,
        lease_a,
        lease_b,
        declare,
        update + 1,
    ]);
    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(made["failure"]["code"], json!("replicas_gas_over_expected"));
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .starts_with("setting the primary of the bucket"),
        "{made}"
    );
    assert_eq!(made["replicas"][0]["replica_state"], json!("learning"));
    assert_eq!(made["replicas"][0]["primary"], json!(false));
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(LeaseId::default())
    );
}

#[scenario]
async fn the_update_is_a_plain_transaction_of_the_acting_key_and_the_declarations_go_through_the_hosting_account()
 {
    use aura_chain_sdk::aura::identity::v1::MsgHostingExec;
    use aura_chain_sdk::aura::xs3::v1::{MsgDeclareReplica, MsgUpdateBucket};
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    let (hosting, declare, update) = (
        MsgHostingExec::type_url(),
        MsgDeclareReplica::type_url(),
        MsgUpdateBucket::type_url(),
    );
    let of = [hosting.clone(), declare.clone(), update.clone()];
    // One transaction declares both replicas, inside `MsgHostingExec`.
    assert_eq!(
        simulations_with(&world, &declare, &of),
        [[hosting.clone(), declare.clone()]]
    );
    // The update is a transaction of its own that carries no `MsgHostingExec`.
    assert_eq!(simulations_with(&world, &update, &of), [[update.clone()]]);
    // It is signed by the acting key's identity, its bucket's manager: the chain took it.
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary.unwrap().provider,
        provider("provider-a")
    );
}

#[scenario]
async fn the_primary_is_set_right_after_the_declarations_before_any_replica_votes() {
    let world = ExampleWorld::without_buckets();
    // The servers of the providers confirm 6 blocks after the declaring one, long after the
    // update with the primary can be in a block.
    for provider in ["provider-a", "provider-c"] {
        world
            .xs3
            .script_confirmation(&substitute_public_key(provider).address(), Some(6));
    }

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(made["unfinished"], json!(null), "{made}");
    let transactions = made["replica_transactions"].as_array().unwrap();
    assert_eq!(transactions.len(), 5);
    let height = |transaction: &Value| transaction["height"].as_u64().unwrap();
    let (declared, updated) = (height(&transactions[3]), height(&transactions[4]));
    assert!(declared < updated, "the update follows the declarations");
    let voted = replicas_on_chain(&world, "logs.acme").await;
    for replica in &voted {
        let since: u64 = replica["voting_since"].as_str().unwrap().parse().unwrap();
        assert!(
            updated < since,
            "the primary is set in block {updated}, before the replica votes in {since}"
        );
        assert_eq!(since, declared + 6, "6 blocks above the declaring one");
    }
}

#[scenario]
async fn a_group_is_named_after_the_place_of_its_replica_in_the_order_of_the_request() {
    let world = ExampleWorld::without_buckets();
    // Three replicas take more ACT than the world's hosting account holds.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 10_000_000),
                ("uact".to_owned(), 100_000_000),
            ],
        ),
    );
    let backups =
        [provider("provider-c"), provider("provider-b")].map(|provider| format!("{provider}:sync"));

    let made = make(
        &world,
        json!({"max_price": "10uact", "backup": backups}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    let names: Vec<_> = world
        .market
        .deployments()
        .iter()
        .map(|held| held.group.name.clone())
        .collect();
    assert_eq!(names, ["primary", "backup-1", "backup-2"]);
    // The deployment of each place is the lease at the provider that was named for it, in the
    // order of the request: the primary of the service, then `provider-c`, then `provider-b`.
    assert_eq!(
        lease_providers(&world),
        [
            Some(provider("provider-a")),
            Some(provider("provider-c")),
            Some(provider("provider-b")),
        ]
    );
}

/// `MsgUpdateBucket` and `MsgExec`, as type URLs.
fn update_and_exec() -> (String, String) {
    use prost::Name;

    (
        aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        aura_chain_sdk::cosmos::authz::v1beta1::MsgExec::type_url(),
    )
}

#[scenario]
async fn the_active_key_of_the_buckets_identity_sends_the_update_itself() {
    let world = ExampleWorld::new();
    let (bob, by_bob) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );

    // `acme`'s own key makes a bucket of `acme`, and `bob`'s a bucket of `acme/bob`: each is the
    // active key of the identity the bucket belongs to.
    let by_alice = plan(&world, json!({}), "alice").await.unwrap();
    let by_bob = plan(&world, by_bob, "bob").await.unwrap();

    assert_eq!(
        by_alice["bucket_update"],
        json!({"signer": provider("alice"), "via": "direct"})
    );
    assert_eq!(
        by_bob["bucket_update"],
        json!({"signer": bob.to_string(), "via": "direct"})
    );
    assert!(
        by_alice["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step
                .as_str()
                .unwrap()
                .contains("its signer is the active key aura1")),
        "the steps say who signs it: {by_alice}"
    );
}

#[scenario]
async fn a_key_with_the_grant_of_the_buckets_identity_sends_the_update_in_its_msg_exec() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    let (update, exec) = update_and_exec();
    // The key of `acme/bob`, the manager of its bucket, lets `alice` set the bucket's settings.
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &update,
        None,
    );
    let changes = json!({
        "bucket": "xs3://bobs.acme",
        "identity": "acme/bob",
        "primary": provider("provider-b"),
    });

    let planned = plan(&world, changes.clone(), "alice").await.unwrap();
    // The node's simulation counts a `MsgExec` as two messages of its own gas model; the scenario
    // gives each simulation the gas of the plan's bounds, the update's through `MsgExec` included
    // (its measured pair counts the grant's cost).
    let [deployments, lease_a, lease_b, declare, update_gas] =
        bounds_of_two(Path::Direct, Path::Exec);
    world.node.script_simulated_gas(vec![
        100_000,
        deployments,
        lease_a,
        lease_b,
        declare,
        update_gas,
    ]);
    let made = make(&world, changes, "alice").await.unwrap();

    assert_eq!(
        planned["bucket_update"],
        json!({"signer": bob.to_string(), "via": "grant"})
    );
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(made["replicas"][0]["primary"], json!(true));
    // The chain took it: the bucket's manager is `bob`, and the primary is set. The update is
    // `alice`'s `MsgExec` of `bob`'s `MsgUpdateBucket`, and it needs no `MsgHostingExec`.
    assert!(world.xs3.bucket(5).unwrap().primary.unwrap().dseq > 0);
    assert_eq!(
        simulations_with(&world, &update, &[update.clone(), exec.clone()]),
        [[update, exec]]
    );
}

#[scenario]
async fn a_key_that_may_not_send_the_update_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    let (update, _) = update_and_exec();
    let by_bobs_identity = json!({
        "bucket": "xs3://bobs.acme",
        "identity": "acme/bob",
        "primary": provider("provider-b"),
    });
    let refuse = |planned: korea_core::neutral::CallError, why: &str| {
        assert_eq!(
            planned.code, "bucket_update_not_allowed",
            "{why}: {planned:?}"
        );
        planned
    };

    // The review's probe: `alice`, the organization's key, makes a bucket of `acme/xyz`, whose
    // active key nobody here holds, and no grant says she may.
    let xyz = json!({
        "bucket": "xs3://xyzs.acme",
        "identity": "acme/xyz",
        "primary": provider("provider-b"),
    });
    let refused = refuse(
        plan(&world, xyz.clone(), "alice").await.unwrap_err(),
        "plan",
    );
    assert!(
        refused.message.contains(&provider("xyz-active")) && refused.message.contains(&update),
        "it says whose key and which grant: {refused:?}"
    );
    refuse(make(&world, xyz, "alice").await.unwrap_err(), "command");
    nothing_was_sent(&world);

    // The wrong grant: the manager's grant of another type.
    world
        .node
        .set_grant(&bob, &alice, "/cosmos.bank.v1beta1.MsgSend", None);
    refuse(
        plan(&world, by_bobs_identity.clone(), "alice")
            .await
            .unwrap_err(),
        "another type",
    );
    // A grant to `alice` of the update from a key that is not the manager is no grant.
    world.node.set_grant(
        &substitute_public_key("globex-active").address(),
        &alice,
        &update,
        None,
    );
    refuse(
        plan(&world, by_bobs_identity.clone(), "alice")
            .await
            .unwrap_err(),
        "another granter",
    );
    // A grant that lapses by the time of the last block: the node drops it only after that time
    // (its queue excludes it), and the plan, which sends in a later block, takes it as lapsed.
    let now = world.node.block_time();
    world.node.set_grant(
        &bob,
        &alice,
        &update,
        Some(UnixTime {
            seconds: now.seconds + 3600,
            nanoseconds: 0,
        }),
    );
    plan(&world, by_bobs_identity.clone(), "alice")
        .await
        .unwrap();
    world.node.commit_block_at(UnixTime {
        seconds: now.seconds + 3600,
        nanoseconds: 0,
    });
    refuse(
        plan(&world, by_bobs_identity, "alice").await.unwrap_err(),
        "expired",
    );
    // A delegated key whose scope does not list the update.
    refuse(
        plan(&world, json!({}), ExampleWorld::DELEGATED_KEY)
            .await
            .unwrap_err(),
        "a scope without the update",
    );
    nothing_was_sent(&world);
}

/// A world with a delegated key `pulumi` for `acme`, whose scope is `MsgHostingExec` and, when
/// `scope_has_update`, `MsgUpdateBucket`: the X-29 path of XS-41 (Pulumi, CI). The active key
/// `alice` grants it `MsgHostingExec` (for what `mb` runs) and the allowance of fees, and
/// `MsgUpdateBucket` when `update_grant`.
fn world_of_pulumi(scope_has_update: bool, update_grant: bool) -> ExampleWorld {
    world_of_pulumi_scoped(scope_has_update, update_grant, &[])
}

/// [`world_of_pulumi`] whose key's `MsgHostingExec` scope lists `more` inner types too, which the
/// grant of the active key does not.
fn world_of_pulumi_scoped(
    scope_has_update: bool,
    update_grant: bool,
    more: &[String],
) -> ExampleWorld {
    world_of_pulumi_for(&update_and_exec().0, scope_has_update, update_grant, more)
}

/// [`world_of_pulumi_scoped`] for the message of the manager `message`, the one the scope lists
/// when `scope_has_update` and the one `alice` grants when `update_grant`.
fn world_of_pulumi_for(
    message: &str,
    scope_has_update: bool,
    update_grant: bool,
    more: &[String],
) -> ExampleWorld {
    use x_core::Delegation;
    use x_ports_substitute::signer::SubstituteSigner;

    let mut world = ExampleWorld::without_buckets();
    let granted: Vec<String> = inner_types()
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each.as_str().unwrap().to_owned())
        .collect();
    let inner: Vec<String> = granted
        .iter()
        .cloned()
        .chain(more.iter().cloned())
        .collect();
    let mut messages = vec!["/aura.identity.v1.MsgHostingExec".to_owned()];
    if scope_has_update {
        messages.push(message.to_owned());
    }
    world.signer = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        "pulumi",
        Delegation {
            identity: "acme".to_owned(),
            messages,
            hosting_exec_messages: inner.clone(),
        },
    ));
    let alice = substitute_public_key("alice").address();
    let pulumi = substitute_public_key("pulumi").address();
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &granted, None);
    if update_grant {
        world.node.set_grant(&alice, &pulumi, message, None);
    }
    world.node.set_allowance(
        &alice,
        &pulumi,
        &[],
        None,
        &[x_ports::chain::grants::exec_type_url()],
    );

    world
}

#[scenario]
async fn a_delegated_key_with_the_hosting_and_the_update_grants_makes_the_bucket_and_sets_the_primary()
 {
    let changes = json!({"max_price": "10uact"});
    let [deployments, lease_a, lease_b, declare, update] = bounds_of_two(Path::Exec, Path::Exec);
    let bounds = [100_000, deployments, lease_a, lease_b, declare, update];

    // The plan: the update is sent under the grant, and every hosted step and the update ask the
    // exec bound (the port wraps a delegated key's transaction in a `MsgExec`).
    let world = world_of_pulumi(true, true);
    let planned = plan(&world, changes.clone(), "pulumi").await.unwrap();
    assert_eq!(planned["hosting"]["grant"], json!("present"));
    assert_eq!(planned["bucket_update"]["via"], json!("grant"));
    assert_eq!(
        planned["bucket_update"]["signer"],
        json!(substitute_public_key("alice").address().to_string())
    );
    assert_eq!(
        without_the_create(plan_gas(&planned)),
        asked_by_paths(Path::Exec, Path::Exec)
    );

    // The command completes when each simulation uses exactly the exec bound of its step, and both
    // replicas vote.
    let world = world_of_pulumi(true, true);
    world.node.script_simulated_gas(bounds.to_vec());
    let made = make(&world, changes.clone(), "pulumi").await.unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(made["replicas"].as_array().unwrap().len(), 2, "{made}");
    for replica in made["replicas"].as_array().unwrap() {
        assert_eq!(replica["replica_state"], json!("voting"), "{made}");
    }
    assert_eq!(made["replicas"][0]["primary"], json!(true), "{made}");
    assert!(world.xs3.bucket(1).unwrap().primary.unwrap().dseq > 0);

    // One above the exec bound of any step is refused, so none of the bounds is looser.
    for (step, what) in [
        (1, "creating the deployments"),
        (2, "a lease"),
        (3, "a lease"),
        (4, "declaring the replicas"),
        (5, "setting the primary of the bucket"),
    ] {
        let world = world_of_pulumi(true, true);
        let mut gas = bounds[..=step].to_vec();
        gas[step] += 1;
        world.node.script_simulated_gas(gas);
        let made = make(&world, changes.clone(), "pulumi").await.unwrap();
        assert_eq!(
            made["failure"]["code"],
            json!("replicas_gas_over_expected"),
            "{what}: {made}"
        );
    }
}

#[scenario]
async fn a_delegated_key_that_may_not_send_the_update_is_refused_with_the_hint_of_its_cause() {
    let manager = provider("alice");
    let pulumi = provider("pulumi");
    let url = update_and_exec().0;
    let bobs = |world: &ExampleWorld| {
        let bob = substitute_public_key("bob").address();
        world.aura.add_owned_identity("acme/bob", "acme", &bob);

        json!({
            "bucket": "xs3://bobs.acme",
            "identity": "acme/bob",
            "primary": provider("provider-b"),
        })
    };

    // It acts for `acme`, whose active key is `alice`; the bucket's identity is `acme/bob`.
    let world = world_of_pulumi(true, true);
    let changes = bobs(&world);
    let bob = provider("bob");
    for refused in [
        plan(&world, changes.clone(), "pulumi").await.unwrap_err(),
        make(&world, changes, "pulumi").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_update_not_allowed", "{refused:?}");
        for part in [
            format!("is a delegated key that acts for {manager}, not for {bob}"),
            format!("act with {bob}, or with a delegated key that acts for it"),
            "nothing was signed".to_owned(),
        ] {
            assert!(refused.message.contains(&part), "{part}: {refused:?}");
        }
        assert!(!refused.message.contains("have "), "{refused:?}");
    }
    nothing_was_sent(&world);

    // Its scope does not list the update.
    let world = world_of_pulumi(false, true);
    for refused in [
        plan(&world, json!({}), "pulumi").await.unwrap_err(),
        make(&world, json!({}), "pulumi").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_update_not_allowed", "{refused:?}");
        for part in [
            format!("is a delegated key whose scope does not list {url}"),
            format!(
                "the scope of a delegated key is fixed when the key is made, so make a new \
                 delegated key whose scope lists {url}"
            ),
            "nothing was signed".to_owned(),
        ] {
            assert!(refused.message.contains(&part), "{part}: {refused:?}");
        }
        assert!(!refused.message.contains("have "), "{refused:?}");
        assert!(!refused.message.contains("act with"), "{refused:?}");
    }
    nothing_was_sent(&world);

    // It holds no grant of the update from the active key.
    let world = world_of_pulumi(true, false);
    for refused in [
        plan(&world, json!({}), "pulumi").await.unwrap_err(),
        make(&world, json!({}), "pulumi").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_update_not_allowed", "{refused:?}");
        for part in [
            format!(
                "is a delegated key that holds no unexpired authz grant of {url} from {manager}"
            ),
            format!("have {manager} grant {pulumi} {url} with an authz grant"),
            "nothing was signed".to_owned(),
        ] {
            assert!(refused.message.contains(&part), "{part}: {refused:?}");
        }
        assert!(!refused.message.contains("new delegated"), "{refused:?}");
        assert!(!refused.message.contains("act with"), "{refused:?}");
    }
    nothing_was_sent(&world);
}

#[scenario]
async fn an_owner_bucket_whose_replicas_are_made_waits_for_its_first_epoch_key() {
    let world = ExampleWorld::without_buckets();

    let made = make(
        &world,
        json!({"max_price": "10uact", "custody": "owner"}),
        "alice",
    )
    .await
    .unwrap();

    // The bucket, its replicas and its primary are made; the bucket has no first epoch key from
    // the vault yet and refuses writes (XS-56), and nothing but the step of the first rotation,
    // not built yet, completes that, so repeating the command does not.
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"]["code"], json!("bucket_key_missing"));
    assert_eq!(made["unfinished"]["completed_by"], json!("nothing"));
    let description = made["unfinished"]["description"].as_str().unwrap();
    assert!(
        description.contains("first epoch key") && description.contains("XS-56"),
        "{description}"
    );
    assert_eq!(made["replicas"][0]["replica_state"], json!("voting"));
    assert_eq!(made["replicas"][0]["primary"], json!(true));
    // The plan keeps the rotation as the step that is not built yet.
    let planned = plan(
        &ExampleWorld::without_buckets(),
        json!({"custody": "owner"}),
        "alice",
    )
    .await
    .unwrap();
    assert!(
        planned["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step
                .as_str()
                .unwrap()
                .starts_with("NOT YET, a later step: finish with the first rotation")),
        "{planned}"
    );
}

#[scenario]
async fn a_platform_bucket_whose_replicas_are_made_is_whole() {
    let world = ExampleWorld::without_buckets();

    let made = make(
        &world,
        json!({"max_price": "10uact", "custody": "platform"}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["unfinished"], json!(null), "{made}");
}

#[scenario]
async fn what_is_unfinished_before_the_key_comes_before_the_missing_key_of_an_owner_bucket() {
    let owner = |extra: Value| {
        let mut changes = json!({"max_price": "10uact", "custody": "owner"});
        for (field, value) in extra.as_object().unwrap() {
            changes[field] = value.clone();
        }
        changes
    };

    // A replica that does not vote.
    let world = ExampleWorld::without_buckets();
    world
        .xs3
        .script_confirmation(&substitute_public_key("provider-c").address(), None);
    let made = make(&world, owner(json!({})), "alice").await.unwrap();
    assert_eq!(made["unfinished"]["code"], json!("replicas_not_voting"));

    // A provider that does not bid.
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    let made = make(&world, owner(json!({})), "alice").await.unwrap();
    assert_eq!(made["unfinished"]["code"], json!("replica_bid_missing"));

    // A step that fails.
    let world = ExampleWorld::without_buckets();
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a, lease_b, declare + 1]);
    let made = make(&world, owner(json!({})), "alice").await.unwrap();
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
}

#[scenario]
async fn declarations_with_an_unknown_outcome_leave_the_replicas_unknown_not_undeclared() {
    let world = ExampleWorld::without_buckets();
    let market = world.market.clone();
    // From the block that took the second lease, the next transaction, the declarations, is
    // hidden from every look for it.
    hide_transactions_when(&world, move || {
        market
            .deployments()
            .iter()
            .filter(|held| {
                market.bids_on(held.dseq).iter().any(|bid| {
                    bid.state == aura_chain_sdk::aura::market::v1beta5::bid::State::Active as i32
                })
            })
            .count()
            == 2
    });

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("tx_not_included"), "{made}");
    assert!(names_a_transaction_hash(
        made["failure"]["message"].as_str().unwrap()
    ));
    // The declarations may be on the chain: neither `learning` nor `null`.
    assert_eq!(made["replicas"][0]["replica_state"], json!("unknown"));
    assert_eq!(made["replicas"][1]["replica_state"], json!("unknown"));
    assert_eq!(made["replicas"][0]["primary"], json!(false));
}

#[scenario]
async fn an_update_with_an_unknown_outcome_leaves_the_replicas_unknown_too() {
    let world = ExampleWorld::without_buckets();
    let seen = world.node.clone();
    let module = x_core::Address::parse(x_ports_substitute::xs3::MODULE_ACCOUNT).unwrap();
    // From the block that took the declarations, the next transaction, the update, is hidden.
    hide_transactions_when(&world, move || seen.account(&module).is_some());

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("tx_not_included"), "{made}");
    assert_eq!(made["replicas"][0]["replica_state"], json!("unknown"));
    assert_eq!(made["replicas"][1]["replica_state"], json!("unknown"));
    assert_eq!(made["replicas"][0]["primary"], json!(false));
}

#[scenario]
async fn the_update_keeps_every_setting_the_chain_holds_when_it_is_sent() {
    use aura_chain_sdk::aura::xs3::v1::{ExpiryRule, Retention};

    let world = ExampleWorld::without_buckets();
    let (xs3, node) = (world.xs3.clone(), world.node.clone());
    let module = x_core::Address::parse(x_ports_substitute::xs3::MODULE_ACCOUNT).unwrap();
    // A manager changes the settings between the create and the update: right after the block
    // that took the declarations.
    let scripted = Cell::new(false);
    world.node.on_end_block(move |_height, _bank| {
        // Once: the update's own block must not put the settings back.
        if node.account(&module).is_some() && !scripted.replace(true) {
            xs3.script_settings(1, |bucket| {
                bucket.retention = Some(Retention {
                    noncurrent_versions: 3,
                    noncurrent_days: 30,
                });
                bucket.append_only_prefixes = vec!["logs/".to_owned()];
                bucket.expiry = vec![ExpiryRule {
                    prefix: "tmp/".to_owned(),
                    days: 9,
                }];
                bucket.notification_prefixes = vec!["events/".to_owned()];
            });
        }
    });

    let made = make(
        &world,
        json!({"max_price": "10uact", "min_copies": 2}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    let held = world.xs3.bucket(1).unwrap();
    assert_eq!(
        held.retention,
        Some(Retention {
            noncurrent_versions: 3,
            noncurrent_days: 30,
        })
    );
    assert_eq!(held.append_only_prefixes, ["logs/"]);
    assert_eq!(
        held.expiry,
        [ExpiryRule {
            prefix: "tmp/".to_owned(),
            days: 9,
        }]
    );
    assert_eq!(held.notification_prefixes, ["events/"]);
    assert_eq!(held.min_copies, 2);
    assert!(held.primary.unwrap().dseq > 0, "and the primary is set");
}

// Step 13b, gas by path: the bound of each transaction follows how it reaches the chain.

/// The gas a plan asks for a transaction whose bound is `bound`: the bound itself, the most the
/// command signs (decision G2), whatever the network's adjustment is.
fn asked(bound: u64) -> u64 {
    bound
}

/// The gas of the plan's transactions of `what` (the first one of each kind), by kind.
fn plan_gas(planned: &Value) -> Vec<(String, u64)> {
    let mut seen = Vec::new();
    for each in planned["transactions"].as_array().unwrap() {
        let what = each["what"].as_str().unwrap().to_owned();
        if !seen.iter().any(|(kind, _)| *kind == what) {
            seen.push((what, gas_of(each)));
        }
    }

    seen
}

/// The gas each step of a default request of two replicas asks, as the plan's bounds say, with the
/// create left out: the plan simulates it.
fn asked_by_paths(hosted: Path, updated: Path) -> Vec<(String, u64)> {
    [
        ("create_deployments", Step::CreateDeployments, hosted),
        ("close_deployment", Step::CloseDeployment, hosted),
        ("create_lease", Step::CreateLease, hosted),
        ("declare_replicas", Step::DeclareReplicas, hosted),
        ("update_bucket", Step::UpdateBucket, updated),
    ]
    .into_iter()
    .map(|(kind, step, path)| (kind.to_owned(), asked(step.expected_gas(path, 2, 20))))
    .collect()
}

fn without_the_create(mut gas: Vec<(String, u64)>) -> Vec<(String, u64)> {
    gas.retain(|(kind, _)| kind != "create" && kind != "swap");

    gas
}

#[scenario]
async fn the_plan_of_the_active_key_shows_the_direct_bound_of_every_step() {
    let world = ExampleWorld::new();

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        without_the_create(plan_gas(&planned)),
        asked_by_paths(Path::Direct, Path::Direct)
    );
    // The adopted numbers, by their words: two replicas, direct.
    let gas = plan_gas(&planned);
    assert_eq!(
        gas[1],
        (
            "create_deployments".to_owned(),
            asked(100_000 + 2 * 165_000)
        )
    );
    assert_eq!(
        gas[5],
        ("update_bucket".to_owned(), asked(123_000 + 2 * 1_125))
    );
}

#[scenario]
async fn the_plan_of_a_grantee_shows_the_exec_bound_of_the_hosted_steps_and_the_direct_one_of_its_own_update()
 {
    // `bob` holds the hosting grant of `acme` (his `MsgHostingExec` goes inside his `MsgExec`) and
    // is the active key of `acme/bob`, whose bucket he updates directly.
    let world = ExampleWorld::new();
    let (bob, request) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );

    let planned = plan(&world, request, "bob").await.unwrap();

    assert_eq!(planned["hosting"]["grant"], json!("present"));
    assert_eq!(planned["bucket_update"]["via"], json!("direct"));
    assert_eq!(
        without_the_create(plan_gas(&planned)),
        asked_by_paths(Path::Exec, Path::Direct)
    );
    // The adopted numbers, by their words: two replicas, the hosted steps through `MsgExec`.
    let gas = plan_gas(&planned);
    assert_eq!(
        gas[1],
        (
            "create_deployments".to_owned(),
            asked(206_000 + 2 * 190_000)
        )
    );
    assert_eq!(
        gas[5],
        ("update_bucket".to_owned(), asked(123_000 + 2 * 1_125))
    );
}

#[scenario]
async fn the_plan_of_the_active_key_with_the_update_grant_shows_the_direct_hosted_and_the_exec_update()
 {
    // `alice` signs the hosting transactions herself and sends the update of a bucket of
    // `acme/bob` inside her `MsgExec`, under the grant of `bob`'s key.
    let world = ExampleWorld::new();
    let (bob, request) = bob_of_acme(&world);
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &update_and_exec().0,
        None,
    );

    let planned = plan(&world, request, "alice").await.unwrap();

    assert_eq!(planned["bucket_update"]["via"], json!("grant"));
    assert_eq!(
        without_the_create(plan_gas(&planned)),
        asked_by_paths(Path::Direct, Path::Exec)
    );
    // The adopted numbers, by their words: the update through `MsgExec`.
    let gas = plan_gas(&planned);
    assert_eq!(
        gas[1],
        (
            "create_deployments".to_owned(),
            asked(100_000 + 2 * 165_000)
        )
    );
    assert_eq!(
        gas[5],
        ("update_bucket".to_owned(), asked(148_000 + 2 * 1_125))
    );
}

#[scenario]
async fn the_create_the_plan_assumes_follows_its_path_the_grantees_exec_and_the_swap_keys_direct() {
    // The plan of a grantee whose grant is not there yet assumes the create's gas (it cannot
    // simulate it): the exec bound. The active key's create after a swap is the direct one.
    let world = ExampleWorld::new();
    let (bob, request) = bob_of_acme(&world);
    let missing = plan(&world, request.clone(), "bob").await.unwrap();
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let present = plan(&world, request, "bob").await.unwrap();

    let create = |planned: &Value| gas_of(&planned["transactions"][0]);
    assert_eq!(create(&missing), asked(247_000));
    // The plan holds the bound, which the grant does not change: it is simulated for a refusal
    // only (G2).
    assert_eq!(create(&present), create(&missing));

    let world = ExampleWorld::new();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let swapped = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(gas_of(&swapped["transactions"][1]), asked(170_000));
}

#[scenario]
async fn a_simulation_above_the_bound_of_its_path_is_refused_and_one_below_it_passes() {
    // A deployments batch of the grantee that simulates between the direct and the exec bound
    // passes, since its path is exec; one above the exec bound is refused. The same simulation
    // refused for the active key, whose path is direct.
    let direct = Step::CreateDeployments.expected_gas(Path::Direct, 2, 20);
    let exec = Step::CreateDeployments.expected_gas(Path::Exec, 2, 20);
    assert!(direct + 1 < exec);
    let grantee = |world: &ExampleWorld| {
        let (bob, request) = bob_of_acme(world);
        world.node.set_grant(
            &substitute_public_key("alice").address(),
            &bob,
            &x_ports::chain::grants::hosting_exec_type_url(),
            None,
        );

        request
    };

    for (gas, by_bob, refused) in [
        (direct + 1, false, true),
        (direct + 1, true, false),
        (exec, true, false),
        (exec + 1, true, true),
    ] {
        let world = ExampleWorld::new();
        let (key, request) = if by_bob {
            ("bob", grantee(&world))
        } else {
            ("alice", json!({}))
        };
        // The create is simulated by the plan, then the deployments by the command.
        world.node.script_simulated_gas(vec![100_000, gas]);

        let made = make(&world, request, key).await.unwrap();

        assert_eq!(
            made["failure"]["code"] == json!("replicas_gas_over_expected"),
            refused,
            "{key} at {gas}: {made}"
        );
        if refused {
            let bound = if by_bob { exec } else { direct };
            let message = made["failure"]["message"].as_str().unwrap();
            assert!(
                message.contains(&format!("the {bound} the plan assumed")),
                "{message}"
            );
        }
    }
}

// Step 13c: an unfinished `mb` is completed by repeating the command with the same request
// (X-48, `repeating_the_command`), and a grant that outlasts the command is a condition of it.

/// The number of transactions the call flow broadcast so far.
fn broadcast(world: &ExampleWorld) -> usize {
    world
        .network
        .calls()
        .iter()
        .filter(|call| call.changing)
        .count()
}

/// What the transactions of an answer did, in order, as the types of their messages say: `swap`,
/// `create`, `deploy`, `lease`, `close`, `declare` and `update`.
fn sent(world: &ExampleWorld, made: &Value) -> Vec<&'static str> {
    use prost::Name;

    let kinds: [(&str, String); 7] = [
        (
            "swap",
            aura_chain_sdk::aura::bme::v1::MsgMintAct::type_url(),
        ),
        (
            "create",
            aura_chain_sdk::aura::xs3::v1::MsgCreateBucket::type_url(),
        ),
        (
            "deploy",
            aura_chain_sdk::aura::deployment::v1beta4::MsgCreateDeployment::type_url(),
        ),
        (
            "lease",
            aura_chain_sdk::aura::market::v1beta5::MsgCreateLease::type_url(),
        ),
        (
            "close",
            aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment::type_url(),
        ),
        (
            "declare",
            aura_chain_sdk::aura::xs3::v1::MsgDeclareReplica::type_url(),
        ),
        (
            "update",
            aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        ),
    ];
    let heights = [&made["swap"]["transaction"], &made["transaction"]]
        .into_iter()
        .chain(made["replica_transactions"].as_array().unwrap())
        .filter_map(|transaction| transaction["height"].as_u64());

    heights
        .map(|height| {
            let bytes = world.node.included_tx_bytes(height);
            let carries = |url: &String| {
                bytes
                    .windows(url.len())
                    .any(|window| window == url.as_bytes())
            };

            kinds
                .iter()
                .find(|(_, url)| carries(url))
                .map(|(kind, _)| *kind)
                .unwrap_or("unknown")
        })
        .collect()
}

/// The first `mb` of `changes`, whose steps `gas` scripts the simulations of, and the repeat of
/// the same request after `repair`: what the repeat sent, and its answer.
async fn repeated(
    world: &ExampleWorld,
    changes: Value,
    repair: impl FnOnce(&ExampleWorld),
) -> (Value, Value, Vec<&'static str>) {
    let first = make(world, changes.clone(), "alice").await.unwrap();
    repair(world);
    let before = broadcast(world);
    let second = make(world, changes, "alice").await.unwrap();
    let kinds = sent(world, &second);
    assert_eq!(
        broadcast(world) - before,
        kinds.len(),
        "every transaction of the repeat is in its answer: {second}"
    );

    (first, second, kinds)
}

fn repeating() -> Value {
    json!("repeating_the_command")
}

#[scenario]
async fn repeating_after_a_missing_bid_makes_that_deployment_again_and_what_follows() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-a", 9, None);

    let (first, second, kinds) = repeated(&world, json!({"max_price": "10uact"}), |world| {
        // The provider of the primary bids now.
        bids_of(world, "provider-a", 9, Some(1));
    })
    .await;

    assert_eq!(first["unfinished"]["code"], json!("replica_bid_missing"));
    assert_eq!(first["unfinished"]["completed_by"], repeating());
    // The create, the swap and the backup's deployment and lease are not made twice: the repeat
    // makes the primary's deployment and its lease, declares both replicas and sets the primary.
    assert_eq!(kinds, ["deploy", "lease", "declare", "update"], "{second}");
    assert_eq!(second["bucket"]["id"], first["bucket"]["id"]);
    assert_eq!(second["transaction"], json!(null));
    assert_eq!(second["swap"], json!(null));
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(second["failure"], json!(null), "{second}");
    assert_eq!(second["missing_bids"], json!([]));
    assert_eq!(
        replicas_of(&second),
        [
            ("open".to_owned(), Some(provider("provider-a"))),
            ("open".to_owned(), Some(provider("provider-c"))),
        ]
    );
    assert_eq!(second["replicas"][0]["primary"], json!(true));
    assert_eq!(second["replicas"][1]["replica_state"], json!("voting"));
    assert_eq!(world.market.deployments().len(), 3, "the closed one stays");
}

#[scenario]
async fn repeating_after_an_interrupted_step_does_only_the_steps_that_are_left() {
    let [deployments, lease_a, lease_b, declare, update] =
        bounds_of_two(Path::Direct, Path::Direct);
    // A lease, the declarations and the update, each of which the chain's gas refuses once.
    for (gas, left) in [
        (
            vec![100_000, deployments, lease_a + 1],
            vec!["lease", "lease", "declare", "update"],
        ),
        (
            vec![100_000, deployments, lease_a, lease_b, declare + 1],
            vec!["declare", "update"],
        ),
        (
            vec![100_000, deployments, lease_a, lease_b, declare, update + 1],
            vec!["update"],
        ),
    ] {
        let world = ExampleWorld::without_buckets();
        world.node.script_simulated_gas(gas.clone());

        let (first, second, kinds) = repeated(&world, json!({"max_price": "10uact"}), |_| {}).await;

        assert_eq!(
            first["unfinished"]["code"],
            json!("replica_steps_interrupted"),
            "{gas:?}: {first}"
        );
        assert_eq!(first["unfinished"]["completed_by"], repeating());
        assert_eq!(kinds, left, "{gas:?}: {second}");
        assert_eq!(second["unfinished"], json!(null), "{gas:?}: {second}");
        assert_eq!(second["transaction"], json!(null));
        assert_eq!(second["replicas"][0]["primary"], json!(true));
        assert_eq!(second["replicas"][0]["replica_state"], json!("voting"));
        assert_eq!(second["replicas"][1]["replica_state"], json!("voting"));
        assert_eq!(world.market.deployments().len(), 2, "no deployment twice");
    }
}

#[scenario]
async fn repeating_after_a_bucket_whose_deployments_were_never_made_makes_them_all() {
    let world = ExampleWorld::without_buckets();
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    let armed = Rc::new(Cell::new(true));
    let unlock = armed.clone();
    world.node.on_end_block(move |_height, _bank| {
        if armed.get() && xs3.bucket(1).is_some() {
            node.set_status_failing(true);
        }
    });

    let (first, second, kinds) = repeated(&world, json!({"max_price": "10uact"}), |world| {
        unlock.set(false);
        world.node.set_status_failing(false);
    })
    .await;

    assert_eq!(first["replicas"], json!([]));
    assert_eq!(first["unfinished"]["completed_by"], repeating());
    assert_eq!(
        kinds,
        ["deploy", "lease", "lease", "declare", "update"],
        "{second}"
    );
    assert_eq!(second["bucket"]["id"], first["bucket"]["id"]);
    assert_eq!(
        second["transaction"],
        json!(null),
        "the bucket is not made twice"
    );
    assert_eq!(second["unfinished"], json!(null), "{second}");
}

#[scenario]
async fn repeating_after_replicas_that_did_not_vote_sends_nothing_and_waits_for_the_votes() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    let provider_c = substitute_public_key("provider-c").address();
    world.xs3.script_confirmation(&provider_c, None);
    let limits = x_ports::chain::ChainLimits {
        vote_wait: std::time::Duration::from_secs(7),
        ..Default::default()
    };
    let backup = format!("{}:sync", provider("provider-c"));
    let changes = json!({"max_price": "10uact", "backup": [backup]});

    let first = flow_limited(&world, limits)
        .call(command(changes.clone(), "alice"))
        .await
        .unwrap();
    assert_eq!(first["unfinished"]["code"], json!("replicas_not_voting"));
    assert_eq!(first["unfinished"]["completed_by"], repeating());
    // The provider's server confirms now.
    world.xs3.script_confirmation(&provider_c, Some(1));
    let before = broadcast(&world);
    let second = flow_limited(&world, limits)
        .call(command(changes, "alice"))
        .await
        .unwrap();

    assert_eq!(broadcast(&world), before, "a wait is no transaction");
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(second["replica_transactions"], json!([]));
    assert_eq!(second["replicas"][1]["replica_state"], json!("voting"));
    assert_eq!(second["replicas"][0]["primary"], json!(true));
}

#[scenario]
async fn the_swap_of_a_repeat_covers_only_what_is_still_to_pay() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 10_000_000, 100_000_000, 0);
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    let armed = Rc::new(Cell::new(true));
    let unlock = armed.clone();
    node.on_end_block({
        let node = node.clone();
        move |_height, _bank| {
            if armed.get() && xs3.bucket(1).is_some() {
                node.set_status_failing(true);
            }
        }
    });
    let request = json!({"max_price": "10uact"});
    let first = make(&world, request.clone(), "alice").await.unwrap();
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    assert_eq!(sent(&world, &first), ["swap", "create"]);
    unlock.set(false);
    world.node.set_status_failing(false);
    // The account holds a part of what the deployments and the reserves take.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 1_000_000),
            ],
        ),
    );

    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    // The two deposits of the deployments and the ceilings of the two reserves: not the bucket's.
    let needed = 2 * (5_000_000 + 4_320_000);
    assert_eq!(planned["funding"]["act_needed"], json!(needed.to_string()));
    let shortfall = needed - 1_000_000;
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!(shortfall.to_string())
    );
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&planned)).unwrap();
    let mut with_digest = request;
    with_digest["plan_digest"] = digest;
    let second = make(&world, with_digest, "alice").await.unwrap();

    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(
        amount_of(&second["swap"]["amount"]),
        least_burn(shortfall, 1_000_000)
    );
    assert_eq!(
        sent(&world, &second),
        ["swap", "deploy", "lease", "lease", "declare", "update"]
    );
}

#[scenario]
async fn repeating_a_finished_mb_sends_nothing_and_answers_that_it_is_finished() {
    let world = ExampleWorld::without_buckets();
    let first = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(first["unfinished"], json!(null), "{first}");
    let before = broadcast(&world);

    let planned = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    let second = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(broadcast(&world), before);
    assert_eq!(planned["transactions"], json!([]));
    assert_eq!(planned["longest_run_seconds"], json!(0));
    assert_eq!(planned["funding"]["act_needed"], json!("0"));
    assert_eq!(planned["funding"]["swap"], json!(null));
    assert_eq!(planned["done"]["bucket"]["id"], first["bucket"]["id"]);
    assert_eq!(planned["done"]["bucket"]["ref"], first["bucket"]["ref"]);
    let places: Vec<_> = planned["done"]["places"]
        .as_array()
        .unwrap()
        .iter()
        .map(|place| {
            (
                place["place"].as_str().unwrap(),
                place["deployment"].as_str().unwrap(),
                place["replica_state"].as_str().unwrap(),
                place["primary"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        places,
        [
            ("primary", "leased", "voting", true),
            ("backup-1", "leased", "voting", false)
        ]
    );
    assert_eq!(second["transaction"], json!(null));
    assert_eq!(second["swap"], json!(null));
    assert_eq!(second["replica_transactions"], json!([]));
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(second["failure"], json!(null), "{second}");
    assert_eq!(second["bucket"], first["bucket"]);
    assert_eq!(second["replicas"], first["replicas"]);
    assert_eq!(world.market.deployments().len(), 2);
    // The plan of a bucket that is not made yet shows nothing done.
    let fresh = plan(&ExampleWorld::without_buckets(), json!({}), "alice")
        .await
        .unwrap();
    assert_eq!(fresh["done"]["bucket"], json!(null));
    assert_eq!(fresh["done"]["places"][0]["deployment"], json!("none"));
}

#[scenario]
async fn a_finished_repeat_of_an_owner_bucket_is_still_waiting_for_its_first_key() {
    let world = ExampleWorld::without_buckets();
    let changes = json!({"max_price": "10uact", "custody": "owner"});
    make(&world, changes.clone(), "alice").await.unwrap();
    let before = broadcast(&world);

    let second = make(&world, changes, "alice").await.unwrap();

    assert_eq!(broadcast(&world), before);
    assert_eq!(second["unfinished"]["code"], json!("bucket_key_missing"));
    assert_eq!(second["unfinished"]["completed_by"], json!("nothing"));
}

#[scenario]
async fn a_bucket_of_the_organization_with_other_settings_is_bucket_settings_differ() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    xyz_lets_alice_update_its_buckets(&world);
    let before = broadcast(&world);

    for (changes, differs) in [
        (json!({"custody": "owner"}), "custody"),
        (json!({"min_copies": 2}), "min_copies"),
        (json!({"require_tee": "false"}), "require_tee"),
        (json!({"identity": "acme/xyz"}), "identity"),
    ] {
        for refused in [
            plan(&world, changes.clone(), "alice").await.unwrap_err(),
            make(&world, changes.clone(), "alice").await.unwrap_err(),
        ] {
            assert_eq!(
                refused.code, "bucket_settings_differ",
                "{changes}: {refused:?}"
            );
            assert!(refused.message.contains(differs), "{refused:?}");
            assert!(refused.message.contains("logs.acme"), "{refused:?}");
        }
    }

    assert_eq!(broadcast(&world), before, "nothing was signed");
}

#[scenario]
async fn a_bucket_that_is_another_organizations_or_deleted_stays_bucket_name_taken() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    // The seller's bucket after a takeover: its control epoch is no longer the organization's.
    world
        .xs3
        .script_settings(1, |bucket| bucket.control_epoch += 1);
    let stale = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();
    assert_eq!(stale.code, "bucket_name_taken", "{stale:?}");

    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    world.xs3.script_settings(1, |bucket| bucket.deleted = true);
    let deleted = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();
    assert_eq!(deleted.code, "bucket_name_taken", "{deleted:?}");
}

#[scenario]
async fn a_lease_at_a_provider_the_request_does_not_name_is_bucket_placement_differs() {
    let world = ExampleWorld::without_buckets();
    let backup = |label: &str| format!("{}:sync", provider(label));
    make(
        &world,
        json!({"max_price": "10uact", "backup": [backup("provider-c")]}),
        "alice",
    )
    .await
    .unwrap();
    let before = broadcast(&world);

    // The backup's lease is at `provider-c`, and the request names `provider-b`.
    let other = json!({"max_price": "10uact", "backup": [backup("provider-b")]});
    for refused in [
        plan(&world, other.clone(), "alice").await.unwrap_err(),
        make(&world, other, "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
        for part in ["backup-1", &provider("provider-c"), &provider("provider-b")] {
            assert!(refused.message.contains(part), "{part}: {refused:?}");
        }
    }
    // The primary, which the service of the identity gives, is at `provider-a`.
    let primary = json!({"max_price": "10uact", "primary": provider("provider-b"),
        "backup": [backup("provider-c")]});
    let refused = make(&world, primary, "alice").await.unwrap_err();
    assert_eq!(refused.code, "bucket_placement_differs");
    assert!(refused.message.contains("primary"), "{refused:?}");
    // The default backup is at a provider other than the primary's: the same request as made.
    let same = make(
        &world,
        json!({"max_price": "10uact", "backup": [backup("provider-c")]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(same["unfinished"], json!(null), "{same}");
    // Fewer replicas than the chain holds is another placement too.
    let fewer = make(
        &world,
        json!({"max_price": "10uact", "no_backups": true}),
        "alice",
    )
    .await
    .unwrap_err();
    assert_eq!(fewer.code, "bucket_placement_differs", "{fewer:?}");
    assert!(fewer.message.contains("backup-1"), "{fewer:?}");
    assert_eq!(broadcast(&world), before, "nothing was signed");
}

#[scenario]
async fn the_default_backup_of_a_repeat_may_be_at_any_provider_but_the_primarys() {
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-b", 3, Some(0));
    let first = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        first["replicas"][1]["provider"],
        json!(provider("provider-b"))
    );
    // `provider-c` is cheaper now, and the repeat still takes the lease that is there.
    bids_of(&world, "provider-c", 1, Some(0));
    let before = broadcast(&world);

    let second = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(broadcast(&world), before);
    assert_eq!(second["replicas"], first["replicas"]);
    // The primary's own provider as the backup's would be two replicas at one provider.
    let placement = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        placement["done"]["places"][1]["provider"],
        json!(provider("provider-b"))
    );
}

#[scenario]
async fn a_retained_replica_is_bucket_placement_differs_naming_its_place() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    let deployments = world.market.deployments();
    world.xs3.script_replicas(
        1,
        vec![
            replica_at(deployments[0].dseq, "provider-a", ReplicaState::Voting),
            replica_at(deployments[1].dseq, "provider-c", ReplicaState::Retained),
        ],
    );
    let before = broadcast(&world);

    let refused = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
    assert!(refused.message.contains("backup-1"), "{refused:?}");
    assert!(refused.message.contains("RETAINED"), "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

/// A replica of bucket 1 at the lease of the deployment `dseq`, at the provider `label`.
fn replica_at(dseq: u64, label: &str, state: ReplicaState) -> Replica {
    Replica {
        bucket_id: 1,
        lease: Some(lease_at(dseq, label)),
        state: state as i32,
        mode: ReplicaMode::Sync as i32,
        ..Replica::default()
    }
}

#[scenario]
async fn two_open_deployments_without_a_lease_are_matched_to_their_places_by_group_name() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-a", 9, None);
    // The primary's provider does not bid, so its deployment is closed; then the lease of the
    // backup is refused by its gas: the backup's deployment is open with no lease.
    let [deployments, lease_a, ..] = bounds_of_two(Path::Direct, Path::Direct);
    let close = Step::CloseDeployment.expected_gas(Path::Direct, 2, 20);
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, close, lease_a + 1]);

    let (first, second, kinds) = repeated(&world, json!({"max_price": "10uact"}), |world| {
        bids_of(world, "provider-a", 9, Some(1));
    })
    .await;

    assert_eq!(
        first["missing_bids"].as_array().unwrap().len(),
        1,
        "{first}"
    );
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{first}"
    );
    // The primary's new deployment has a higher sequence than the backup's open one, so the chain
    // lists the backup's first: each is leased at the provider of its own place.
    assert_eq!(
        kinds,
        ["deploy", "lease", "lease", "declare", "update"],
        "{second}"
    );
    let held = world.market.deployments();
    let names: Vec<_> = held.iter().map(|held| held.group.name.clone()).collect();
    assert_eq!(names, ["primary", "backup-1", "primary"]);
    assert!(held[2].dseq > held[1].dseq);
    assert_eq!(
        lease_providers(&world),
        [
            None,
            Some(provider("provider-c")),
            Some(provider("provider-a"))
        ]
    );
    assert_eq!(
        replicas_of(&second),
        [
            ("open".to_owned(), Some(provider("provider-a"))),
            ("open".to_owned(), Some(provider("provider-c")))
        ]
    );
    assert_eq!(second["unfinished"], json!(null), "{second}");
}

#[scenario]
async fn a_grant_that_expires_inside_the_longest_run_is_refused_and_one_that_outlasts_it_is_not() {
    let alice = substitute_public_key("alice").address();
    let hosting = x_ports::chain::grants::hosting_exec_type_url();
    let update = <aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket as prost::Name>::type_url();
    // The create, the deployments, a lease or a close each of the two replicas, the declarations
    // and the update are 6 transactions of 60 s, the wait for a block above a collision of the
    // deployments 60 s, the wait for the bids 60 s, the votes 120 s.
    let run = 6 * 60 + 60 + 60 + 120;

    for (expires_in, refused) in [(run - 1, true), (run, true), (run + 1, false)] {
        for (grant, by_bob) in [(&hosting, true), (&update, false)] {
            let world = ExampleWorld::new();
            let (bob, request) = bob_of_acme(&world);
            let now = world.node.block_time();
            let until = UnixTime {
                seconds: now.seconds + expires_in,
                nanoseconds: now.nanoseconds,
            };
            let key = if by_bob {
                // `alice` grants the hosting account to `bob`, the manager of `acme/bob`.
                world.node.set_grant(&alice, &bob, grant, Some(until));
                "bob"
            } else {
                // `bob`, the manager of the bucket's identity, grants `alice` the update.
                world.node.set_grant(&bob, &alice, grant, Some(until));
                "alice"
            };

            let planned = plan(&world, request.clone(), key).await;
            let made = make(&world, request.clone(), key).await;

            if refused {
                for outcome in [planned.map(|_| ()), made.map(|_| ())] {
                    let error = outcome.unwrap_err();
                    assert_eq!(error.code, "grant_expires_too_soon", "{grant}: {error:?}");
                    for part in [grant.as_str(), &until.to_string(), &format!("{run} s")] {
                        assert!(error.message.contains(part), "{part}: {error:?}");
                    }
                }
                nothing_was_sent(&world);
            } else {
                assert_eq!(planned.unwrap()["longest_run_seconds"], json!(run));
                assert_eq!(made.unwrap()["unfinished"], json!(null), "{grant}");
            }
        }
    }
}

#[scenario]
async fn a_grant_the_steps_left_do_not_need_may_expire_inside_the_run() {
    let alice = substitute_public_key("alice").address();
    let world = ExampleWorld::new();
    let (bob, request) = bob_of_acme(&world);
    let hosting = x_ports::chain::grants::hosting_exec_type_url();
    world.node.set_grant(&alice, &bob, &hosting, None);
    make(&world, request.clone(), "bob").await.unwrap();
    // The bucket is whole, so a repeat sends nothing and needs no grant at all.
    let now = world.node.block_time();
    world.node.set_grant(
        &alice,
        &bob,
        &hosting,
        Some(UnixTime {
            seconds: now.seconds + 5,
            nanoseconds: now.nanoseconds,
        }),
    );
    let before = broadcast(&world);

    let again = make(&world, request, "bob").await.unwrap();

    assert_eq!(again["unfinished"], json!(null), "{again}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_deployments_of_the_hosting_account_are_read_page_by_page() {
    let world = ExampleWorld::without_buckets();
    let first = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    // More deployments of other makers than a page holds, with sequences below the replicas', so
    // that the replicas' deployments are on the second page of the chain's answer.
    let owner = x_ports::chain::identity::hosting_account(1).to_string();
    for dseq in 1..=120 {
        world.market.add_foreign_deployment(&owner, dseq, 1);
    }
    let before = broadcast(&world);

    let second = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    assert_eq!(broadcast(&world), before, "{second}");
    assert_eq!(second["replicas"], first["replicas"]);
    assert_eq!(second["unfinished"], json!(null), "{second}");
    let pages = world
        .network
        .calls()
        .iter()
        .filter(|call| {
            String::from_utf8_lossy(&call.body)
                .contains("aura.deployment.v1beta4.Query/Deployments")
        })
        .count();
    assert_eq!(
        pages, 2,
        "the 120 deployments of others and the 2 of the bucket are two pages of the chain's \
         answer, read once for what is left to do and for the escrows to top up"
    );
}

// Step 13c, fix round: what a repeat needs of the grants, the lease states a place may be in, and
// what a repeat does of its swap, its settings and its primary.

/// Runs `act` once, at the end of the block that comes `after` seconds after the last: a
/// provider's transaction, or the chain's own work, at a moment the scenario chooses.
fn at_next_block(
    world: &ExampleWorld,
    after: i64,
    act: impl Fn(&x_ports_substitute::chain_node::Bank<'_>) + 'static,
) {
    let done = Cell::new(false);
    world.node.on_end_block(move |_height, bank| {
        if !done.replace(true) {
            act(bank);
        }
    });
    let at = world.node.block_time();
    world.node.commit_block_at(UnixTime {
        seconds: at.seconds + after,
        nanoseconds: at.nanoseconds,
    });
}

/// The hosting account of `acme`, which owns the deployments, as text.
fn hosting_owner() -> String {
    x_ports::chain::identity::hosting_account(1).to_string()
}

/// The provider of the active bid of the deployment `dseq`, whose lease it is.
fn lease_provider_of(world: &ExampleWorld, dseq: u64) -> x_core::Address {
    let bid = world
        .market
        .bids_on(dseq)
        .into_iter()
        .find(|bid| bid.state == aura_chain_sdk::aura::market::v1beta5::bid::State::Active as i32)
        .expect("the deployment has a lease");

    x_core::Address::parse(&bid.id.unwrap().provider).unwrap()
}

#[scenario]
async fn a_finished_repeat_answers_finished_though_the_grants_of_its_keys_have_lapsed() {
    let alice = substitute_public_key("alice").address();
    let hosting = x_ports::chain::grants::hosting_exec_type_url();
    let update = update_and_exec().0;

    // `bob` finishes through the hosting grant of `alice`; `alice` finishes through the update
    // grant of `bob`, the manager of the bucket's identity.
    for by_bob in [true, false] {
        let world = ExampleWorld::new();
        let (bob, request) = bob_of_acme(&world);
        let now = world.node.block_time();
        let until = UnixTime {
            seconds: now.seconds + 3600,
            nanoseconds: now.nanoseconds,
        };
        let key = if by_bob {
            world.node.set_grant(&alice, &bob, &hosting, Some(until));
            "bob"
        } else {
            world.node.set_grant(&bob, &alice, &update, Some(until));
            "alice"
        };
        let first = make(&world, request.clone(), key).await.unwrap();
        assert_eq!(first["unfinished"], json!(null), "{first}");
        // The grant lapses: the chain drops it at the next block after its end.
        world.node.commit_block_at(UnixTime {
            seconds: until.seconds + 10,
            nanoseconds: 0,
        });
        let before = broadcast(&world);

        let planned = plan(&world, request.clone(), key).await.unwrap();
        let second = make(&world, request, key).await.unwrap();

        assert_eq!(broadcast(&world), before, "by_bob {by_bob}");
        assert_eq!(planned["transactions"], json!([]), "by_bob {by_bob}");
        assert_eq!(
            second["unfinished"],
            json!(null),
            "by_bob {by_bob}: {second}"
        );
        assert_eq!(second["failure"], json!(null), "by_bob {by_bob}: {second}");
        assert_eq!(second["replica_transactions"], json!([]));
        let steps = planned["plan"]["steps"].as_array().unwrap();
        assert!(
            steps
                .iter()
                .all(|step| !step.as_str().unwrap().starts_with("FIRST")),
            "no step is left that the grant would open: {planned}"
        );
    }
}

#[scenario]
async fn a_repeat_with_only_the_vote_wait_left_needs_no_grant_and_one_that_needs_it_is_refused() {
    let alice = substitute_public_key("alice").address();
    let hosting = x_ports::chain::grants::hosting_exec_type_url();
    let update = update_and_exec().0;
    let provider_c = substitute_public_key("provider-c").address();
    let limits = x_ports::chain::ChainLimits {
        vote_wait: std::time::Duration::from_secs(7),
        ..Default::default()
    };

    for by_bob in [true, false] {
        // The grant, in force for good, with a hosted or an update step that fails the first
        // run: a repeat needs it for that step, and the grant now ends in 5 s.
        for (needs_it, stops_at) in [(false, "votes"), (true, "step")] {
            let world = ExampleWorld::new();
            world.node.set_blocks_with_time(true);
            let (bob, mut request) = bob_of_acme(&world);
            request["backup"] = json!([format!("{}:sync", provider("provider-c"))]);
            let (hosted_path, updated_path) = if by_bob {
                (Path::Exec, Path::Direct)
            } else {
                (Path::Direct, Path::Exec)
            };
            let [deployments, lease_a, lease_b, declare, update_gas] =
                bounds_of_two(hosted_path, updated_path);
            let key = if by_bob {
                world.node.set_grant(&alice, &bob, &hosting, None);
                "bob"
            } else {
                world.node.set_grant(&bob, &alice, &update, None);
                "alice"
            };
            if stops_at == "votes" {
                world.xs3.script_confirmation(&provider_c, None);
            } else if by_bob {
                // The declarations fail: a step of the hosting account is left.
                world.node.script_simulated_gas(vec![
                    100_000,
                    deployments,
                    lease_a,
                    lease_b,
                    declare + 1,
                ]);
            } else {
                // The update fails: the primary is left.
                world.node.script_simulated_gas(vec![
                    100_000,
                    deployments,
                    lease_a,
                    lease_b,
                    declare,
                    update_gas + 1,
                ]);
            }
            let first = flow_limited(&world, limits)
                .call(command(request.clone(), key))
                .await
                .unwrap();
            let code = if needs_it {
                "replica_steps_interrupted"
            } else {
                "replicas_not_voting"
            };
            assert_eq!(first["unfinished"]["code"], json!(code), "{first}");
            world.xs3.script_confirmation(&provider_c, Some(1));
            // The grant that the first run used now ends in 5 s, and is in force still.
            let now = world.node.block_time();
            let ending = Some(UnixTime {
                seconds: now.seconds + 5,
                nanoseconds: now.nanoseconds,
            });
            if by_bob {
                world.node.set_grant(&alice, &bob, &hosting, ending);
            } else {
                world.node.set_grant(&bob, &alice, &update, ending);
            }
            let before = broadcast(&world);

            let planned = flow_limited(&world, limits)
                .call(call("s3.query.mb", mb_request(request.clone()), Some(key)))
                .await;
            let made = flow_limited(&world, limits)
                .call(command(request, key))
                .await;

            if needs_it {
                for outcome in [planned.map(|_| ()), made.map(|_| ())] {
                    let error = outcome.unwrap_err();
                    assert_eq!(
                        error.code, "grant_expires_too_soon",
                        "by_bob {by_bob}: {error:?}"
                    );
                }
                assert_eq!(broadcast(&world), before, "nothing was signed");
            } else {
                // Only the wait for the votes is left, and no grant is needed for it.
                planned.unwrap();
                let made = made.unwrap();
                assert_eq!(made["unfinished"], json!(null), "by_bob {by_bob}: {made}");
                assert_eq!(broadcast(&world), before);
            }
        }
    }
}

#[scenario]
async fn a_repeat_checks_the_providers_and_the_reclamation_window_only_for_deployments_it_makes() {
    // A finished bucket: the provider of the primary no longer has the attribute of XS3, and the
    // market's bounds no longer take a window of 7 days. The repeat makes no deployment, so
    // neither matters.
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    world
        .market
        .add_provider(&substitute_public_key("provider-a").address(), &[]);
    world.market.set_reclamation_bounds(
        std::time::Duration::from_secs(3600),
        std::time::Duration::from_secs(2 * 24 * 3600),
    );
    let before = broadcast(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let second = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(planned["transactions"], json!([]));
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(broadcast(&world), before);

    // A deployment still to make is checked: the provider that cannot bid is refused.
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    let first = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(first["unfinished"]["code"], json!("replica_bid_missing"));
    world
        .market
        .add_provider(&substitute_public_key("provider-a").address(), &[]);
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "provider_not_xs3", "{refused:?}");
    let world = ExampleWorld::without_buckets();
    bids_of(&world, "provider-a", 9, None);
    make(&world, json!({}), "alice").await.unwrap();
    world.market.set_reclamation_bounds(
        std::time::Duration::from_secs(3600),
        std::time::Duration::from_secs(2 * 24 * 3600),
    );
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(
        refused.code, "reclamation_window_not_allowed",
        "{refused:?}"
    );
}

#[scenario]
async fn a_place_whose_lease_is_reclaiming_or_out_of_funds_is_replica_lease_unusable() {
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);

    // The lease of a place that the provider reclaims, or whose escrow ran out, with and without
    // the replica declared at it.
    for (state, place, declared) in [
        ("reclaiming", 0, false),
        ("reclaiming", 1, true),
        ("insufficient_funds", 1, false),
        ("insufficient_funds", 0, true),
    ] {
        let world = ExampleWorld::without_buckets();
        if !declared {
            world.node.script_simulated_gas(vec![
                100_000,
                deployments,
                lease_a,
                lease_b,
                declare + 1,
            ]);
        }
        let first = make(&world, json!({}), "alice").await.unwrap();
        assert_eq!(
            first["unfinished"]["completed_by"] == repeating(),
            !declared
        );
        let held = world.market.deployments()[place].clone();
        let provider = lease_provider_of(&world, held.dseq);
        let market = world.market.clone();
        let owner = held.owner.clone();
        if state == "reclaiming" {
            at_next_block(&world, 1, move |bank| {
                market
                    .start_reclaim(bank, &provider, &owner, held.dseq)
                    .unwrap();
            });
        } else {
            at_next_block(&world, 1, move |bank| {
                market.run_out_escrow(bank, &owner, held.dseq).unwrap();
            });
        }
        let before = broadcast(&world);

        let refused = [
            plan(&world, json!({}), "alice").await.unwrap_err(),
            make(&world, json!({}), "alice").await.unwrap_err(),
        ];

        for refusal in refused {
            let which = format!("{state} at {place}, declared {declared}: {refusal:?}");
            assert_eq!(refusal.code, "replica_lease_unusable", "{which}");
            let name = if place == 0 { "primary" } else { "backup-1" };
            for part in [name, state, "x s3 bucket replace"] {
                assert!(refusal.message.contains(part), "{part}: {which}");
            }
        }
        assert_eq!(broadcast(&world), before, "nothing was signed");
    }
}

#[scenario]
async fn the_longest_run_counts_the_wait_for_a_block_above_a_collision_of_the_deployments() {
    let limits = x_ports::chain::ChainLimits::default();
    let block = limits.block_wait.as_secs();
    let world = ExampleWorld::without_buckets();

    // The create, the deployments, the leases and the declarations and the update, the wait for
    // the bids and the votes, and the wait for a block above the height the deployments'
    // sequences were made at, should another batch have taken them.
    let fresh = plan(&world, json!({}), "alice").await.unwrap();
    let transactions = 6;
    assert_eq!(
        fresh["longest_run_seconds"],
        json!(
            transactions * block + block + limits.bid_wait.as_secs() + limits.vote_wait.as_secs()
        ),
        "{fresh}"
    );

    // Nothing to deploy: no collision to wait for.
    make(&world, json!({}), "alice").await.unwrap();
    let finished = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(finished["longest_run_seconds"], json!(0));
}

#[scenario]
async fn a_swap_adds_its_wait_and_its_block_to_the_longest_run() {
    let limits = x_ports::chain::ChainLimits::default();
    let world = ExampleWorld::without_buckets();
    let without = plan(&world, json!({}), "alice").await.unwrap();
    // The hosting account lacks the ACT of the steps, which a swap gives.
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 100_000_000)]),
    );
    let with = plan(&world, json!({}), "alice").await.unwrap();

    assert_ne!(with["funding"]["swap"], json!(null), "{with}");
    assert_eq!(
        with["longest_run_seconds"].as_u64().unwrap()
            - without["longest_run_seconds"].as_u64().unwrap(),
        (limits.swap_wait + limits.block_wait).as_secs()
    );
}

/// A world whose first `mb` swaps, makes the bucket and stops there (the node's status fails
/// from the moment the bucket exists), and whose hosting account then holds too little ACT for
/// the deployments and the reserves the repeat pays: the repeat swaps again.
fn stopped_after_the_create_needing_another_swap() -> (ExampleWorld, Rc<Cell<bool>>) {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 10_000_000, 100_000_000, 0);
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    let armed = Rc::new(Cell::new(true));
    let unlock = armed.clone();
    world.node.on_end_block({
        let node = node.clone();
        move |_height, _bank| {
            if armed.get() && xs3.bucket(1).is_some() {
                node.set_status_failing(true);
            }
        }
    });

    (world, unlock)
}

/// The first `mb` of that world, and the account's holdings for the repeat.
async fn first_mb_stopped_after_the_create(world: &ExampleWorld, unlock: &Cell<bool>) -> Value {
    let first = make(world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    assert_eq!(sent(world, &first), ["swap", "create"]);
    unlock.set(false);
    world.node.set_status_failing(false);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 1_000_000),
            ],
        ),
    );

    first
}

#[scenario]
async fn a_swap_the_chain_cancels_or_that_falls_short_on_a_repeat_is_an_answer_not_an_error() {
    for how in ["cancelled", "fell_short"] {
        let (world, unlock) = stopped_after_the_create_needing_another_swap();
        let first = first_mb_stopped_after_the_create(&world, &unlock).await;
        let bme = world.bme.clone();
        world.node.on_end_block(move |_height, _bank| {
            if bme.pending() > 0 {
                match how {
                    "cancelled" => bme.set_min_mint(u128::MAX),
                    _ => bme.set_akt_price(900_000),
                }
            }
        });
        let before = broadcast(&world);

        let second = make(&world, json!({"max_price": "10uact"}), "alice")
            .await
            .unwrap_or_else(|error| panic!("{how}: the bucket exists, so an answer: {error:?}"));

        assert_eq!(second["bucket"]["id"], first["bucket"]["id"], "{how}");
        assert_eq!(
            second["unfinished"]["code"],
            json!("replica_steps_interrupted"),
            "{how}: {second}"
        );
        assert_eq!(second["unfinished"]["completed_by"], repeating());
        let code = if how == "cancelled" {
            "swap_cancelled"
        } else {
            "swap_fell_short"
        };
        assert_eq!(second["failure"]["code"], json!(code), "{second}");
        let message = second["failure"]["message"].as_str().unwrap();
        assert!(
            !message.contains("no bucket was made") && !message.contains("bucket's deposit"),
            "the message is true for a repeat: {message}"
        );
        assert_eq!(second["replica_transactions"], json!([]));
        assert_eq!(second["replicas"], json!([]));
        assert_eq!(second["transaction"], json!(null));
        // What the swap did stays on the chain: the broadcast is counted, and a settled swap is
        // shown.
        assert_eq!(broadcast(&world) - before, 1, "{how}: the swap only");
        assert_eq!(
            second["swap"] != json!(null),
            how == "fell_short",
            "{how}: {second}"
        );
    }
}

#[scenario]
async fn a_swap_of_a_repeat_that_never_settles_or_that_is_not_answered_is_an_answer() {
    for how in ["never_settles", "not_answered"] {
        let (world, unlock) = stopped_after_the_create_needing_another_swap();
        let first = first_mb_stopped_after_the_create(&world, &unlock).await;
        if how == "never_settles" {
            // No epoch block comes while the command waits.
            world.node.set_blocks_with_time(false);
        } else {
            let rpc = world.networks()[0].rpc.clone();
            world
                .network
                .place(&rpc, Rc::new(BroadcastNeverAnswered(world.node.clone())));
        }

        let second = make(&world, json!({"max_price": "10uact"}), "alice")
            .await
            .unwrap_or_else(|error| panic!("{how}: the bucket exists, so an answer: {error:?}"));

        assert_eq!(second["bucket"]["id"], first["bucket"]["id"], "{how}");
        assert_eq!(
            second["unfinished"]["code"],
            json!("replica_steps_interrupted"),
            "{how}: {second}"
        );
        let code = if how == "never_settles" {
            "swap_not_settled"
        } else {
            "request_timed_out"
        };
        assert_eq!(second["failure"]["code"], json!(code), "{second}");
        assert_eq!(second["replica_transactions"], json!([]));
    }
}

#[scenario]
async fn a_repeat_with_another_quota_or_price_is_bucket_settings_differ() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    let before = broadcast(&world);

    for (changes, field, held, asked) in [
        (json!({"quota": "20GiB"}), "quota", "10 GiB", "20 GiB"),
        (
            json!({"max_price": "9uact"}),
            "max_price",
            "10uact",
            "9uact",
        ),
    ] {
        for refused in [
            plan(&world, changes.clone(), "alice").await.unwrap_err(),
            make(&world, changes.clone(), "alice").await.unwrap_err(),
        ] {
            assert_eq!(
                refused.code, "bucket_settings_differ",
                "{changes}: {refused:?}"
            );
            for part in [field, held, asked] {
                assert!(refused.message.contains(part), "{part}: {refused:?}");
            }
        }
    }

    assert_eq!(broadcast(&world), before, "nothing was signed");
}

#[scenario]
async fn the_reserve_of_a_repeat_is_counted_from_the_price_of_the_lease_it_holds() {
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a, lease_b, declare + 1]);
    let request = json!({"max_price": "10uact"});
    let first = make(&world, request.clone(), "alice").await.unwrap();
    // The leases are at 9 and 7 `uact` a block, the bids of the providers, under the ceiling of
    // 10: the reserve of each is its price times the 432 000 blocks of the grace.
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    let own = (9 + 7) * 432_000;
    // The module's minimum mint is under the shortfall, so the swap gives exactly it.
    world.bme.set_min_mint(1);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 1_000_000),
            ],
        ),
    );

    let planned = plan(&world, request.clone(), "alice").await.unwrap();

    assert_eq!(planned["funding"]["act_needed"], json!(own.to_string()));
    let shortfall = own - 1_000_000;
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!(shortfall.to_string())
    );
    let second = make(&world, request, "alice").await.unwrap();
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(
        amount_of(&second["swap"]["amount"]),
        least_burn(shortfall, 1_000_000)
    );
}

#[scenario]
async fn a_primary_a_manager_moved_is_a_step_done_and_a_repeat_leaves_it() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let deployments = world.market.deployments();
    // The manager moves the primary to the backup's lease.
    let backup = lease_at(deployments[1].dseq, "provider-c");
    world
        .xs3
        .script_settings(1, |bucket| bucket.primary = Some(backup.clone()));
    let before = broadcast(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let second = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(broadcast(&world), before, "no update is sent");
    assert_eq!(planned["transactions"], json!([]));
    assert_eq!(planned["done"]["places"][0]["primary"], json!(false));
    assert_eq!(planned["done"]["places"][1]["primary"], json!(true));
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(second["replicas"][0]["primary"], json!(false));
    assert_eq!(second["replicas"][1]["primary"], json!(true));
    assert_eq!(world.xs3.bucket(1).unwrap().primary, Some(backup));
}

#[scenario]
async fn the_order_of_the_backups_names_the_places_and_another_order_is_bucket_placement_differs() {
    let world = ExampleWorld::without_buckets();
    // Three replicas hold more ACT than the world's hosting account.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 100_000_000),
            ],
        ),
    );
    let backup = |label: &str| format!("{}:sync", provider(label));
    let made = make(
        &world,
        json!({"backup": [backup("provider-b"), backup("provider-c")]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
    let before = broadcast(&world);

    let reversed = json!({"backup": [backup("provider-c"), backup("provider-b")]});
    for refused in [
        plan(&world, reversed.clone(), "alice").await.unwrap_err(),
        make(&world, reversed, "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
        assert!(refused.message.contains("backup-1"), "{refused:?}");
        assert!(
            refused.message.contains("order of --backup"),
            "the message says what names a place: {refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before, "nothing was signed");
    // The same order is the same request.
    let same = json!({"backup": [backup("provider-b"), backup("provider-c")]});
    let again = make(&world, same, "alice").await.unwrap();
    assert_eq!(again["unfinished"], json!(null), "{again}");
}

#[scenario]
async fn a_second_deployment_at_a_place_is_bucket_placement_differs_and_another_buckets_is_not_matched()
 {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments();
    let owner = hosting_owner();
    // The deployments of another bucket under the same hosting account carry the names of the
    // places and another hash: they are none of this bucket's.
    world.market.add_deployment_of(
        &owner,
        held[0].dseq + 4096,
        9,
        x_router_s3::replica::deployment_hash(2),
        held[0].group.clone(),
    );
    world.market.add_deployment_of(
        &owner,
        held[1].dseq + 4096,
        9,
        x_router_s3::replica::deployment_hash(2),
        held[1].group.clone(),
    );
    let before = broadcast(&world);

    let same = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(same["unfinished"], json!(null), "{same}");
    assert_eq!(broadcast(&world), before);
    // A second deployment of this bucket at the place `primary` is refused.
    world.market.add_deployment_of(
        &owner,
        held[0].dseq + 8192,
        9,
        held[0].hash.clone(),
        held[0].group.clone(),
    );
    for refused in [
        plan(&world, json!({}), "alice").await.unwrap_err(),
        make(&world, json!({}), "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
        assert!(refused.message.contains("primary"), "{refused:?}");
        assert!(
            refused.message.contains("two open deployments"),
            "{refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_default_backup_at_the_primarys_provider_is_bucket_placement_differs() {
    let world = ExampleWorld::without_buckets();
    // The primary at `provider-b` gets no bid, and the backup is named at `provider-a`.
    bids_of(&world, "provider-b", 8, None);
    let backup = format!("{}:sync", provider("provider-a"));
    let first = make(
        &world,
        json!({"primary": provider("provider-b"), "backup": [backup]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(first["unfinished"]["code"], json!("replica_bid_missing"));
    let before = broadcast(&world);

    // The request names `provider-a` as the primary, and its default backup lies at it.
    let changes = json!({"primary": provider("provider-a")});
    for refused in [
        plan(&world, changes.clone(), "alice").await.unwrap_err(),
        make(&world, changes, "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
        assert!(refused.message.contains("backup-1"), "{refused:?}");
        assert!(
            refused.message.contains("primary's provider"),
            "{refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_replica_outside_the_request_is_bucket_placement_differs() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let deployments = world.market.deployments();
    world.xs3.script_replicas(
        1,
        vec![
            replica_at(deployments[0].dseq, "provider-a", ReplicaState::Voting),
            replica_at(deployments[1].dseq, "provider-c", ReplicaState::Voting),
            replica_at(999, "provider-b", ReplicaState::Voting),
        ],
    );
    let before = broadcast(&world);

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
    assert!(refused.message.contains("999"), "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_bucket_of_another_organization_that_is_not_stale_is_bucket_name_taken() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    // The bucket's identity is `globex`'s: another organization's, with its control epoch as the
    // bucket's own, so that it is not the seller's stale one.
    world
        .xs3
        .script_settings(1, |bucket| bucket.identity_id = 2);
    let before = broadcast(&world);

    for refused in [
        plan(&world, json!({}), "alice").await.unwrap_err(),
        make(&world, json!({}), "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_name_taken", "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn several_leases_that_last_at_one_deployment_are_bucket_placement_differs() {
    use aura_chain_sdk::aura::market::v1::{Lease, LeaseId as MarketLeaseId, lease};

    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    // A second lease at the deployment of the primary, which no handler of the chain makes.
    world.market.script_lease(Lease {
        id: Some(MarketLeaseId {
            owner: held.owner.clone(),
            dseq: held.dseq,
            gseq: 1,
            oseq: 2,
            provider: provider("provider-b"),
            bseq: 0,
        }),
        state: lease::State::Active as i32,
        ..Default::default()
    });

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "bucket_placement_differs", "{refused:?}");
    assert!(refused.message.contains("several leases"), "{refused:?}");
}

/// The first `mb`, whose primary's provider does not bid: the primary's deployment is closed, and
/// the repeat makes it again, with its lease, then declares both replicas and sets the primary.
async fn stopped_for_want_of_the_primarys_bid() -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    bids_of(&world, "provider-a", 9, None);
    let first = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(first["unfinished"]["code"], json!("replica_bid_missing"));
    bids_of(&world, "provider-a", 9, Some(1));

    world
}

#[scenario]
async fn a_repeat_pays_the_fees_of_its_transactions_and_not_the_create_it_does_not_send() {
    let world = stopped_for_want_of_the_primarys_bid().await;
    let alice = substitute_public_key("alice").address();

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    let kinds: Vec<_> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "create_deployments",
            "close_deployment",
            "create_lease",
            "declare_replicas",
            "update_bucket"
        ]
    );
    let fee = |what: &str| -> u128 {
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|each| each["what"] == json!(what))
            .map(|each| amount_of(&each["fee"]))
            .max()
            .unwrap_or(0)
    };
    // The deployments, the one place's lease or close (the dearer), the declarations and the
    // update: the create is not sent, so its fee is not asked.
    let total = fee("create_deployments")
        + fee("create_lease").max(fee("close_deployment"))
        + fee("declare_replicas")
        + fee("update_bucket");
    let held = |amount: u128| {
        let mut account = world.node.account(&alice).unwrap();
        account.balances = vec![("uakt".to_owned(), amount)];
        world.node.set_account(&alice, account);
    };

    held(total - 1);
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "signer_funds_insufficient", "{refused:?}");
    assert!(
        refused.message.contains(&format!("{total} uakt")),
        "{refused:?}"
    );
    held(total);
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
}

#[scenario]
async fn a_batch_of_deployments_of_a_repeat_has_the_gas_of_the_places_left() {
    let world = stopped_for_want_of_the_primarys_bid().await;
    let one_place = Step::CreateDeployments.expected_gas(Path::Direct, 1, 20);
    assert!(one_place < Step::CreateDeployments.expected_gas(Path::Direct, 2, 20));

    // One over the bound of one place is refused, though it is under the bound of two.
    world.node.script_simulated_gas(vec![one_place + 1]);
    let refused = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        refused["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{refused}"
    );
    assert!(
        refused["failure"]["message"]
            .as_str()
            .unwrap()
            .contains(&format!("the {one_place} the plan assumed")),
        "{refused}"
    );

    // The plan assumes the gas of the one place left too, not of both.
    world.node.script_simulated_gas(vec![]);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let deployments = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|each| each["what"] == json!("create_deployments"))
        .unwrap();
    assert!(
        gas_of(deployments) < Step::CreateDeployments.expected_gas(Path::Direct, 2, 20),
        "{planned}"
    );
}

#[scenario]
async fn a_declaration_of_a_repeat_has_the_gas_of_the_replicas_left() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let deployments = world.market.deployments();
    // Only the primary's replica is declared: one declaration is left.
    world.xs3.script_replicas(
        1,
        vec![replica_at(
            deployments[0].dseq,
            "provider-a",
            ReplicaState::Voting,
        )],
    );

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    let declare = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|each| each["what"] == json!("declare_replicas"))
        .unwrap();
    assert!(
        gas_of(declare) < Step::DeclareReplicas.expected_gas(Path::Direct, 2, 20),
        "{planned}"
    );
}

#[scenario]
async fn an_out_of_funds_lease_of_another_buckets_deployment_is_none_of_this_buckets() {
    use aura_chain_sdk::aura::deployment::v1beta4::GroupSpec;
    use aura_chain_sdk::aura::market::v1::{Lease, LeaseId as MarketLeaseId, lease};

    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments();
    // Another bucket's deployment of the same hosting account, at a place this request has not,
    // whose lease ran out of funds.
    let other = held[0].dseq + 4096;
    world.market.add_deployment_of(
        &held[0].owner,
        other,
        9,
        x_router_s3::replica::deployment_hash(2),
        GroupSpec {
            name: "backup-9".to_owned(),
            ..held[0].group.clone()
        },
    );
    world.market.script_lease(Lease {
        id: Some(MarketLeaseId {
            owner: held[0].owner.clone(),
            dseq: other,
            gseq: 1,
            oseq: 1,
            provider: provider("provider-b"),
            bseq: 0,
        }),
        state: lease::State::InsufficientFunds as i32,
        ..Default::default()
    });
    let before = broadcast(&world);

    let again = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(again["unfinished"], json!(null), "{again}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_out_of_funds_lease_of_a_place_that_has_a_new_deployment_does_not_refuse_it() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    let market = world.market.clone();
    let (owner, dseq) = (held.owner.clone(), held.dseq);
    // The escrow of the primary's deployment runs out: its lease is closed for want of funds, and
    // then the deployment. A deployment of the same bucket and place has been made since, and the
    // replica of the old lease is gone.
    at_next_block(&world, 1, move |bank| {
        market.run_out_escrow(bank, &owner, dseq).unwrap();
    });
    world.xs3.script_replicas(1, vec![]);
    world.market.add_deployment_of(
        &held.owner,
        held.dseq + 4096,
        9,
        held.hash.clone(),
        held.group.clone(),
    );
    // The steps left cost ACT, which the hosting account holds.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 100_000_000),
            ],
        ),
    );

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["done"]["places"][0]["deployment"],
        json!("open"),
        "{planned}"
    );
}

#[scenario]
async fn a_price_that_moves_past_the_ceiling_on_a_repeat_is_still_swap_price_moved() {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    first_mb_stopped_after_the_create(&world, &unlock).await;
    oracle_moves(&world, 1, 1_000_000, 950_000);
    let before = broadcast(&world);

    let refused = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();

    // Nothing was broadcast for the swap: an error, not an answer.
    assert_eq!(refused.code, "swap_price_moved", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_primary_set_to_a_lease_the_request_does_not_place_is_a_step_done() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments();
    // A manager points the primary at a lease of none of the request's places.
    let elsewhere = lease_at(held[1].dseq + 4096, "provider-c");
    world
        .xs3
        .script_settings(1, |bucket| bucket.primary = Some(elsewhere.clone()));
    let before = broadcast(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let second = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(planned["transactions"], json!([]), "{planned}");
    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(broadcast(&world), before, "no update is sent");
    assert_eq!(world.xs3.bucket(1).unwrap().primary, Some(elsewhere));
}

// Step 13c, second fix round: a swap that stops after its broadcast, a grant of the steps left,
// the reads that straddle a block, the longest run, what a provider's close of a lease leaves
// (the group paused, the replica out), and a repeat right after a swap that did not settle.

/// The node, except that the read of what an account may spend is never answered once `silent`
/// says so: the node is down for that read, and for no other.
struct SpendableReadSilent {
    node: Rc<x_ports_substitute::SubstituteNode>,
    silent: Box<dyn Fn() -> bool>,
}

impl x_ports_substitute::SubstituteServer for SpendableReadSilent {
    fn answer(
        &self,
        call: &x_ports_substitute::network::ReceivedCall,
    ) -> x_ports_substitute::network::ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        if parsed["method"] == json!("abci_query")
            && parsed["params"]["path"] == json!(x_ports::chain::bank::SPENDABLE_BALANCE.path())
            && (self.silent)()
        {
            return x_ports_substitute::network::ServerAnswer::Silent;
        }

        self.node.answer(call)
    }
}

/// The read of the hosting account's balance fails once the swap of the repeat has taken its coins
/// and settled: the read after the settlement.
fn balance_fails_after_the_swap_settled(world: &ExampleWorld) {
    let account = account_of_hosting();
    let before = akt_of(world, &account);
    let taken = Rc::new(Cell::new(false));
    let marker = taken.clone();
    let watched = (world.node.clone(), account);
    world.node.on_end_block(move |_height, _bank| {
        let (node, account) = &watched;
        if node.account(account).is_some_and(|held| {
            held.balances
                .iter()
                .any(|(denom, amount)| denom == "uakt" && *amount < before)
        }) {
            marker.set(true);
        }
    });
    let bme = world.bme.clone();
    let rpc = world.networks()[0].rpc.clone();
    world.network.place(
        &rpc,
        Rc::new(SpendableReadSilent {
            node: world.node.clone(),
            silent: Box::new(move || taken.get() && bme.pending() == 0),
        }),
    );
}

#[scenario]
async fn a_swap_of_a_repeat_that_stops_after_its_broadcast_is_an_answer_whatever_stopped_it() {
    for (how, code) in [
        ("refused_in_its_block", "chain_refused"),
        ("result_unreadable", "node_answer_unreadable"),
        ("balance_unreadable", "request_timed_out"),
    ] {
        let (world, unlock) = stopped_after_the_create_needing_another_swap();
        let first = first_mb_stopped_after_the_create(&world, &unlock).await;
        match how {
            "refused_in_its_block" => {
                // Another transaction of the block takes the coins before the swap: the
                // simulation, at the last block, passes, and the block refuses it, with the fee
                // taken and the sequence of the key moved on.
                world
                    .bme
                    .spend_before_blocks_above(Some(world.node.height()));
            }
            "result_unreadable" => {
                world
                    .aura
                    .garble_hosted_response::<aura_chain_sdk::aura::bme::v1::MsgMintAct>()
                    .unwrap();
            }
            _ => balance_fails_after_the_swap_settled(&world),
        }
        let before = broadcast(&world);

        let second = make(&world, json!({"max_price": "10uact"}), "alice")
            .await
            .unwrap_or_else(|error| panic!("{how}: the bucket exists, so an answer: {error:?}"));

        assert_eq!(second["bucket"]["id"], first["bucket"]["id"], "{how}");
        assert_eq!(
            second["unfinished"]["code"],
            json!("replica_steps_interrupted"),
            "{how}: {second}"
        );
        assert_eq!(second["unfinished"]["completed_by"], repeating(), "{how}");
        assert_eq!(second["failure"]["code"], json!(code), "{how}: {second}");
        assert_eq!(second["replica_transactions"], json!([]), "{how}");
        assert_eq!(second["transaction"], json!(null), "{how}");
        assert_eq!(broadcast(&world) - before, 1, "{how}: the swap only");
    }
}

#[scenario]
async fn the_funds_refusal_of_a_repeat_names_what_the_repeat_pays() {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    first_mb_stopped_after_the_create(&world, &unlock).await;
    // The account holds no AKT to swap for the deployments and the reserves.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![("uakt".to_owned(), 1), ("uact".to_owned(), 1_000_000)],
        ),
    );

    let refused = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();

    assert_eq!(
        refused.code, "hosting_account_funds_insufficient",
        "{refused:?}"
    );
    assert!(
        refused.message.contains("the replicas' deposits"),
        "{refused:?}"
    );
    assert!(
        !refused.message.contains("bucket's deposit"),
        "a repeat makes no bucket: {refused:?}"
    );
}

#[scenario]
async fn a_repeat_asks_the_hosting_grant_only_for_the_types_of_the_steps_it_has_left() {
    use prost::Name;

    let alice = substitute_public_key("alice").address();
    let types = |without: &[String]| -> Vec<String> {
        inner_types()
            .as_array()
            .unwrap()
            .iter()
            .map(|each| each.as_str().unwrap().to_owned())
            .filter(|each| !without.contains(each))
            .collect()
    };
    let declare = aura_chain_sdk::aura::xs3::v1::MsgDeclareReplica::type_url();

    // The first run fails at the declarations: the create, the deployments and the leases are
    // made, and the declarations, the primary and the votes are left.
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    let (bob, mut request) = bob_of_acme(&world);
    request["backup"] = json!([format!("{}:sync", provider("provider-c"))]);
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, &types(&[]), None);
    let [deployments, lease_a, lease_b, declare_gas, _] = bounds_of_two(Path::Exec, Path::Direct);
    world.node.script_simulated_gas(vec![
        100_000,
        deployments,
        lease_a,
        lease_b,
        declare_gas + 1,
    ]);
    let first = make(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{first}"
    );

    // A grant of every type but the declaration is refused: the declarations are left.
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, &types(std::slice::from_ref(&declare)), None);
    let before = broadcast(&world);
    let planned = plan(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(planned["hosting"]["grant"], json!("missing"), "{planned}");
    assert_eq!(planned["hosting"]["lacking"], json!([declare]));
    let steps = planned["plan"]["steps"].as_array().unwrap();
    assert!(
        steps
            .iter()
            .any(|step| step.as_str().unwrap().starts_with("FIRST")),
        "the plan says the grant comes first: {planned}"
    );
    let refused = make(&world, request.clone(), "bob").await.unwrap_err();
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert_eq!(broadcast(&world), before, "nothing was signed");

    // A grant of the declaration alone is enough: no other step is left.
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, std::slice::from_ref(&declare), None);
    let planned = plan(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(planned["hosting"]["grant"], json!("present"), "{planned}");
    assert_eq!(planned["hosting"]["lacking"], json!([]));
    let provider_c = substitute_public_key("provider-c").address();
    world.xs3.script_confirmation(&provider_c, Some(1));
    let made = make(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(sent(&world, &made), ["declare", "update"]);
    // Nothing of the hosting account is left: a grant that lists no type of a step left is no
    // missing grant.
    world.node.set_hosting_exec_grant(
        &alice,
        &bob,
        &[aura_chain_sdk::aura::xs3::v1::MsgCreateBucket::type_url()],
        None,
    );
    let finished = plan(&world, request, "bob").await.unwrap();
    assert_eq!(finished["hosting"]["grant"], json!("present"), "{finished}");
    assert_eq!(finished["hosting"]["lacking"], json!([]));

    // A lease left asks for the lease and the close, and not for the declaration.
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    let (bob, mut request) = bob_of_acme(&world);
    request["backup"] = json!([format!("{}:sync", provider("provider-c"))]);
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, &types(&[]), None);
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a + 1]);
    let first = make(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{first}"
    );
    world
        .node
        .set_hosting_exec_grant(&alice, &bob, std::slice::from_ref(&declare), None);
    let planned = plan(&world, request.clone(), "bob").await.unwrap();
    assert_eq!(planned["hosting"]["grant"], json!("missing"), "{planned}");
    assert_eq!(
        planned["hosting"]["lacking"],
        json!([
            "/aura.market.v1beta5.MsgCreateLease",
            "/aura.deployment.v1beta4.MsgCloseDeployment"
        ])
    );
    let refused = make(&world, request, "bob").await.unwrap_err();
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert!(
        !refused.message.contains("MsgDeclareReplica"),
        "{refused:?}"
    );
    assert!(!refused.message.contains("MsgCreateBucket"), "{refused:?}");
}

#[scenario]
async fn an_out_of_funds_lease_that_the_reads_of_a_repeat_straddle_is_replica_lease_unusable() {
    use aura_chain_sdk::aura::market::v1::{Lease, LeaseId as MarketLeaseId, lease};
    use aura_chain_sdk::aura::market::v1beta5::{QueryLeaseResponse, QueryLeasesResponse};

    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    // The read of the active deployments is answered before the block in which the escrow of the
    // primary runs out, so it lists the deployment; the read of its leases of every state, before
    // that block too, finds none; the read of the leases out of funds, after it, finds the lease
    // of that very deployment. The place has no other deployment, so the lease is its own.
    let id = MarketLeaseId {
        owner: held.owner.clone(),
        dseq: held.dseq,
        gseq: 1,
        oseq: 1,
        provider: provider("provider-a"),
        bseq: 0,
    };
    world
        .node
        .answer_query(x_ports::chain::market::LEASES, move |request| {
            let out_of_funds = request
                .filters
                .as_ref()
                .is_some_and(|filters| filters.state == "insufficient_funds");
            let leases = if out_of_funds {
                vec![QueryLeaseResponse {
                    lease: Some(Lease {
                        id: Some(id.clone()),
                        state: lease::State::InsufficientFunds as i32,
                        ..Default::default()
                    }),
                    escrow_payment: None,
                }]
            } else {
                Vec::new()
            };

            Ok(QueryLeasesResponse {
                leases,
                pagination: Some(Default::default()),
            })
        });

    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "replica_lease_unusable", "{refused:?}");
    assert!(refused.message.contains("primary"), "{refused:?}");
}

#[scenario]
async fn an_out_of_funds_lease_of_another_bucket_is_not_looked_up_among_the_closed_deployments_of_this_one()
 {
    use aura_chain_sdk::aura::deployment::v1beta4::GroupSpec;
    use aura_chain_sdk::aura::market::v1::{Lease, LeaseId as MarketLeaseId, lease};

    // The primary never bid: its deployment is closed, and the place has none active.
    let world = stopped_for_want_of_the_primarys_bid().await;
    let held = world.market.deployments();
    let other = held[0].dseq + 4096;
    world.market.add_deployment_of(
        &held[0].owner,
        other,
        9,
        x_router_s3::replica::deployment_hash(2),
        GroupSpec {
            name: "backup-9".to_owned(),
            ..held[0].group.clone()
        },
    );
    world.market.script_lease(Lease {
        id: Some(MarketLeaseId {
            owner: held[0].owner.clone(),
            dseq: other,
            gseq: 1,
            oseq: 1,
            provider: provider("provider-b"),
            bseq: 0,
        }),
        state: lease::State::InsufficientFunds as i32,
        ..Default::default()
    });

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["done"]["places"][0]["deployment"],
        json!("none"),
        "{planned}"
    );
}

#[scenario]
async fn a_lease_the_chain_answers_without_its_identifier_is_node_answer_unreadable() {
    use aura_chain_sdk::aura::market::v1::{Lease, lease};
    use aura_chain_sdk::aura::market::v1beta5::{QueryLeaseResponse, QueryLeasesResponse};

    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    // The chain answers a lease out of funds that has no identifier: there is no deployment to
    // look it up at, and a sequence of 0 would look at every deployment of the account.
    world
        .node
        .answer_query(x_ports::chain::market::LEASES, |request| {
            let leases = if request
                .filters
                .as_ref()
                .is_some_and(|filters| filters.state == "insufficient_funds")
            {
                vec![QueryLeaseResponse {
                    lease: Some(Lease {
                        state: lease::State::InsufficientFunds as i32,
                        ..Default::default()
                    }),
                    escrow_payment: None,
                }]
            } else {
                Vec::new()
            };

            Ok(QueryLeasesResponse {
                leases,
                pagination: Some(Default::default()),
            })
        });

    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
}

#[scenario]
async fn the_deployments_of_the_leases_out_of_funds_are_looked_up_once_each() {
    use aura_chain_sdk::aura::deployment::v1beta4::GroupSpec;
    use aura_chain_sdk::aura::market::v1::{Lease, LeaseId as MarketLeaseId, lease};

    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments();
    // Another bucket's deployment of the hosting account, whose leases ran out of funds.
    let other = held[0].dseq + 4096;
    world.market.add_deployment_of(
        &held[0].owner,
        other,
        9,
        x_router_s3::replica::deployment_hash(2),
        GroupSpec {
            name: "backup-9".to_owned(),
            ..held[0].group.clone()
        },
    );
    let lease_of = |label: &str| Lease {
        id: Some(MarketLeaseId {
            owner: held[0].owner.clone(),
            dseq: other,
            gseq: 1,
            oseq: 1,
            provider: provider(label),
            bseq: 0,
        }),
        state: lease::State::InsufficientFunds as i32,
        ..Default::default()
    };
    let deployment_reads = |world: &ExampleWorld| {
        world
            .network
            .calls()
            .iter()
            .filter(|call| {
                String::from_utf8_lossy(&call.body)
                    .contains("aura.deployment.v1beta4.Query/Deployments")
            })
            .count()
    };
    world.market.script_lease(lease_of("provider-b"));
    let start = deployment_reads(&world);
    plan(&world, json!({}), "alice").await.unwrap();
    let one_lease = deployment_reads(&world) - start;

    world.market.script_lease(lease_of("provider-c"));
    let start = deployment_reads(&world);
    plan(&world, json!({}), "alice").await.unwrap();
    let two_leases = deployment_reads(&world) - start;

    assert_eq!(two_leases, one_lease, "the deployment is looked up once");
}

#[scenario]
async fn the_longest_run_of_a_repeat_counts_the_bids_it_waits_for_and_the_collision_of_its_batch() {
    let limits = x_ports::chain::ChainLimits::default();
    let block = limits.block_wait.as_secs();
    let waits = limits.bid_wait.as_secs() + limits.vote_wait.as_secs();

    // Open deployments with no lease, and nothing to deploy: the leases of two places, the
    // declarations and the update, and the waits for the bids and the votes.
    let world = ExampleWorld::without_buckets();
    let [deployments, lease_a, ..] = bounds_of_two(Path::Direct, Path::Direct);
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a + 1]);
    let first = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        first["unfinished"]["code"],
        json!("replica_steps_interrupted")
    );
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        planned["longest_run_seconds"],
        json!(4 * block + waits),
        "{planned}"
    );

    // Deployments to make, and the bucket made already: the batch, the wait for a block above a
    // collision of it, two leases, the declarations and the update.
    let world = ExampleWorld::without_buckets();
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    let armed = Rc::new(Cell::new(true));
    let unlock = armed.clone();
    world.node.on_end_block(move |_height, _bank| {
        if armed.get() && xs3.bucket(1).is_some() {
            node.set_status_failing(true);
        }
    });
    let first = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(first["replicas"], json!([]));
    unlock.set(false);
    world.node.set_status_failing(false);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        planned["longest_run_seconds"],
        json!(6 * block + waits),
        "{planned}"
    );
}

#[scenario]
async fn a_repeat_of_an_unfinished_bucket_whose_place_is_another_quota_is_refused_at_a_backup_too()
{
    // The primary never bids: its deployment is closed, and the only deployment the chain holds
    // is the backup's, whose group has the quota and the price of the first request.
    for (changes, field) in [
        (json!({"quota": "20GiB"}), "quota"),
        (json!({"max_price": "9uact"}), "max_price"),
    ] {
        let world = stopped_for_want_of_the_primarys_bid().await;
        let before = broadcast(&world);

        for refused in [
            plan(&world, changes.clone(), "alice").await.unwrap_err(),
            make(&world, changes.clone(), "alice").await.unwrap_err(),
        ] {
            assert_eq!(
                refused.code, "bucket_settings_differ",
                "{field}: {refused:?}"
            );
            assert!(refused.message.contains(field), "{field}: {refused:?}");
            assert!(refused.message.contains("backup-1"), "{field}: {refused:?}");
        }
        assert_eq!(broadcast(&world), before, "nothing was signed");
    }
}

#[scenario]
async fn a_request_without_backups_over_a_bucket_with_one_is_bucket_placement_differs() {
    // With the backup's replica declared, and with only its deployment and lease, whose place the
    // request has not either.
    for declared in [true, false] {
        let world = if declared {
            let world = ExampleWorld::without_buckets();
            make(&world, json!({}), "alice").await.unwrap();
            world
        } else {
            stopped_for_want_of_the_primarys_bid().await
        };
        let before = broadcast(&world);

        for refused in [
            plan(&world, json!({"no_backups": true}), "alice")
                .await
                .unwrap_err(),
            make(&world, json!({"no_backups": true}), "alice")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(
                refused.code, "bucket_placement_differs",
                "declared {declared}: {refused:?}"
            );
            assert!(refused.message.contains("backup-1"), "{refused:?}");
        }
        assert_eq!(broadcast(&world), before, "nothing was signed");
    }
}

/// The provider of the lease at the deployment `dseq` closes it, as a provider does: it starts the
/// reclamation of the lease and, once the window has passed, closes the bid. The chain closes the
/// lease, the bid and the order and pauses the group of the deployment (`OnBidClosed`), which
/// stays active with no order for a provider to bid on.
fn provider_closes_the_lease_of(world: &ExampleWorld, dseq: u64) {
    let provider = lease_provider_of(world, dseq);
    let owner = hosting_owner();
    let market = world.market.clone();
    let (who, whose) = (provider.clone(), owner.clone());
    at_next_block(world, 1, move |bank| {
        market.start_reclaim(bank, &who, &whose, dseq).unwrap();
    });
    let market = world.market.clone();
    at_next_block(world, 7 * 24 * 3600 + 10, move |bank| {
        market.withdraw_bid(bank, &provider, &owner, dseq).unwrap();
    });
}

/// The hosting account holds ACT and AKT to spare, so that the steps of a repeat need no swap.
fn hosting_with_funds_to_spare(world: &ExampleWorld) {
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 100_000_000),
            ],
        ),
    );
}

#[scenario]
async fn a_group_the_provider_paused_is_a_deployment_to_close_and_make_again_in_the_plan() {
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);
    let world = ExampleWorld::without_buckets();
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a, lease_b, declare + 1]);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    let places = &planned["done"]["places"];
    assert_eq!(places[0]["deployment"], json!("paused"), "{planned}");
    assert_eq!(places[0]["dseq"], json!(held.dseq.to_string()));
    assert_eq!(places[0]["provider"], json!(null));
    assert_eq!(places[1]["deployment"], json!("leased"));
    let kinds: Vec<_> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| {
            (
                each["what"].as_str().unwrap(),
                each["replica"].clone(),
                each["conditional"].clone(),
            )
        })
        .collect();
    assert_eq!(
        kinds[..2],
        [
            ("close_deployment", json!(0), json!(false)),
            ("create_deployments", json!(null), json!(false)),
        ],
        "{kinds:?}"
    );
    // A bid is waited for at the new deployment, and the old lease is not a lease to wait on.
    assert!(
        kinds.contains(&("create_lease", json!(0), json!(false))),
        "{kinds:?}"
    );

    // The close, the batch and the wait for a block above a collision of it, the lease, the
    // declarations and the update, and the waits for the bids and the votes.
    let limits = x_ports::chain::ChainLimits::default();
    assert_eq!(
        planned["longest_run_seconds"],
        json!(
            6 * limits.block_wait.as_secs()
                + limits.bid_wait.as_secs()
                + limits.vote_wait.as_secs()
        ),
        "{planned}"
    );
    // The key pays the fee of the close too, which is not the close of a deployment that got no
    // bid: that one counts only when it is sent in place of a lease.
    let fee = |what: &str| -> u128 {
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|each| each["what"] == json!(what))
            .map(|each| amount_of(&each["fee"]))
            .max()
            .unwrap_or(0)
    };
    let total = fee("create_deployments")
        + fee("close_deployment")
        + fee("create_lease").max(fee("close_deployment"))
        + fee("declare_replicas")
        + fee("update_bucket");
    let alice = substitute_public_key("alice").address();
    let mut account = world.node.account(&alice).unwrap();
    account.balances = vec![("uakt".to_owned(), total - 1)];
    world.node.set_account(&alice, account);
    let refused = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "signer_funds_insufficient", "{refused:?}");
    assert!(
        refused.message.contains(&format!("{total} uakt")),
        "{refused:?}"
    );
}

#[scenario]
async fn the_ledger_is_read_only_when_the_hosting_account_lacks_what_the_steps_take() {
    let ledger_reads = |world: &ExampleWorld| {
        world
            .network
            .calls()
            .iter()
            .filter(|call| {
                String::from_utf8_lossy(&call.body).contains("aura.bme.v1.Query/LedgerRecords")
            })
            .count()
    };
    // The account holds what the steps take: no swap waits that matters.
    let world = ExampleWorld::without_buckets();
    plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(ledger_reads(&world), 0);

    // The account lacks ACT: the ledger is read for the swaps that wait.
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    plan(&world, json!({}), "alice").await.unwrap();
    assert!(ledger_reads(&world) > 0);
}

#[scenario]
async fn a_repeat_closes_the_deployment_the_provider_paused_and_makes_the_place_again() {
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);
    // Without a replica declared at the lease, and with one: at term 0 the chain's hook of the
    // closed lease takes the replica out and pays its reserve back.
    for declared in [false, true] {
        let world = ExampleWorld::without_buckets();
        if !declared {
            world.node.script_simulated_gas(vec![
                100_000,
                deployments,
                lease_a,
                lease_b,
                declare + 1,
            ]);
        }
        let first = make(&world, json!({}), "alice").await.unwrap();
        assert_eq!(first["unfinished"] == json!(null), declared, "{first}");
        let held = world.market.deployments()[0].clone();
        provider_closes_the_lease_of(&world, held.dseq);
        hosting_with_funds_to_spare(&world);
        let before = broadcast(&world);

        let second = make(&world, json!({}), "alice").await.unwrap();

        let which = format!("declared {declared}: {second}");
        assert_eq!(
            sent(&world, &second),
            ["close", "deploy", "lease", "declare", "update"],
            "{which}"
        );
        assert_eq!(broadcast(&world) - before, 5, "{which}");
        assert_eq!(second["unfinished"], json!(null), "{which}");
        assert_eq!(second["failure"], json!(null), "{which}");
        assert_eq!(second["missing_bids"], json!([]), "{which}");
        let all = world.market.deployments();
        assert_eq!(all.len(), 3, "the new deployment of the place: {which}");
        assert!(!all[0].open, "the paused deployment is closed: {which}");
        assert_eq!(
            second["replicas"][0]["dseq"],
            json!(all[2].dseq.to_string()),
            "{which}"
        );
        assert_eq!(second["replicas"][0]["primary"], json!(true), "{which}");
        assert_eq!(second["replicas"][0]["replica_state"], json!("voting"));
        assert_eq!(
            second["replicas"][1]["dseq"],
            json!(all[1].dseq.to_string())
        );

        // The place is whole again: a further repeat sends nothing.
        let before = broadcast(&world);
        let third = make(&world, json!({}), "alice").await.unwrap();
        assert_eq!(broadcast(&world), before, "{which}");
        assert_eq!(third["unfinished"], json!(null), "{which}");
    }
}

#[scenario]
async fn a_lease_the_provider_closed_under_a_retained_replica_is_replica_lease_unusable_naming_its_place()
 {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    // The bucket has had a leader: the replica of a lease that closes stays, RETAINED.
    world.xs3.script_settings(1, |bucket| bucket.term = 2);
    let held = world.market.deployments()[1].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary.unwrap().dseq,
        world.market.deployments()[0].dseq,
        "the primary is the other place's lease"
    );
    let before = broadcast(&world);

    for refused in [
        plan(&world, json!({}), "alice").await.unwrap_err(),
        make(&world, json!({}), "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "replica_lease_unusable", "{refused:?}");
        assert!(refused.message.contains("backup-1"), "{refused:?}");
        assert!(
            refused.message.contains("x s3 bucket replace"),
            "{refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before, "nothing was signed");
}

/// A first `mb` whose swap is taken by a block and does not settle, then a world whose blocks
/// come with time.
async fn first_mb_whose_swap_did_not_settle() -> (ExampleWorld, u128) {
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let first = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(first.code, "swap_not_settled", "{first:?}");
    assert_eq!(world.bme.pending(), 1);
    let burned = 100_000_000 - akt_of(&world, &account_of_hosting());
    assert_eq!(burned, least_burn(20_000_000, 1_000_000));

    (world, burned)
}

#[scenario]
async fn a_repeat_right_after_an_unsettled_swap_sends_no_second_swap_and_finishes_after_it_settles()
{
    let (world, burned) = first_mb_whose_swap_did_not_settle().await;
    world.node.set_blocks_with_time(true);
    let before = broadcast(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    // The plan shows the swap that waits, counts its ACT as incoming and swaps nothing.
    let pending = planned["funding"]["pending_swaps"].as_array().unwrap();
    assert_eq!(pending.len(), 1, "{planned}");
    assert_eq!(amount_of(&pending[0]["burn"]), burned);
    let incoming = received_of(burned, 1_000_000);
    assert_eq!(pending[0]["act_incoming"], json!(incoming.to_string()));
    assert_eq!(
        planned["funding"]["act_incoming"],
        json!(incoming.to_string())
    );
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
    assert!(
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|each| each["what"] != json!("swap")),
        "{planned}"
    );
    let limits = x_ports::chain::ChainLimits::default();
    let fresh = plan(&ExampleWorld::without_buckets(), json!({}), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["longest_run_seconds"].as_u64().unwrap()
            - fresh["longest_run_seconds"].as_u64().unwrap(),
        limits.swap_wait.as_secs(),
        "the wait for the swap that is pending is part of the longest run"
    );

    let second = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(second["swap"], json!(null), "no swap of its own");
    assert_eq!(
        sent(&world, &second),
        ["create", "deploy", "lease", "lease", "declare", "update"]
    );
    assert_eq!(broadcast(&world) - before, 6, "no second swap was sent");
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(
        akt_of(&world, &account_of_hosting()),
        100_000_000 - burned,
        "the AKT was burned once"
    );
    assert!(world.xs3.bucket(1).is_some());
}

#[scenario]
async fn a_repeat_whose_pending_swap_was_cancelled_swaps_exactly_what_is_missing() {
    let (world, burned) = first_mb_whose_swap_did_not_settle().await;
    // The module's minimum rises and the epoch comes: the chain cancels the swap, and the coins
    // go back to the hosting account.
    world.bme.set_min_mint(u128::MAX);
    for _ in 0..12 {
        let at = world.node.block_time();
        world.node.commit_block_at(UnixTime {
            seconds: at.seconds + 1,
            nanoseconds: at.nanoseconds,
        });
    }
    world.bme.set_min_mint(10_000_000);
    assert_eq!(world.bme.pending(), 0);
    assert_eq!(akt_of(&world, &account_of_hosting()), 100_000_000);
    world.node.set_blocks_with_time(true);

    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(planned["funding"]["pending_swaps"], json!([]), "{planned}");
    assert_eq!(planned["funding"]["act_incoming"], json!("0"));
    let second = make(&world, json!({}), "alice").await.unwrap();

    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_eq!(
        amount_of(&second["swap"]["amount"]),
        least_burn(20_000_000, 1_000_000),
        "exactly the shortfall, as the first swap was sized"
    );
    assert_eq!(amount_of(&second["swap"]["amount"]), burned);
    assert_eq!(
        sent(&world, &second),
        [
            "swap", "create", "deploy", "lease", "lease", "declare", "update"
        ]
    );
}

#[scenario]
async fn a_pending_swap_that_the_chain_cancels_or_cuts_short_while_the_repeat_waits_ends_it() {
    for how in ["cancelled", "fell_short"] {
        let (world, burned) = first_mb_whose_swap_did_not_settle().await;
        world.node.set_blocks_with_time(true);
        let bme = world.bme.clone();
        world.node.on_end_block(move |_height, _bank| {
            if bme.pending() > 0 {
                match how {
                    "cancelled" => bme.set_min_mint(u128::MAX),
                    _ => bme.set_akt_price(900_000),
                }
            }
        });
        let before = broadcast(&world);

        let refused = make(&world, json!({}), "alice").await.unwrap_err();

        let code = if how == "cancelled" {
            "swap_cancelled"
        } else {
            "swap_fell_short"
        };
        assert_eq!(refused.code, code, "{how}: {refused:?}");
        assert_eq!(broadcast(&world), before, "{how}: nothing was sent");
        assert!(world.xs3.bucket(1).is_none(), "{how}: no bucket was made");
        if how == "cancelled" {
            assert!(
                refused.message.contains(&format!("{burned} uakt")),
                "{refused:?}"
            );
            assert_eq!(akt_of(&world, &account_of_hosting()), 100_000_000);
        }
    }
}

// `rb` and `bucket update` (step 14a, x-spec X-48, XS-39, XS-79, XS-9).

fn managed_call(operation: &str, request: Value, key: &str) -> CallOptions {
    CallOptions {
        person: PersonAtHost {
            show_who_acts: None,
            consent: Consent::GivenInAdvance,
        },
        ..call(operation, request, Some(key))
    }
}

async fn rb_plan(world: &ExampleWorld, key: &str) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call(
            "s3.query.rb",
            json!({"bucket": "xs3://logs.acme"}),
            Some(key),
        ))
        .await
}

async fn rb(world: &ExampleWorld, key: &str) -> Result<Value, korea_core::neutral::CallError> {
    rb_of(world, "xs3://logs.acme", key).await
}

async fn rb_of(
    world: &ExampleWorld,
    target: &str,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call(
            "s3.command.rb",
            json!({"bucket": target}),
            key,
        ))
        .await
}

fn update_request(changes: Value) -> Value {
    let mut request = json!({"bucket": "xs3://logs.acme"});
    for (field, value) in changes.as_object().unwrap() {
        request[field] = value.clone();
    }

    request
}

async fn update_plan(
    world: &ExampleWorld,
    changes: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call(
            "s3.bucket.query.update",
            update_request(changes),
            Some(key),
        ))
        .await
}

async fn update(
    world: &ExampleWorld,
    changes: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call(
            "s3.bucket.command.update",
            update_request(changes),
            key,
        ))
        .await
}

/// The world after a whole `mb` of `logs.acme`: the bucket 1 with two voting replicas.
async fn world_with_logs() -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");

    world
}

fn fixed_settings(world: &ExampleWorld) {
    use aura_chain_sdk::aura::xs3::v1::{ExpiryRule, Retention};

    world.xs3.script_settings(1, |bucket| {
        bucket.retention = Some(Retention {
            noncurrent_versions: 3,
            noncurrent_days: 9,
        });
        bucket.append_only_prefixes = vec!["logs/".to_owned()];
        bucket.expiry = vec![ExpiryRule {
            prefix: "tmp/".to_owned(),
            days: 4,
        }];
        bucket.notification_prefixes = vec!["events/".to_owned()];
    });
}

#[scenario]
async fn an_expiry_rule_of_runs_under_8_days_is_expiry_too_short_before_anything_is_signed() {
    let world = world_with_logs().await;
    let before = broadcast(&world);

    for refused in [
        update_plan(&world, json!({"expiry": ["runs/:7"]}), "alice")
            .await
            .unwrap_err(),
        update(&world, json!({"expiry": ["tmp/:3", "runs/:7"]}), "alice")
            .await
            .unwrap_err(),
        // Every rule under `runs/` is held to it, not only the rule of the prefix itself.
        update(&world, json!({"expiry": ["runs/x/:7"]}), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "expiry_too_short", "{refused:?}");
    }
    // A rule that only resembles the prefix is none of its business.
    update(&world, json!({"expiry": ["runs-old/:2"]}), "alice")
        .await
        .unwrap();
    assert_eq!(
        broadcast(&world),
        before + 1,
        "only the rule of runs-old/ was sent"
    );

    let updated = update(&world, json!({"expiry": ["runs/:8", "runs/x/:9"]}), "alice")
        .await
        .unwrap();
    assert_eq!(
        updated["settings"]["expiry"],
        json!([{"prefix": "runs/", "days": 8}, {"prefix": "runs/x/", "days": 9}])
    );
    assert_eq!(
        world.xs3.bucket(1).unwrap().expiry[0].days,
        8,
        "the chain holds the rule"
    );
}

#[scenario]
async fn an_update_keeps_every_setting_it_is_not_given_and_the_primary() {
    let world = world_with_logs().await;
    fixed_settings(&world);
    let primary = world.xs3.bucket(1).unwrap().primary;
    assert!(primary.as_ref().is_some_and(|lease| lease.dseq > 0));

    let planned = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["changes"],
        json!([{"field": "noncurrent_days", "from": "9", "to": "5"}]),
        "{planned}"
    );
    let updated = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();

    let held = world.xs3.bucket(1).unwrap();
    assert_eq!(
        held.retention,
        Some(aura_chain_sdk::aura::xs3::v1::Retention {
            noncurrent_versions: 3,
            noncurrent_days: 5
        })
    );
    assert_eq!(held.append_only_prefixes, ["logs/"]);
    assert_eq!(held.expiry.len(), 1);
    assert_eq!(held.notification_prefixes, ["events/"]);
    assert_eq!(held.min_copies, 1);
    assert_eq!(held.primary, primary, "the primary stays");
    assert_eq!(
        updated["settings"]["retention"]["noncurrent_days"],
        json!(5)
    );
    assert_eq!(updated["failure"], json!(null));
}

#[scenario]
async fn an_update_that_gives_nothing_or_what_the_chain_refuses_is_refused_before_anything_is_signed()
 {
    let world = world_with_logs().await;
    let before = broadcast(&world);
    let refused = |changes: Value, code: &'static str| {
        let world = &world;
        async move {
            let error = update(world, changes, "alice").await.unwrap_err();
            assert_eq!(error.code, code, "{error:?}");
        }
    };

    refused(json!({}), "nothing_to_update").await;
    refused(json!({"expiry": ["runs"]}), "expiry_invalid").await;
    refused(json!({"expiry": ["tmp/:x"]}), "expiry_invalid").await;
    refused(json!({"expiry": ["tmp/:0"]}), "settings_invalid").await;
    refused(
        json!({"expiry": ["tmp"]})
            .as_object()
            .map(|_| json!({"expiry": ["tmp:3"]}))
            .unwrap(),
        "settings_invalid",
    )
    .await;
    refused(json!({"min_copies": 3}), "settings_invalid").await;
    refused(json!({"noncurrent_versions": 10001}), "settings_invalid").await;
    refused(
        json!({"append_only_prefix": ["a/"], "expiry": ["a/b/:3"]}),
        "settings_invalid",
    )
    .await;
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_prefix_the_format_refuses_or_a_prefix_twice_is_refused_before_anything_is_signed() {
    let world = world_with_logs().await;
    let before = broadcast(&world);
    let long_notification = format!("{}/", "n".repeat(1013));
    let cases = [
        (
            "a dot-dot segment of append-only",
            json!({"append_only_prefix": ["a/../"]}),
            "append_only_prefixes",
        ),
        (
            "a dot segment of notification",
            json!({"notification_prefix": ["a/./b/"]}),
            "notification_prefixes",
        ),
        (
            "a dot-dot segment of expiry",
            json!({"expiry": ["a/../:3"]}),
            "expiry",
        ),
        (
            "a control character of expiry",
            json!({"expiry": ["a\u{1}b/:3"]}),
            "expiry",
        ),
        (
            "a DEL of append-only",
            json!({"append_only_prefix": ["a\u{7f}/"]}),
            "append_only_prefixes",
        ),
        (
            "a notification prefix of 1014 bytes",
            json!({"notification_prefix": [long_notification]}),
            "notification_prefixes",
        ),
        (
            "a notification prefix twice",
            json!({"notification_prefix": ["e/", "e/"]}),
            "notification_prefixes",
        ),
        (
            "an append-only prefix twice",
            json!({"append_only_prefix": ["l/", "l/"]}),
            "append_only_prefixes",
        ),
        (
            "an expiry prefix twice",
            json!({"expiry": ["t/:3", "t/:4"]}),
            "expiry",
        ),
    ];
    for (what, changes, field) in cases {
        let refused = update(&world, changes, "alice").await.unwrap_err();
        assert_eq!(refused.code, "settings_invalid", "{what}: {refused:?}");
        assert!(refused.message.contains(field), "{what}: {refused:?}");
        // The rule broken, in the words of `x`, not the keeper's.
        let rule = if what.contains("twice") {
            "is repeated"
        } else {
            "must have 1 to"
        };
        assert!(refused.message.contains(rule), "{what}: {refused:?}");
        assert!(
            refused.message.contains("nothing was signed"),
            "{what}: {refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn raising_min_copies_from_1_to_2_says_the_guarantee_covers_the_writes_after_30_seconds() {
    let world = world_with_logs().await;

    let planned = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();

    assert_eq!(
        planned["changes"],
        json!([{"field": "min_copies", "from": "1", "to": "2"}])
    );
    let warnings = planned["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{planned}");
    assert_eq!(warnings[0]["code"], json!("min_copies_raised"));
    assert!(
        warnings[0]["text"].as_str().unwrap().contains("30 seconds"),
        "{planned}"
    );
}

#[scenario]
async fn lowering_min_copies_from_2_to_1_warns_of_recovered_writes_and_nothing_else_does() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.min_copies = 2);

    let lowered = update_plan(&world, json!({"min_copies": 1}), "alice")
        .await
        .unwrap();

    let warnings = lowered["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{lowered}");
    assert_eq!(warnings[0]["code"], json!("min_copies_lowered"));
    let text = warnings[0]["text"].as_str().unwrap();
    assert!(text.contains(".xs3-recovered/"), "{lowered}");
    assert!(text.contains("change of leader"), "{lowered}");
    assert!(text.contains("restore by the manager"), "{lowered}");

    // Raised, it shows the XS-9 note and not this one.
    world.xs3.script_settings(1, |bucket| bucket.min_copies = 1);
    let raised = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();
    let codes: Vec<_> = raised["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].clone())
        .collect();
    assert_eq!(codes, [json!("min_copies_raised")]);

    // Unchanged, it shows neither.
    let same = update_plan(
        &world,
        json!({"min_copies": 1, "noncurrent_days": 5}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(same["warnings"], json!([]), "{same}");
}

#[scenario]
async fn min_copies_that_would_leave_a_bucket_with_a_leader_without_a_leading_replica_is_refused() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    // Both replicas vote in the mode sync, so two copies keep a leader.
    update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();
    world.xs3.script_replicas(1, vec![]);
    let before = broadcast(&world);

    let refused = update(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_would_be_read_only", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_update_signer_is_the_active_key_of_the_buckets_identity_itself_or_by_its_grant() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    let update_url = aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url();
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &update_url,
        None,
    );
    make(
        &world,
        json!({"identity": "acme/bob", "primary": provider("provider-a")}),
        "alice",
    )
    .await
    .unwrap();

    // `alice` holds the grant of `bob`'s `MsgUpdateBucket`, and so sends it inside her `MsgExec`.
    let planned = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "grant"})
    );
    update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    assert_eq!(
        world
            .xs3
            .bucket(1)
            .unwrap()
            .retention
            .unwrap()
            .noncurrent_days,
        5
    );

    // `bob` himself sends it directly.
    let planned = update_plan(&world, json!({"noncurrent_days": 6}), "bob")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "direct"})
    );

    // A key with no grant of it is refused before anything is signed: `bob` has none for a bucket
    // of `acme`'s own identity.
    let world = ExampleWorld::without_buckets();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    make(&world, json!({}), "alice").await.unwrap();
    let before = broadcast(&world);
    let refused = update(&world, json!({"noncurrent_days": 7}), "bob")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_update_of_a_bucket_of_another_organization_is_refused() {
    let world = world_with_logs().await;
    world
        .xs3
        .script_settings(1, |bucket| bucket.identity_id = 2);
    let before = broadcast(&world);

    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_organization_mismatch", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_update_over_the_gas_the_plan_assumed_is_refused_and_signs_nothing() {
    let world = world_with_logs().await;
    let before = broadcast(&world);
    world.node.script_simulated_gas(vec![90_000_000]);

    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn rb_deletes_the_bucket_and_closes_every_replicas_deployment_in_one_hosting_exec() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let (uact, uakt) = (hosting_holds(&world, "uact"), hosting_holds(&world, "uakt"));
    let providers = ["provider-a", "provider-b", "provider-c", "provider-d"];
    let held_by = |world: &ExampleWorld, label: &str| {
        world
            .node
            .account(&substitute_public_key(label).address())
            .and_then(|account| {
                account
                    .balances
                    .iter()
                    .find(|(denom, _)| denom == "uact")
                    .map(|(_, amount)| *amount)
            })
            .unwrap_or(0)
    };
    let providers_before = providers.map(|label| held_by(&world, label));
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
    let before = broadcast(&world);
    let close = aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment::type_url();
    let delete = aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket::type_url();

    let removed = rb(&world, "alice").await.unwrap();

    assert_eq!(removed["failure"], json!(null), "{removed}");
    assert_eq!(removed["unfinished"], json!(null));
    assert_eq!(removed["state"], json!("destroyed"));
    assert_eq!(
        broadcast(&world),
        before + 2,
        "the delete and one hosting exec"
    );
    assert_eq!(removed["closed"].as_array().unwrap().len(), 2);
    // The one hosting exec carries both closes, and the delete none: it is simulated before the
    // delete, which it is valid against, and again before it is signed.
    let with_closes = simulations_with(&world, &close, &[close.clone(), delete.clone()]);
    assert_eq!(with_closes, [[close.clone()], [close.clone()]]);
    assert!(world.market.deployments().iter().all(|held| !held.open));
    assert!(world.xs3.bucket(1).unwrap().destroyed);
    // The deposits and the reserves of the bucket without a leader came back, less what the leases
    // drew until the close: each lease's price a block for the blocks between its creation and
    // its close, which its provider got, to the uact. The name is free.
    let mut drawn_in_all = 0;
    let leases = world.market.leases();
    assert_eq!(leases.len(), 2);
    for lease in &leases {
        let price: u128 = lease.price.as_ref().unwrap().amount.parse().unwrap();
        let blocks = u128::try_from(lease.closed_on - lease.created_at).unwrap();
        assert!(blocks > 0, "{lease:?}");
        let drawn = price / 1_000_000_000_000_000_000 * blocks;
        let label = providers
            .iter()
            .find(|label| {
                substitute_public_key(label).address().to_string()
                    == lease.id.as_ref().unwrap().provider
            })
            .unwrap();
        let index = providers.iter().position(|each| each == label).unwrap();
        assert_eq!(
            held_by(&world, label) - providers_before[index],
            drawn,
            "{label} got what its lease drew"
        );
        drawn_in_all += drawn;
    }
    assert_eq!(uact - hosting_holds(&world, "uact"), drawn_in_all);
    assert_eq!(hosting_holds(&world, "uakt"), uakt);
    assert!(
        flow_on(&world)
            .call(bucket_call("show", "logs.acme"))
            .await
            .is_err(),
        "no bucket carries the name"
    );
}

#[scenario]
async fn the_plan_of_rb_tells_where_the_reserves_and_the_deposits_go_by_the_chains_rules() {
    let world = world_with_logs().await;

    let planned = rb_plan(&world, "alice").await.unwrap();

    // No leader: the replicas disappear at once, the reserves come back with the deposits.
    assert_eq!(planned["term"], json!("0"));
    assert_eq!(planned["state_after"], json!("destroyed"));
    assert_eq!(
        planned["money"]["reserves_back"]["amount"],
        json!(((9 + 7) * 432_000).to_string())
    );
    assert_eq!(
        planned["money"]["reserves_to_providers"]["amount"],
        json!("0")
    );
    assert_eq!(
        planned["money"]["deployment_deposits_back"]["amount"],
        json!((2 * MIN_DEPOSIT).to_string())
    );
    assert_eq!(planned["money"]["bucket_deposit_returns"], json!("at_once"));
    assert_eq!(planned["name_returns"], json!("at_once"));
    assert_eq!(planned["grace_from_delete_seconds"], json!(null));
    assert_eq!(planned["retained_until"], json!(null));
    assert_eq!(
        planned["replicas"][0]["reserve_fate"],
        json!("returns_at_once")
    );

    // A leader: the reserves go to the providers after the grace and do not come back; the
    // deposit and the name return after it.
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(planned["state_after"], json!("deleted"));
    assert_eq!(planned["money"]["reserves_back"]["amount"], json!("0"));
    assert_eq!(
        planned["money"]["reserves_to_providers"]["amount"],
        json!("6912000")
    );
    assert_eq!(
        planned["money"]["bucket_deposit_returns"],
        json!("after_grace")
    );
    assert_eq!(planned["name_returns"], json!("after_grace"));
    assert_eq!(planned["grace_from_delete_seconds"], json!(2_592_000));
    assert_eq!(
        planned["replicas"][0]["reserve_fate"],
        json!("to_provider_after_grace")
    );
    let text = planned["plan"]["steps"].to_string();
    assert!(
        text.contains("does not come back") || text.contains("do not come back"),
        "{text}"
    );
}

#[scenario]
async fn rb_of_a_bucket_of_another_organization_is_refused() {
    let world = world_with_logs().await;
    world
        .xs3
        .script_settings(1, |bucket| bucket.identity_id = 2);
    let before = broadcast(&world);

    for refused in [
        rb_plan(&world, "alice").await.unwrap_err(),
        rb(&world, "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_organization_mismatch", "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn rb_by_a_key_that_may_not_sign_the_delete_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::without_buckets();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    make(&world, json!({}), "alice").await.unwrap();
    let before = broadcast(&world);

    // `bob` holds the hosting grant for the closes but is not the active key of the bucket's
    // identity, and holds no grant of its `MsgDeleteBucket`.
    let refused = rb(&world, "bob").await.unwrap_err();

    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
    assert!(!world.xs3.bucket(1).unwrap().deleted);
}

#[scenario]
async fn rb_without_the_hosting_grant_for_the_closes_signs_nothing() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    make(&world, json!({}), "alice").await.unwrap();
    // `bob` may delete the bucket, but holds no grant of `MsgHostingExec` for the closes.
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket::type_url(),
        None,
    );
    let before = broadcast(&world);

    let refused = rb(&world, "bob").await.unwrap_err();

    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert_eq!(broadcast(&world), before);
    assert!(!world.xs3.bucket(1).unwrap().deleted);
}

#[scenario]
async fn an_interrupted_rb_answers_that_the_bucket_is_deleted_and_names_the_deployments_still_open()
{
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    // The first batch is simulated before the delete, which passes, and then the close asks for
    // more gas than the plan assumed.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!("deleted"), "{answer}");
    assert_eq!(answer["failure"]["code"], json!("gas_over_expected"));
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    assert_eq!(answer["closed"], json!([]));
    assert_eq!(answer["still_open"].as_array().unwrap().len(), 2);
    assert_eq!(answer["close_transactions"], json!([]));
    assert!(world.xs3.bucket(1).unwrap().deleted);
    assert!(world.market.deployments().iter().all(|held| held.open));

    // Repeating the command closes what is left open and deletes nothing again.
    let before = broadcast(&world);
    let repeated = rb(&world, "alice").await.unwrap();
    assert_eq!(repeated["transaction"], json!(null), "{repeated}");
    assert_eq!(repeated["failure"], json!(null), "{repeated}");
    assert_eq!(repeated["unfinished"], json!(null));
    assert_eq!(repeated["closed"].as_array().unwrap().len(), 2);
    assert_eq!(broadcast(&world), before + 1, "one hosting exec, no delete");
    assert!(world.market.deployments().iter().all(|held| !held.open));

    // A deleted bucket with nothing left open is finished: nothing is sent.
    let before = broadcast(&world);
    let finished = rb(&world, "alice").await.unwrap();
    assert_eq!(finished["transaction"], json!(null));
    assert_eq!(finished["closed"], json!([]));
    assert_eq!(finished["unfinished"], json!(null));
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_unfinished_answer_of_an_interrupted_rb_is_completed_by_repeating_the_command() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);

    let answer = rb(&world, "alice").await.unwrap();

    assert_eq!(
        answer["unfinished"]["completed_by"],
        json!("repeating_the_command")
    );
}

#[scenario]
async fn rb_repeated_on_a_destroyed_bucket_closes_the_deployments_left_open() {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    // The bucket had no leader: the delete destroys it. The close fails.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);
    let answer = rb(&world, "alice").await.unwrap();
    assert_eq!(answer["state"], json!("destroyed"), "{answer}");
    assert_eq!(answer["still_open"].as_array().unwrap().len(), 2);
    // The name is free, so the repeat names the bucket by its ref, which the answer gives.
    let target = format!("xs3://{}", answer["bucket_ref"].as_str().unwrap());
    assert!(
        rb(&world, "alice").await.is_err(),
        "the name names no bucket"
    );

    let repeated = rb_of(&world, &target, "alice").await.unwrap();

    assert_eq!(
        repeated["closed"].as_array().unwrap().len(),
        2,
        "{repeated}"
    );
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

/// The world after an `mb` of `logs.acme` with 18 more open deployments of the bucket beside its
/// two, as a chain of replacements leaves them: 20 in all, which take two `MsgHostingExec`.
async fn world_with_twenty_deployments() -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments();
    for each in 1..=18 {
        world.market.add_deployment_of(
            &held[0].owner,
            held[0].dseq + 4096 * each,
            9,
            held[0].hash.clone(),
            held[0].group.clone(),
        );
    }
    assert_eq!(world.market.deployments().len(), 20);

    world
}

/// How many times `name` occurs in each transaction the node simulated that carries it.
fn counts_of_in_simulations(world: &ExampleWorld, name: &str) -> Vec<usize> {
    world
        .node
        .simulated_tx_bytes()
        .iter()
        .map(|bytes| {
            bytes
                .windows(name.len())
                .filter(|window| *window == name.as_bytes())
                .count()
        })
        .filter(|count| *count > 0)
        .collect()
}

#[scenario]
async fn rb_closes_more_than_sixteen_deployments_in_hosting_execs_of_at_most_sixteen() {
    use prost::Name;

    let world = world_with_twenty_deployments().await;
    let close = aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment::type_url();

    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        planned["deployments"].as_array().unwrap().len(),
        20,
        "{planned}"
    );
    let steps: Vec<_> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(
        steps,
        ["delete_bucket", "close_deployments", "close_deployments"],
        "{planned}"
    );
    let before = broadcast(&world);

    let removed = rb(&world, "alice").await.unwrap();

    assert_eq!(removed["failure"], json!(null), "{removed}");
    assert_eq!(removed["unfinished"], json!(null));
    assert_eq!(
        broadcast(&world),
        before + 3,
        "the delete and two hosting execs"
    );
    assert_eq!(removed["closed"].as_array().unwrap().len(), 20);
    assert_eq!(removed["close_transactions"].as_array().unwrap().len(), 2);
    // Every batch is simulated before the delete, and each again before it is signed.
    assert_eq!(counts_of_in_simulations(&world, &close), [16, 4, 16, 4]);
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn a_failed_second_batch_of_closes_leaves_its_deployments_open_and_repeating_closes_them() {
    let world = world_with_twenty_deployments().await;
    // Both batches before the delete, the delete and the first batch pass (a hosting exec of 16
    // closes uses 740 000 gas), the second asks for more gas than the plan assumed.
    world
        .node
        .script_simulated_gas(vec![800_000, 100_000, 100_000, 800_000, 90_000_000]);

    let answer = rb(&world, "alice").await.unwrap();

    assert_eq!(
        answer["failure"]["code"],
        json!("gas_over_expected"),
        "{answer}"
    );
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    assert_eq!(answer["closed"].as_array().unwrap().len(), 16);
    assert_eq!(answer["still_open"].as_array().unwrap().len(), 4);
    assert_eq!(answer["close_transactions"].as_array().unwrap().len(), 1);
    assert_eq!(
        world
            .market
            .deployments()
            .iter()
            .filter(|held| held.open)
            .count(),
        4
    );

    let before = broadcast(&world);
    // The bucket had no leader, so it is destroyed and only its ref names it.
    let target = format!("xs3://{}", answer["bucket_ref"].as_str().unwrap());
    let repeated = rb_of(&world, &target, "alice").await.unwrap();

    assert_eq!(repeated["transaction"], json!(null), "{repeated}");
    assert_eq!(
        repeated["closed"].as_array().unwrap().len(),
        4,
        "{repeated}"
    );
    assert_eq!(broadcast(&world), before + 1, "one hosting exec, no delete");
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn clear_flags_empty_a_list_and_a_list_given_and_cleared_is_refused_before_any_query() {
    let world = world_with_logs().await;
    fixed_settings(&world);

    let refused = update_plan(
        &world,
        json!({"expiry": ["tmp/:3"], "clear_expiry": true}),
        "alice",
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "list_given_and_cleared", "{refused:?}");

    let planned = update_plan(&world, json!({"clear_expiry": true}), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["before"]["expiry"],
        json!([{"prefix": "tmp/", "days": 4}])
    );
    assert_eq!(planned["after"]["expiry"], json!([]));
    update(
        &world,
        json!({"clear_expiry": true, "clear_notification_prefixes": true}),
        "alice",
    )
    .await
    .unwrap();
    let held = world.xs3.bucket(1).unwrap();
    assert!(held.expiry.is_empty() && held.notification_prefixes.is_empty());
    assert_eq!(
        held.append_only_prefixes,
        ["logs/"],
        "the list not cleared stays"
    );
}

#[scenario]
async fn a_primary_that_is_no_active_sync_replica_is_refused_before_anything_is_signed() {
    let world = world_with_logs().await;
    let mut other = world.xs3.bucket(1).unwrap().primary.unwrap();
    other.dseq += 1000;
    world
        .xs3
        .script_settings(1, |bucket| bucket.primary = Some(other.clone()));
    let before = broadcast(&world);

    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "primary_unusable", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

// What the first mutation run of step 14a left alive.

#[scenario]
async fn an_expiry_prefix_that_overlaps_an_append_only_prefix_in_either_direction_is_refused() {
    let world = world_with_logs().await;
    fixed_settings(&world);
    let before = broadcast(&world);

    // An expiry prefix under an append-only prefix and one above it both overlap it.
    for (append_only, rule) in [("logs/", "logs/old/:5"), ("l/a/", "l/:5")] {
        let refused = update_plan(
            &world,
            json!({"append_only_prefix": [append_only], "expiry": [rule]}),
            "alice",
        )
        .await
        .unwrap_err();
        assert_eq!(refused.code, "settings_invalid", "{rule}: {refused:?}");
        assert!(refused.message.contains("overlaps"), "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn min_copies_of_a_bucket_that_is_read_only_is_refused_though_a_replica_leads() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| {
        bucket.term = 1;
        bucket.read_only_since = Some(Default::default());
    });
    let before = broadcast(&world);

    let refused = update(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_would_be_read_only", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_primary_in_the_mode_async_is_refused_before_anything_is_signed() {
    use aura_chain_sdk::aura::xs3::v1::{Replica, ReplicaMode, ReplicaState};

    let world = world_with_logs().await;
    let primary = world.xs3.bucket(1).unwrap().primary.unwrap();
    world.xs3.script_replicas(
        1,
        vec![Replica {
            lease: Some(primary),
            state: ReplicaState::Voting as i32,
            mode: ReplicaMode::Async as i32,
            ..Default::default()
        }],
    );
    let before = broadcast(&world);

    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "primary_unusable", "{refused:?}");
    assert!(refused.message.contains("async"), "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_bucket_that_had_a_leader_and_has_no_replica_is_destroyed_by_the_delete_itself() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 3);
    world.xs3.script_replicas(1, vec![]);

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(planned["state_after"], json!("destroyed"), "{planned}");
    assert_eq!(planned["name_returns"], json!("at_once"));
    assert_eq!(planned["money"]["bucket_deposit_returns"], json!("at_once"));
}

#[scenario]
async fn rb_closes_only_the_deployments_that_carry_the_hash_of_its_bucket() {
    let world = world_with_logs().await;
    let held = world.market.deployments();
    // Another bucket's deployment under the same hosting account is none of this bucket's.
    world.market.add_deployment_of(
        &held[0].owner,
        held[0].dseq + 4096,
        9,
        x_router_s3::replica::deployment_hash(2),
        held[0].group.clone(),
    );

    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        planned["deployments"].as_array().unwrap().len(),
        2,
        "{planned}"
    );
    rb(&world, "alice").await.unwrap();

    let open: Vec<_> = world
        .market
        .deployments()
        .into_iter()
        .filter(|each| each.open)
        .collect();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].hash, x_router_s3::replica::deployment_hash(2));
}

#[scenario]
async fn the_plan_of_rb_refuses_a_missing_hosting_grant_and_a_grant_that_ends_inside_the_run() {
    let alice = substitute_public_key("alice").address();
    let hosting = x_ports::chain::grants::hosting_exec_type_url();

    // `bob` is the manager of `acme/bob`, which holds the bucket, and holds no hosting grant.
    let world = ExampleWorld::new();
    let (bob, request) = bob_of_acme(&world);
    let update = <aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket as prost::Name>::type_url();
    world.node.set_grant(&bob, &alice, &update, None);
    make(&world, request, "alice").await.unwrap();
    let target = json!({"bucket": "xs3://bobs.acme"});
    let before = broadcast(&world);
    let refused = flow_on(&world)
        .call(call("s3.query.rb", target.clone(), Some("bob")))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");

    // A hosting grant that ends within the two blocks the command may take is refused too.
    let now = world.node.block_time();
    let until = UnixTime {
        seconds: now.seconds + 100,
        nanoseconds: now.nanoseconds,
    };
    world.node.set_grant(&alice, &bob, &hosting, Some(until));
    let refused = flow_on(&world)
        .call(call("s3.query.rb", target, Some("bob")))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "grant_expires_too_soon", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_failed_first_batch_of_closes_sends_no_second_batch() {
    let world = world_with_twenty_deployments().await;
    // Both batches before the delete and the delete pass, the first batch then asks for more gas
    // than the plan assumed.
    world
        .node
        .script_simulated_gas(vec![800_000, 100_000, 100_000, 90_000_000, 100_000]);
    let before = broadcast(&world);

    let answer = rb(&world, "alice").await.unwrap();

    assert_eq!(
        answer["failure"]["code"],
        json!("gas_over_expected"),
        "{answer}"
    );
    assert_eq!(answer["closed"], json!([]));
    assert_eq!(answer["still_open"].as_array().unwrap().len(), 20);
    assert_eq!(broadcast(&world), before + 1, "only the delete");
    assert!(world.market.deployments().iter().all(|held| held.open));
}

#[scenario]
async fn rb_refuses_a_plan_that_changed_since_the_person_saw_it_before_anything_is_signed() {
    let world = world_with_logs().await;
    let seen = rb_plan(&world, "alice").await.unwrap();
    let digest = serde_json::to_value(x_core::PlanDigest::of_plan(&seen)).unwrap();
    // A third deployment of the bucket opens after the person saw the plan.
    let held = world.market.deployments();
    world.market.add_deployment_of(
        &held[0].owner,
        held[0].dseq + 4096,
        9,
        held[0].hash.clone(),
        held[0].group.clone(),
    );
    let before = broadcast(&world);

    let refused = flow_on(&world)
        .call(managed_call(
            "s3.command.rb",
            json!({"bucket": "xs3://logs.acme", "plan_digest": digest}),
            "alice",
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_stale_bucket_is_refused_by_rb_and_by_update_before_anything_is_signed() {
    let world = world_with_logs().await;
    world.aura.set_control_epoch("acme", 5);
    let before = broadcast(&world);

    let removal = rb(&world, "alice").await.unwrap_err();
    let update = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(removal.code, "bucket_stale", "{removal:?}");
    assert_eq!(update.code, "bucket_stale", "{update:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_update_of_a_destroyed_bucket_is_refused_by_its_ref() {
    let world = world_with_logs().await;
    let removed = rb(&world, "alice").await.unwrap();
    assert_eq!(removed["state"], json!("destroyed"), "{removed}");
    let target = format!("xs3://{}", removed["bucket_ref"].as_str().unwrap());
    let before = broadcast(&world);

    let refused = flow_on(&world)
        .call(managed_call(
            "s3.bucket.command.update",
            json!({"bucket": target, "noncurrent_days": 5}),
            "alice",
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "bucket_destroyed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

// The fix round of step 14a (the review of Opus; decision G2 of `lead`: the gas at signing).

use x_router_s3::gas::ManagerStep;

const GRACE_SECONDS: u64 = 30 * 24 * 60 * 60;

fn digest_of(plan: &Value) -> Value {
    serde_json::to_value(x_core::PlanDigest::of_plan(plan)).unwrap()
}

/// `blocks` empty blocks, six seconds apart, as a live chain makes them while a person reads.
fn empty_blocks(world: &ExampleWorld, blocks: i64) {
    for _ in 0..blocks {
        let now = world.node.block_time();
        world.node.commit_block_at(UnixTime {
            seconds: now.seconds + 6,
            nanoseconds: now.nanoseconds,
        });
    }
}

async fn rb_with_digest(
    world: &ExampleWorld,
    digest: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call(
            "s3.command.rb",
            json!({"bucket": "xs3://logs.acme", "plan_digest": digest}),
            key,
        ))
        .await
}

/// Which of `of` each simulation after the first `skip` carries, in order.
fn simulations_after(world: &ExampleWorld, skip: usize, of: &[String]) -> Vec<Vec<String>> {
    world
        .node
        .simulated_tx_bytes()
        .iter()
        .skip(skip)
        .map(|bytes| {
            of.iter()
                .filter(|type_url| {
                    bytes
                        .windows(type_url.len())
                        .any(|window| window == type_url.as_bytes())
                })
                .cloned()
                .collect()
        })
        .collect()
}

/// The gas the plan shows for the transaction at `index`: the step's bound.
fn shown_gas(planned: &Value, index: usize) -> u64 {
    gas_of(&planned["transactions"][index])
}

/// The most a step signs: its bound (decision G2), which the adjustment does not raise.
fn the_most(bound: u64) -> u64 {
    bound
}

/// `bob_of_acme` with the grant that lets `alice` set the primary of his bucket, which `mb` needs.
fn bob_manages_a_bucket_alice_makes(world: &ExampleWorld) -> (x_core::Address, Value) {
    use prost::Name;

    let (bob, request) = bob_of_acme(world);
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        None,
    );

    (bob, request)
}

#[scenario]
async fn the_plan_of_rb_and_of_update_does_not_change_while_blocks_go_by() {
    for term in [0_u64, 1] {
        let world = world_with_logs().await;
        world
            .xs3
            .script_settings(1, move |bucket| bucket.term = term);
        let seen = rb_plan(&world, "alice").await.unwrap();
        let update_seen = update_plan(&world, json!({"min_copies": 2}), "alice")
            .await
            .unwrap();
        // A person reads the plan while blocks go by, as they do on a live chain.
        empty_blocks(&world, 3);

        assert_eq!(rb_plan(&world, "alice").await.unwrap(), seen, "term {term}");
        assert_eq!(
            update_plan(&world, json!({"min_copies": 2}), "alice")
                .await
                .unwrap(),
            update_seen,
            "term {term}"
        );
        let before = broadcast(&world);
        let removed = rb_with_digest(&world, digest_of(&seen), "alice")
            .await
            .unwrap_or_else(|refused| panic!("term {term}: {refused:?}"));
        assert_eq!(removed["failure"], json!(null), "{removed}");
        assert_eq!(broadcast(&world), before + 2, "the delete and the closes");
    }
}

#[scenario]
async fn the_plan_of_rb_shows_the_grace_as_a_duration_from_the_delete_and_keeps_a_retained_end() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);

    // Active replicas of a bucket with a leader are retained from the block of the delete.
    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(planned["grace_from_delete_seconds"], json!(GRACE_SECONDS));
    assert_eq!(planned["retained_until"], json!(null), "{planned}");
    for replica in planned["replicas"].as_array().unwrap() {
        assert_eq!(replica["grace_from_delete_seconds"], json!(GRACE_SECONDS));
        assert_eq!(replica["retained_until"], json!(null));
        assert_eq!(replica["reserve_fate"], json!("to_provider_after_grace"));
    }
    assert!(planned.get("grace_ends_at").is_none(), "{planned}");

    // A replica that is retained already keeps the end the chain stored, whatever the time is.
    let until = world.node.block_time().seconds + 1000;
    world.xs3.script_replicas(
        1,
        vec![
            replica_of(1, 5001, ReplicaState::Voting, ReplicaMode::Sync, None),
            replica_of(
                1,
                5002,
                ReplicaState::Retained,
                ReplicaMode::Sync,
                Some(until),
            ),
        ],
    );
    let stored = UnixTime {
        seconds: until,
        nanoseconds: 0,
    }
    .to_string();
    empty_blocks(&world, 2);
    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(planned["replicas"][0]["retained_until"], json!(null));
    assert_eq!(
        planned["replicas"][0]["grace_from_delete_seconds"],
        json!(GRACE_SECONDS)
    );
    assert_eq!(planned["replicas"][1]["retained_until"], json!(stored));
    assert_eq!(
        planned["replicas"][1]["grace_from_delete_seconds"],
        json!(null)
    );
    assert_eq!(planned["retained_until"], json!(stored));
    assert_eq!(
        planned["replicas"][1]["reserve_fate"],
        json!("to_provider_after_grace")
    );
    let text = planned["plan"]["steps"].to_string();
    assert!(text.contains(&stored), "{text}");
    assert!(text.contains("after the block of the deletion"), "{text}");
}

#[scenario]
async fn the_gas_of_the_delete_counts_the_replicas_that_leave_and_the_closes_count_the_batch() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    world.xs3.script_replicas(
        1,
        vec![
            replica_of(1, 5001, ReplicaState::Voting, ReplicaMode::Sync, None),
            replica_of(1, 5002, ReplicaState::Retained, ReplicaMode::Sync, Some(1)),
            replica_of(1, 5003, ReplicaState::Retained, ReplicaMode::Sync, Some(1)),
        ],
    );

    // One replica leaves; the two that are retained leave nothing.
    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        shown_gas(&planned, 0),
        the_most(ManagerStep::DeleteBucket.expected_gas(Path::Direct, 1)),
        "{planned}"
    );
    assert_eq!(
        shown_gas(&planned, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Direct, 2)),
        "the close is of the 2 deployments of the batch"
    );

    // Sixteen and four deployments are two batches, each with the gas of its own size.
    let world = world_with_twenty_deployments().await;
    let planned = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        shown_gas(&planned, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Direct, 16))
    );
    assert_eq!(
        shown_gas(&planned, 2),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Direct, 4))
    );
}

#[scenario]
async fn the_gas_of_rb_follows_the_path_of_each_transaction_and_a_delete_grant_must_outlast_it() {
    use prost::Name;

    let delete = aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket::type_url();
    let hosting = x_ports::chain::grants::hosting_exec_type_url();
    let alice = substitute_public_key("alice").address();
    let target = json!({"bucket": "xs3://bobs.acme"});

    // `alice` deletes through the grant of `bob`, who manages the bucket's identity, and closes
    // directly, as the active key of the organization.
    let world = ExampleWorld::new();
    let (bob, request) = bob_manages_a_bucket_alice_makes(&world);
    make(&world, request, "alice").await.unwrap();
    world.node.set_grant(&bob, &alice, &delete, None);
    let planned = flow_on(&world)
        .call(call("s3.query.rb", target.clone(), Some("alice")))
        .await
        .unwrap();
    assert_eq!(
        shown_gas(&planned, 0),
        the_most(ManagerStep::DeleteBucket.expected_gas(Path::Exec, 2)),
        "{planned}"
    );
    assert_eq!(
        shown_gas(&planned, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Direct, 2)),
        "{planned}"
    );

    // A delete grant that ends inside the run is refused, before anything is signed.
    let now = world.node.block_time();
    let soon = UnixTime {
        seconds: now.seconds + 100,
        nanoseconds: now.nanoseconds,
    };
    world.node.set_grant(&bob, &alice, &delete, Some(soon));
    let before = broadcast(&world);
    let refused = flow_on(&world)
        .call(call("s3.query.rb", target.clone(), Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "grant_expires_too_soon", "{refused:?}");
    assert!(refused.message.contains(&delete), "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // `bob` deletes directly, and closes through the hosting grant of `alice`.
    let world = ExampleWorld::new();
    let (bob, request) = bob_manages_a_bucket_alice_makes(&world);
    make(&world, request, "alice").await.unwrap();
    world.node.set_grant(&alice, &bob, &hosting, None);
    let planned = flow_on(&world)
        .call(call("s3.query.rb", target, Some("bob")))
        .await
        .unwrap();
    assert_eq!(
        shown_gas(&planned, 0),
        the_most(ManagerStep::DeleteBucket.expected_gas(Path::Direct, 2)),
        "{planned}"
    );
    assert_eq!(
        shown_gas(&planned, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Exec, 2)),
        "{planned}"
    );
}

#[scenario]
async fn the_deposits_of_every_depositor_of_an_escrow_come_back() {
    let world = world_with_logs().await;
    let held = world.market.deployments();
    world.market.deposit_entry(
        &held[0].owner,
        held[0].dseq,
        x_ports_substitute::escrow::EscrowEntry::of_balance(&held[0].owner, 3_000_000, 9),
    );

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        planned["money"]["deployment_deposits_back"]["amount"],
        json!((2 * MIN_DEPOSIT + 3_000_000).to_string()),
        "{planned}"
    );
    let deposits: Vec<_> = planned["deployments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["deposit"]["amount"].clone())
        .collect();
    assert!(
        deposits.contains(&json!((MIN_DEPOSIT + 3_000_000).to_string())),
        "{deposits:?}"
    );
}

#[scenario]
async fn the_repeat_of_rb_on_a_destroyed_bucket_shows_no_deposit_and_no_name_coming_back_again() {
    let world = world_with_logs().await;
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);
    let answer = rb(&world, "alice").await.unwrap();
    assert_eq!(answer["state"], json!("destroyed"), "{answer}");
    let target = format!("xs3://{}", answer["bucket_ref"].as_str().unwrap());

    let planned = flow_on(&world)
        .call(call(
            "s3.query.rb",
            json!({"bucket": target}),
            Some("alice"),
        ))
        .await
        .unwrap();

    assert_eq!(planned["money"]["bucket_deposit"]["amount"], json!("0"));
    assert_eq!(
        planned["money"]["bucket_deposit_returns"],
        json!("already_returned")
    );
    assert_eq!(planned["name_returns"], json!("already_returned"));
    assert_eq!(planned["retained_until"], json!(null));
    assert_eq!(planned["grace_from_delete_seconds"], json!(null));
    // What is still to come back is the deployments' deposits.
    assert_eq!(
        planned["money"]["deployment_deposits_back"]["amount"],
        json!((2 * MIN_DEPOSIT).to_string())
    );
    let text = planned["plan"]["steps"].to_string();
    assert!(text.contains("returned already"), "{text}");
    assert!(!text.contains("name is free at once"), "{text}");
}

#[scenario]
async fn the_repeat_of_rb_on_a_deleted_bucket_still_shows_its_deposit_and_name_after_the_grace() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);
    let answer = rb(&world, "alice").await.unwrap();
    assert_eq!(answer["state"], json!("deleted"), "{answer}");
    empty_blocks(&world, 2);

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        planned["money"]["bucket_deposit"]["amount"],
        json!("1000000")
    );
    assert_eq!(
        planned["money"]["bucket_deposit_returns"],
        json!("after_grace")
    );
    assert_eq!(planned["name_returns"], json!("after_grace"));
    // The end of the grace is what the delete stored, not a time of the plan's.
    let ends = planned["retained_until"].as_str().unwrap().to_owned();
    for replica in planned["replicas"].as_array().unwrap() {
        assert_eq!(replica["retained_until"], json!(ends));
        assert_eq!(replica["replica_state"], json!("retained"));
    }
    assert!(ends.starts_with("20"), "{ends}");
    empty_blocks(&world, 3);
    assert_eq!(rb_plan(&world, "alice").await.unwrap(), planned);
}

#[scenario]
async fn the_plan_of_update_tells_the_xs_9_window_as_the_first_30_seconds_after_the_change() {
    let world = world_with_logs().await;

    let planned = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();

    let text = planned["warnings"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("a write confirmed in the first 30 seconds after the change"),
        "{text}"
    );
    assert!(
        text.contains("confirmed more than 30 seconds after the change"),
        "{text}"
    );
    assert!(!text.contains("before the change"), "{text}");
}

#[scenario]
async fn an_update_that_changes_nothing_is_nothing_to_update_before_anything_is_signed() {
    let world = world_with_logs().await;
    fixed_settings(&world);
    let before = broadcast(&world);

    for same in [
        json!({"min_copies": 1}),
        json!({"noncurrent_days": 9, "noncurrent_versions": 3}),
        json!({"append_only_prefix": ["logs/"]}),
        json!({"expiry": ["tmp/:4"]}),
        json!({"notification_prefix": ["events/"]}),
    ] {
        for refused in [
            update_plan(&world, same.clone(), "alice")
                .await
                .unwrap_err(),
            update(&world, same.clone(), "alice").await.unwrap_err(),
        ] {
            assert_eq!(refused.code, "nothing_to_update", "{same}: {refused:?}");
        }
    }
    // A list cleared that is empty already changes nothing either.
    let empty = ExampleWorld::without_buckets();
    make(&empty, json!({}), "alice").await.unwrap();
    let refused = update(&empty, json!({"clear_expiry": true}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "nothing_to_update", "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // One setting that differs is enough.
    update_plan(
        &world,
        json!({"min_copies": 1, "noncurrent_days": 5}),
        "alice",
    )
    .await
    .unwrap();
}

#[scenario]
async fn the_update_signs_the_gas_of_its_simulation_and_the_plan_and_its_digest_do_not_depend_on_it()
 {
    let world = world_with_logs().await;
    let bound = ManagerStep::UpdateSettings.expected_gas(Path::Direct, 2);
    let planned = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    let digest = digest_of(&planned);
    assert_eq!(
        gas_of(&planned["transaction"]),
        the_most(bound),
        "{planned}"
    );
    let at_most = amount_of(&planned["transaction"]["fee"]);

    // The simulation of the moment is lower than the bound: the plan is the same, so is its
    // digest, and the transaction signs the simulated gas and the fee of that gas.
    world.node.script_simulated_gas(vec![200_000]);
    assert_eq!(
        update_plan(&world, json!({"noncurrent_days": 5}), "alice")
            .await
            .unwrap(),
        planned
    );
    let mut request = update_request(json!({"noncurrent_days": 5}));
    request["plan_digest"] = digest;
    let updated = flow_on(&world)
        .call(managed_call("s3.bucket.command.update", request, "alice"))
        .await
        .unwrap();

    assert_eq!(updated["failure"], json!(null), "{updated}");
    assert_eq!(updated["transaction"]["gas_wanted"], json!(300_000));
    let signed = amount_of(&updated["transaction"]["fee"]);
    assert_eq!(signed, 7_500, "0.025 per gas on 300 000");
    assert!(signed < at_most);
    let fees = world.node.delivered_fees();
    assert_eq!(fees.last().unwrap().gas_limit, 300_000);
}

#[scenario]
async fn the_update_signs_at_most_the_plans_gas_and_fee_and_a_simulation_above_the_bound_is_refused()
 {
    let bound = ManagerStep::UpdateSettings.expected_gas(Path::Direct, 2);

    // A simulation at the bound signs exactly what the plan showed.
    let world = world_with_logs().await;
    let planned = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    world.node.script_simulated_gas(vec![bound]);
    let updated = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    assert_eq!(
        updated["transaction"]["gas_wanted"],
        planned["transaction"]["gas"]
    );
    assert_eq!(updated["transaction"]["fee"], planned["transaction"]["fee"]);

    // One above it signs nothing.
    let world = world_with_logs().await;
    let before = broadcast(&world);
    world.node.script_simulated_gas(vec![bound + 1]);
    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_step_signs_the_gas_of_its_simulation_times_the_adjustment_and_never_more_than_its_bound()
{
    let bound = ManagerStep::UpdateSettings.expected_gas(Path::Direct, 2);
    let request = json!({"noncurrent_days": 5});

    // The plan shows the bound itself, and the fee of the bound at 0.025 per gas, rounded up.
    let world = world_with_logs().await;
    let planned = update_plan(&world, request.clone(), "alice").await.unwrap();
    assert_eq!(gas_of(&planned["transaction"]), bound, "{planned}");
    assert_eq!(
        amount_of(&planned["transaction"]["fee"]),
        u128::from(bound.div_ceil(40)),
        "{planned}"
    );

    // A simulation whose adjusted gas is above the bound, though the simulation is not: the
    // step signs exactly the bound and the fee of the bound.
    let used = bound * 4 / 5;
    assert!(used <= bound && bound < (used * 3).div_ceil(2));
    world.node.script_simulated_gas(vec![used]);
    let mut signed = update_request(request.clone());
    signed["plan_digest"] = digest_of(&planned);
    let updated = flow_on(&world)
        .call(managed_call("s3.bucket.command.update", signed, "alice"))
        .await
        .unwrap();
    assert_eq!(updated["failure"], json!(null), "{updated}");
    assert_eq!(
        updated["transaction"]["gas_wanted"],
        json!(bound),
        "{updated}"
    );
    assert_eq!(
        amount_of(&updated["transaction"]["fee"]),
        u128::from(bound.div_ceil(40)),
        "{updated}"
    );
    assert_eq!(world.node.delivered_fees().last().unwrap().gas_limit, bound);
}

#[scenario]
async fn the_blocks_gas_limit_is_checked_against_the_bound_of_update_and_rb_and_not_above_it() {
    let update_bound = ManagerStep::UpdateSettings.expected_gas(Path::Direct, 2);
    let delete_bound = ManagerStep::DeleteBucket.expected_gas(Path::Direct, 2);
    let world = world_with_logs().await;
    let limit = |gas: u64| world.node.set_block_max_gas(i64::try_from(gas).unwrap());

    // A limit equal to the bound takes the step; one below it refuses (G2: the bound is the most
    // the step asks, so the adjustment does not raise it again).
    limit(update_bound);
    update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();
    limit(update_bound - 1);
    let refused = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");

    limit(delete_bound);
    rb_plan(&world, "alice").await.unwrap();
    limit(delete_bound - 1);
    let refused = rb_plan(&world, "alice").await.unwrap_err();
    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
}

#[scenario]
async fn the_plan_shows_each_fee_as_the_most_it_takes() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);

    let rb = rb_plan(&world, "alice").await.unwrap();
    let update = update_plan(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap();

    for (name, planned) in [("rb", &rb), ("update", &update)] {
        let steps = planned["plan"]["steps"].as_array().unwrap();
        let signing: Vec<_> = steps
            .iter()
            .map(|step| step.as_str().unwrap())
            .filter(|step| step.contains("fee of"))
            .collect();
        assert!(!signing.is_empty(), "{name}: {planned}");
        for step in signing {
            assert!(step.contains("asking at most "), "{name}: {step}");
            assert!(step.contains("fee of at most "), "{name}: {step}");
        }
    }
}

#[scenario]
async fn rb_simulates_its_first_close_before_the_delete_and_signs_the_gas_of_each_simulation() {
    use prost::Name;

    let world = world_with_logs().await;
    let close = aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment::type_url();
    let delete = aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket::type_url();
    let planned = rb_plan(&world, "alice").await.unwrap();
    let digest = digest_of(&planned);
    let seen = world.node.simulated_tx_bytes().len();
    // The first batch before the delete, the delete, the first batch again: a hosting exec of two
    // closes uses 180 000 gas, the delete 100 000.
    world
        .node
        .script_simulated_gas(vec![200_000, 120_000, 200_000]);

    let removed = rb_with_digest(&world, digest, "alice").await.unwrap();

    assert_eq!(removed["failure"], json!(null), "{removed}");
    assert_eq!(
        simulations_after(&world, seen, &[close.clone(), delete.clone()]),
        [
            vec![close.clone()],
            vec![delete.clone()],
            vec![close.clone()]
        ]
    );
    assert_eq!(removed["transaction"]["gas_wanted"], json!(180_000));
    assert_eq!(
        removed["close_transactions"][0]["gas_wanted"],
        json!(300_000)
    );
    // The fee of each is that of the gas signed, at most the plan's.
    assert_eq!(amount_of(&removed["transaction"]["fee"]), 4_500);
    assert_eq!(amount_of(&removed["close_transactions"][0]["fee"]), 7_500);
    for (signed, shown) in [
        (&removed["transaction"], &planned["transactions"][0]),
        (
            &removed["close_transactions"][0],
            &planned["transactions"][1],
        ),
    ] {
        assert!(amount_of(&signed["fee"]) < amount_of(&shown["fee"]));
        assert!(signed["gas_wanted"].as_u64().unwrap() < gas_of(shown));
    }
}

#[scenario]
async fn rb_refuses_before_the_delete_what_its_first_close_would_be_refused_for() {
    let world = world_with_logs().await;
    let before = broadcast(&world);
    // The first close asks for more gas than the plan assumed.
    world.node.script_simulated_gas(vec![90_000_000]);

    let refused = rb(&world, "alice").await.unwrap_err();

    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert_eq!(broadcast(&world), before);
    assert!(!world.xs3.bucket(1).unwrap().deleted);
    assert!(world.market.deployments().iter().all(|held| held.open));
}

#[scenario]
async fn a_delegated_key_whose_scope_lacks_the_hosting_exec_is_refused_before_the_delete() {
    use prost::Name;
    use x_core::Delegation;
    use x_ports_substitute::signer::SubstituteSigner;

    let delete = aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket::type_url();
    let closes = x_router_s3::closing::inner_types();
    let mut world = ExampleWorld::without_buckets();
    // The scope of `pulumi` lists the delete and no `MsgHostingExec`.
    world.signer = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        "pulumi",
        Delegation {
            identity: "acme".to_owned(),
            messages: vec![delete.clone()],
            hosting_exec_messages: closes.clone(),
        },
    ));
    let alice = substitute_public_key("alice").address();
    let pulumi = substitute_public_key("pulumi").address();
    world.node.set_grant(&alice, &pulumi, &delete, None);
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &closes, None);
    world.node.set_allowance(
        &alice,
        &pulumi,
        &[],
        None,
        &[x_ports::chain::grants::exec_type_url()],
    );
    make(&world, json!({}), "alice").await.unwrap();
    let before = broadcast(&world);

    let refused = rb(&world, "pulumi").await.unwrap_err();

    assert_eq!(refused.code, "approval_out_of_scope", "{refused:?}");
    assert_eq!(broadcast(&world), before, "nothing was signed");
    assert!(!world.xs3.bucket(1).unwrap().deleted, "the bucket is whole");
    assert!(world.market.deployments().iter().all(|held| held.open));
}

/// The node answers nothing for the first broadcast, which it takes all the same (the transaction
/// is in a block, and `x` never learns it), and for every read of the module `xs3` after it.
struct DeliveredAndBlind {
    node: Rc<x_ports_substitute::SubstituteNode>,
    delivered: Cell<bool>,
}

impl x_ports_substitute::SubstituteServer for DeliveredAndBlind {
    fn answer(
        &self,
        call: &x_ports_substitute::network::ReceivedCall,
    ) -> x_ports_substitute::network::ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        if parsed["method"] == json!("broadcast_tx_sync") && !self.delivered.get() {
            self.delivered.set(true);
            let _ = self.node.answer(call);

            return x_ports_substitute::network::ServerAnswer::Silent;
        }
        if self.delivered.get()
            && parsed["method"] == json!("abci_query")
            && parsed["params"]["path"]
                .as_str()
                .is_some_and(|path| path.contains("xs3"))
        {
            return x_ports_substitute::network::ServerAnswer::Silent;
        }

        self.node.answer(call)
    }
}

/// Hides the first transaction a block takes from every look for it and shows the later ones:
/// the delete's answer is lost, the closes' are not.
fn hide_the_delete_only(world: &ExampleWorld) {
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    node.set_looks_before_inclusion(u32::MAX);
    world.node.on_end_block(move |_height, _bank| {
        if xs3
            .bucket(1)
            .is_some_and(|bucket| bucket.deleted || bucket.destroyed)
        {
            node.set_looks_before_inclusion(0);
        }
    });
}

#[scenario]
async fn a_delete_whose_answer_is_lost_but_which_landed_goes_on_with_the_closes() {
    for (term, state) in [(0_u64, "destroyed"), (1, "deleted")] {
        let world = world_with_logs().await;
        world
            .xs3
            .script_settings(1, move |bucket| bucket.term = term);
        hide_the_delete_only(&world);

        let answer = rb(&world, "alice")
            .await
            .unwrap_or_else(|refused| panic!("term {term}: an answer, not {refused:?}"));

        assert_eq!(answer["state"], json!(state), "{answer}");
        assert_eq!(answer["transaction"], json!(null), "{answer}");
        assert_eq!(answer["failure"]["code"], json!("tx_not_included"));
        assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
        assert_eq!(answer["still_open"], json!([]));
        assert_eq!(answer["may_still_be_open"], json!([]));
        assert_eq!(answer["unfinished"], json!(null));
        assert!(world.market.deployments().iter().all(|held| !held.open));
    }
}

#[scenario]
async fn a_delete_that_did_not_land_and_has_no_answer_is_an_error_and_the_deployments_stay_whole() {
    let world = world_with_logs().await;
    let rpc = world.networks()[0].rpc.clone();
    world
        .network
        .place(&rpc, Rc::new(BroadcastNeverAnswered(world.node.clone())));

    let refused = rb(&world, "alice")
        .await
        .expect_err("the delete is not on the chain, so there is nothing to answer for");

    assert_eq!(refused.code, "request_timed_out", "{refused:?}");
    assert!(names_a_transaction_hash(&refused.message), "{refused:?}");
    assert!(!world.xs3.bucket(1).unwrap().deleted);
    assert!(world.market.deployments().iter().all(|held| held.open));
}

#[scenario]
async fn a_delete_whose_answer_is_lost_and_whose_read_fails_leaves_the_closes_to_the_repeat() {
    let world = world_with_logs().await;
    let rpc = world.networks()[0].rpc.clone();
    world.network.place(
        &rpc,
        Rc::new(DeliveredAndBlind {
            node: world.node.clone(),
            delivered: Cell::new(false),
        }),
    );

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    // x does not know whether the delete landed, so it closes nothing and says what to do, and
    // it claims no state of the bucket.
    assert_eq!(answer["state"], json!(null), "{answer}");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["closed"], json!([]));
    assert_eq!(
        answer["still_open"].as_array().unwrap().len(),
        2,
        "{answer}"
    );
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    assert_eq!(
        answer["unfinished"]["completed_by"],
        json!("repeating_the_command")
    );
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(names_a_transaction_hash(message), "{message}");
    assert!(message.contains("the read of the bucket"), "{message}");
    assert!(world.xs3.bucket(1).unwrap().destroyed, "it did land");
    assert!(world.market.deployments().iter().all(|held| held.open));
}

#[scenario]
async fn a_close_whose_answer_is_lost_is_listed_as_maybe_still_open_and_not_as_open() {
    let world = world_with_logs().await;
    let xs3 = world.xs3.clone();
    hide_transactions_when(&world, move || {
        xs3.bucket(1)
            .is_some_and(|bucket| bucket.deleted || bucket.destroyed)
    });

    let answer = rb(&world, "alice").await.expect("an answer");

    assert_eq!(
        answer["failure"]["code"],
        json!("tx_not_included"),
        "{answer}"
    );
    assert_eq!(answer["closed"], json!([]));
    assert_eq!(answer["still_open"], json!([]), "{answer}");
    assert_eq!(
        answer["may_still_be_open"].as_array().unwrap().len(),
        2,
        "{answer}"
    );
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    // They are closed, which the repeat finds out by reading the chain: nothing is left to send.
    assert!(world.market.deployments().iter().all(|held| !held.open));
    let target = format!("xs3://{}", answer["bucket_ref"].as_str().unwrap());
    let before = broadcast(&world);
    let repeated = rb_of(&world, &target, "alice").await.unwrap();
    assert_eq!(repeated["closed"], json!([]));
    assert_eq!(repeated["unfinished"], json!(null));
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_close_a_block_took_whose_answer_cannot_be_read_is_closed_and_the_failure_says_so() {
    let world = world_with_logs().await;
    let (node, xs3) = (world.node.clone(), world.xs3.clone());
    world.node.on_end_block(move |_height, _bank| {
        if xs3.bucket(1).is_some_and(|bucket| bucket.destroyed) {
            node.set_inclusions_garbled(true);
        }
    });

    let answer = rb(&world, "alice").await.expect("an answer");

    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert_eq!(answer["still_open"], json!([]));
    assert_eq!(answer["may_still_be_open"], json!([]));
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    assert_eq!(answer["unfinished"], json!(null));
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn a_close_that_the_chain_refuses_is_not_counted_as_closed() {
    let world = world_with_twenty_deployments().await;
    // A hosting exec uses 100 000 gas whatever it carries. The simulation of the first batch says
    // 800 000, so it is taken; that of the second says 60 000, so the gas it signs, 90 000, is
    // short of what it uses and a block refuses it: the transaction took its fee and closed
    // nothing.
    world
        .node
        .script_simulated_gas(vec![800_000, 60_000, 100_000, 800_000, 60_000]);

    let answer = rb(&world, "alice").await.expect("an answer");

    assert_eq!(answer["closed"].as_array().unwrap().len(), 16, "{answer}");
    assert_eq!(
        answer["still_open"].as_array().unwrap().len(),
        4,
        "{answer}"
    );
    assert_eq!(answer["may_still_be_open"], json!([]));
    assert_eq!(answer["close_transactions"].as_array().unwrap().len(), 1);
    assert_eq!(
        answer["failure"]["code"],
        json!("chain_refused"),
        "{answer}"
    );
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    assert_eq!(
        world
            .market
            .deployments()
            .iter()
            .filter(|held| held.open)
            .count(),
        4
    );
}

#[scenario]
async fn a_delete_a_block_took_whose_answer_cannot_be_read_is_answered_and_closes_go_on() {
    let world = world_with_logs().await;
    world.node.set_inclusions_garbled(true);

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!("destroyed"), "{answer}");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn an_update_a_block_took_whose_answer_cannot_be_read_is_answered_with_the_chains_settings() {
    let world = world_with_logs().await;
    world.node.set_inclusions_garbled(true);

    let updated = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .expect("an answer, not an error");

    assert_eq!(updated["transaction"], json!(null), "{updated}");
    assert_eq!(updated["failure"]["code"], json!("node_answer_unreadable"));
    assert_eq!(
        updated["settings"]["retention"]["noncurrent_days"],
        json!(5)
    );
    assert_eq!(
        world
            .xs3
            .bucket(1)
            .unwrap()
            .retention
            .unwrap()
            .noncurrent_days,
        5
    );
}

/// A call of `rb` of `logs.acme` whose person is asked for consent, as in a terminal without
/// `--yes`: the flow plans, shows the plan, and `between` runs while the person reads it.
async fn rb_asked(
    world: &ExampleWorld,
    between: impl FnOnce() + 'static,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(CallOptions {
            person: PersonAtHost {
                show_who_acts: None,
                consent: Consent::Ask(Box::new(move |_question| {
                    Box::pin(async move {
                        between();
                        ConsentAnswer::Given
                    })
                })),
            },
            ..call(
                "s3.command.rb",
                json!({"bucket": "xs3://logs.acme"}),
                Some("alice"),
            )
        })
        .await
}

#[scenario]
async fn rb_goes_through_while_the_person_reads_its_plan_and_refuses_a_plan_that_changed() {
    // Blocks go by while the person reads the plan, and the plan is the same: it goes through.
    for term in [0_u64, 1] {
        let world = world_with_logs().await;
        world
            .xs3
            .script_settings(1, move |bucket| bucket.term = term);
        let node = world.node.clone();
        let removed = rb_asked(&world, move || {
            for _ in 0..4 {
                let now = node.block_time();
                node.commit_block_at(UnixTime {
                    seconds: now.seconds + 6,
                    nanoseconds: now.nanoseconds,
                });
            }
        })
        .await
        .unwrap_or_else(|refused| panic!("term {term}: {refused:?}"));
        assert_eq!(removed["failure"], json!(null), "{removed}");
        assert!(world.xs3.bucket(1).unwrap().deleted);
    }

    // A deployment of the bucket opens while the person reads it: the plan the command makes
    // again is another, so nothing is signed.
    let world = world_with_logs().await;
    let held = world.market.deployments();
    let market = world.market.clone();
    let before = broadcast(&world);
    let refused = rb_asked(&world, move || {
        market.add_deployment_of(
            &held[0].owner,
            held[0].dseq + 4096,
            9,
            held[0].hash.clone(),
            held[0].group.clone(),
        );
    })
    .await
    .unwrap_err();

    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
    assert!(!world.xs3.bucket(1).unwrap().deleted);
}

fn prefix_of_bytes(length: usize) -> String {
    format!("{}/", "a".repeat(length - 1))
}

#[scenario]
async fn the_update_checks_each_limit_of_the_keepers_settings_at_its_edge() {
    let world = world_with_logs().await;
    world
        .xs3
        .script_settings(1, |bucket| bucket.append_only_prefixes.clear());
    let many = |prefix: &str, count: usize| -> Vec<String> {
        (0..count)
            .map(|index| format!("{prefix}{index}/"))
            .collect()
    };
    // (the changes that are the last the chain takes, and those that are one over it)
    let edges = [
        (
            "an append-only prefix of 1024 bytes",
            json!({"append_only_prefix": [prefix_of_bytes(1024)]}),
            json!({"append_only_prefix": [prefix_of_bytes(1025)]}),
        ),
        (
            "a notification prefix of 1013 bytes",
            json!({"notification_prefix": [prefix_of_bytes(1013)]}),
            json!({"notification_prefix": [prefix_of_bytes(1014)]}),
        ),
        (
            "an expiry prefix of 1024 bytes",
            json!({"expiry": [format!("{}:3", prefix_of_bytes(1024))]}),
            json!({"expiry": [format!("{}:3", prefix_of_bytes(1025))]}),
        ),
        (
            "16 append-only prefixes",
            json!({"append_only_prefix": many("p", 16)}),
            json!({"append_only_prefix": many("p", 17)}),
        ),
        (
            "16 notification prefixes",
            json!({"notification_prefix": many("n", 16)}),
            json!({"notification_prefix": many("n", 17)}),
        ),
        (
            "16 expiry rules",
            json!({"expiry": many("e", 16).iter().map(|prefix| format!("{prefix}:3")).collect::<Vec<_>>()}),
            json!({"expiry": many("e", 17).iter().map(|prefix| format!("{prefix}:3")).collect::<Vec<_>>()}),
        ),
        (
            "3650 days of noncurrent versions",
            json!({"noncurrent_days": 3650}),
            json!({"noncurrent_days": 3651}),
        ),
        (
            "10000 noncurrent versions",
            json!({"noncurrent_versions": 10_000}),
            json!({"noncurrent_versions": 10_001}),
        ),
        (
            "an expiry of 3650 days",
            json!({"expiry": ["e/:3650"]}),
            json!({"expiry": ["e/:3651"]}),
        ),
        (
            "a min_copies of 2",
            json!({"min_copies": 2}),
            json!({"min_copies": 3}),
        ),
    ];
    for (what, last, over) in edges {
        update_plan(&world, last, "alice")
            .await
            .unwrap_or_else(|refused| panic!("{what}: {refused:?}"));
        let refused = update_plan(&world, over, "alice").await.unwrap_err();
        assert_eq!(refused.code, "settings_invalid", "{what}: {refused:?}");
    }
    // An expiry of 0 days, a prefix that does not end with a slash and one that is empty are
    // the chain's refusals too, in each of the three lists.
    for changes in [
        json!({"expiry": ["e/:0"]}),
        json!({"append_only_prefix": ["logs"]}),
        json!({"notification_prefix": ["events"]}),
        json!({"notification_prefix": [""]}),
        json!({"expiry": ["tmp:3"]}),
    ] {
        let refused = update_plan(&world, changes.clone(), "alice")
            .await
            .unwrap_err();
        assert_eq!(refused.code, "settings_invalid", "{changes}: {refused:?}");
    }
}

#[scenario]
async fn a_too_short_runs_rule_the_chain_holds_is_refused_again_when_another_setting_changes() {
    use aura_chain_sdk::aura::xs3::v1::ExpiryRule;

    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| {
        bucket.expiry = vec![ExpiryRule {
            prefix: "runs/".to_owned(),
            days: 3,
        }];
    });
    let before = broadcast(&world);

    for refused in [
        update_plan(&world, json!({"noncurrent_days": 5}), "alice")
            .await
            .unwrap_err(),
        update(&world, json!({"noncurrent_days": 5}), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "expiry_too_short", "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_update_sends_every_field_it_is_not_given_exactly_as_the_chain_holds_it() {
    use aura_chain_sdk::aura::xs3::v1::{ExpiryRule, Retention};

    let world = world_with_logs().await;
    fixed_settings(&world);
    world.xs3.script_settings(1, |bucket| {
        bucket.expiry = vec![
            ExpiryRule {
                prefix: "tmp/".to_owned(),
                days: 4,
            },
            ExpiryRule {
                prefix: "cache/".to_owned(),
                days: 30,
            },
        ];
        bucket.append_only_prefixes = vec!["logs/".to_owned(), "audit/".to_owned()];
        bucket.notification_prefixes = vec!["events/".to_owned(), "hooks/".to_owned()];
    });
    let before = world.xs3.bucket(1).unwrap();

    let planned = update_plan(&world, json!({"noncurrent_versions": 7}), "alice")
        .await
        .unwrap();
    assert_eq!(planned["before"]["expiry"], planned["after"]["expiry"]);
    update(&world, json!({"noncurrent_versions": 7}), "alice")
        .await
        .unwrap();

    // Every field of the bucket is what it was, the retention's versions excepted.
    assert_eq!(
        world.xs3.bucket(1).unwrap(),
        Bucket {
            retention: Some(Retention {
                noncurrent_versions: 7,
                noncurrent_days: 9,
            }),
            ..before
        }
    );
}

#[scenario]
async fn a_list_given_replaces_the_chains_list_and_does_not_extend_it() {
    let world = world_with_logs().await;
    fixed_settings(&world);

    let planned = update_plan(
        &world,
        json!({"append_only_prefix": ["b/"], "notification_prefix": ["n/"]}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(planned["after"]["append_only_prefixes"], json!(["b/"]));
    assert_eq!(planned["after"]["notification_prefixes"], json!(["n/"]));
    update(
        &world,
        json!({"append_only_prefix": ["b/"], "notification_prefix": ["n/"]}),
        "alice",
    )
    .await
    .unwrap();

    let held = world.xs3.bucket(1).unwrap();
    assert_eq!(held.append_only_prefixes, ["b/"]);
    assert_eq!(held.notification_prefixes, ["n/"]);
    assert_eq!(held.expiry.len(), 1, "a list not given stays");
}

#[scenario]
async fn the_leading_replica_after_a_change_of_min_copies_is_a_voting_replica_in_the_mode_sync() {
    let with = |term: u64, replicas: Vec<(ReplicaState, ReplicaMode)>| async move {
        let world = world_with_logs().await;
        world.xs3.script_settings(1, move |bucket| {
            bucket.term = term;
            bucket.primary = None;
        });
        world.xs3.script_replicas(
            1,
            replicas
                .into_iter()
                .enumerate()
                .map(|(index, (state, mode))| {
                    replica_of(1, 9000 + u64::try_from(index).unwrap(), state, mode, None)
                })
                .collect(),
        );

        world
    };

    // Voting in the mode async leads only at min_copies 1: raising to 2 leaves none.
    let world = with(1, vec![(ReplicaState::Voting, ReplicaMode::Async)]).await;
    let refused = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_would_be_read_only", "{refused:?}");

    // Learning in the mode sync does not lead, as no replica that is not voting does.
    let world = with(1, vec![(ReplicaState::Learning, ReplicaMode::Sync)]).await;
    let refused = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_would_be_read_only", "{refused:?}");
    let world = with(1, vec![(ReplicaState::Retained, ReplicaMode::Sync)]).await;
    let refused = update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_would_be_read_only", "{refused:?}");

    // Voting in the mode sync does.
    let world = with(1, vec![(ReplicaState::Voting, ReplicaMode::Sync)]).await;
    update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();

    // A bucket that never had a leader needs none: term 0 has no leading replica to lose.
    let world = with(0, vec![]).await;
    update_plan(&world, json!({"min_copies": 2}), "alice")
        .await
        .unwrap();
}

#[scenario]
async fn a_retained_primary_is_refused_as_no_replica_the_chain_takes() {
    let world = world_with_logs().await;
    let primary = world.xs3.bucket(1).unwrap().primary.unwrap();
    let mut retained = replica_of(1, 1, ReplicaState::Retained, ReplicaMode::Sync, Some(1));
    retained.lease = Some(primary);
    world.xs3.script_replicas(1, vec![retained]);
    let before = broadcast(&world);

    let refused = update(&world, json!({"noncurrent_days": 5}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "primary_unusable", "{refused:?}");
    assert!(
        refused.message.contains("neither learning nor voting"),
        "{refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_disabled_identity_of_the_bucket_or_of_the_acting_key_is_refused_by_rb_and_update() {
    // The bucket's identity.
    let world = ExampleWorld::new();
    let (_, request) = bob_manages_a_bucket_alice_makes(&world);
    make(&world, request, "alice").await.unwrap();
    world.aura.disable_identity("acme/bob");
    let before = broadcast(&world);
    for refused in [
        flow_on(&world)
            .call(call(
                "s3.query.rb",
                json!({"bucket": "xs3://bobs.acme"}),
                Some("alice"),
            ))
            .await
            .unwrap_err(),
        rb_of(&world, "xs3://bobs.acme", "alice").await.unwrap_err(),
        flow_on(&world)
            .call(managed_call(
                "s3.bucket.command.update",
                json!({"bucket": "xs3://bobs.acme", "noncurrent_days": 5}),
                "alice",
            ))
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "identity_disabled", "{refused:?}");
        assert!(refused.message.contains("acme/bob"), "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);

    // The identity of the acting key.
    let world = world_with_logs().await;
    world.aura.disable_identity("acme");
    let before = broadcast(&world);
    for refused in [
        rb_plan(&world, "alice").await.unwrap_err(),
        update(&world, json!({"noncurrent_days": 5}), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "identity_disabled", "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn mb_signs_the_gas_of_each_simulation_and_the_fee_of_that_gas_never_above_the_plan() {
    let world = ExampleWorld::new();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let request = json!({"max_price": "10uact"});
    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    let digest = digest_of(&planned);
    // The simulation of each step is lower than its bound, which changes neither the plan nor the
    // digest: the command is no `plan_changed`.
    let made = make(
        &world,
        json!({"max_price": "10uact", "plan_digest": digest}),
        "alice",
    )
    .await
    .unwrap();

    // The transactions the command signed, in the order it sent them, each with the entry of the
    // plan that shows its bound: the swap, the create, then the steps of the replicas. The plan's
    // closes that no lease follows are conditional and were not sent.
    let in_plan: Vec<&Value> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|each| each["conditional"] != json!(true))
        .collect();
    let signed: Vec<&Value> = [&made["swap"]["transaction"], &made["transaction"]]
        .into_iter()
        .chain(made["replica_transactions"].as_array().unwrap())
        .collect();
    assert_eq!(signed.len(), in_plan.len(), "{made}");
    let mut capped = Vec::new();
    for (transaction, entry) in signed.iter().zip(&in_plan) {
        let used = transaction["gas_used"].as_u64().unwrap();
        let wanted = transaction["gas_wanted"].as_u64().unwrap();
        // The gas of the simulation times the adjustment of 1.5, rounded up, but not more than
        // the step's bound, which the plan shows; and the fee of that gas at 0.025, rounded up.
        let adjusted = (used * 3).div_ceil(2);
        let bound = gas_of(entry);
        assert_eq!(wanted, adjusted.min(bound), "{transaction} for {entry}");
        assert_eq!(
            amount_of(&transaction["fee"]),
            u128::from(wanted.div_ceil(40)),
            "{transaction}"
        );
        if adjusted > bound {
            capped.push(entry["what"].clone());
        }
    }
    assert!(
        capped.contains(&json!("update_bucket")),
        "the update's simulation times the adjustment, 150 000, is over its bound of 125 250: \
         {capped:?}"
    );

    // A create the plan could simulate, since no swap comes before it, signs exactly the gas of
    // that simulation times the adjustment.
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);
    let made = make(&world, json!({}), "alice").await.unwrap();
    let used = made["transaction"]["gas_used"].as_u64().unwrap();
    assert!((used * 3).div_ceil(2) < 170_000);
    assert_eq!(
        made["transaction"]["gas_wanted"],
        json!((used * 3).div_ceil(2)),
        "{made}"
    );
}

/// `rb` answers a bucket that is deleted or destroyed already by closing what is left open, so it
/// declares no refusal for either (`bucket_deleted`, `bucket_destroyed`): a refusal it can never
/// return is a promise its contract does not keep.
#[scenario]
async fn rb_declares_no_refusal_it_can_never_return() {
    let operations = flow_on(&ExampleWorld::new()).operations();
    let of_rb: Vec<_> = operations
        .iter()
        .filter(|operation| operation.operation_id.ends_with(".rb"))
        .collect();
    assert_eq!(of_rb.len(), 2, "the plan of rb and the command");

    for operation in of_rb {
        for error in operation.description.errors {
            assert!(
                !["bucket_deleted", "bucket_destroyed"].contains(&error.code),
                "{} declares {}, which rb never returns",
                operation.operation_id,
                error.code
            );
        }
    }
}

// Step 14b: the entries of an escrow make the gas of its deposits and closes (aura-node 28f7d023).

/// The deposits of `entries` strangers into the escrow of the deployment `index`, each the least
/// a third party may deposit in `uact`: the escrow merges the deposits of one depositor, so each
/// stranger is an entry of its own, and it takes 16 at most (aura-node aed68a15,
/// `MaxDepositEntries`).
fn dust(world: &ExampleWorld, index: usize, entries: usize) {
    let held = world.market.deployments();
    for stranger in 0..entries {
        world.market.deposit_entry(
            &held[index].owner,
            held[index].dseq,
            x_ports_substitute::escrow::EscrowEntry::of_balance(
                &format!("aura1stranger{stranger}"),
                x_ports_substitute::market::MIN_DEPOSIT,
                9,
            ),
        );
    }
}

#[scenario]
async fn the_gas_the_plan_of_rb_assumes_for_a_close_follows_the_entries_of_each_escrow() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    let alone = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        shown_gas(&alone, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas(Path::Direct, 2)),
        "two escrows with their own deposit stay at the chain's measured bound: {alone}"
    );

    dust(&world, 0, 16);
    let dusted = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        shown_gas(&dusted, 1),
        the_most(
            ManagerStep::CloseDeployments
                .expected_gas_over(Path::Direct, &[Entries::plain(17), Entries::plain(1)])
        ),
        "{dusted}"
    );
    assert_ne!(
        digest_of(&alone),
        digest_of(&dusted),
        "the entries are chain state, so the plan's digest follows them"
    );
}

#[scenario]
async fn a_close_of_an_escrow_a_stranger_dusted_is_signed_within_the_bound_of_its_entries() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    dust(&world, 0, 16);
    let planned = rb_plan(&world, "alice").await.unwrap();
    let old_bound = ManagerStep::CloseDeployments.expected_gas(Path::Direct, 2);
    let bound = ManagerStep::CloseDeployments
        .expected_gas_over(Path::Direct, &[Entries::plain(17), Entries::plain(1)]);
    assert!(bound > old_bound);
    // The first close before the delete, the delete, the first close again: a hosting exec of two
    // closes that uses more than the bound of two escrows with their own deposit and not more
    // than the bound of the entries they hold.
    let used = old_bound + 10_000;
    assert!(used <= bound);
    world.node.script_simulated_gas(vec![used, 120_000, used]);

    let removed = rb_with_digest(&world, digest_of(&planned), "alice")
        .await
        .unwrap();

    assert_eq!(removed["failure"], json!(null), "{removed}");
    assert_eq!(
        removed["close_transactions"][0]["gas_wanted"],
        json!((used * 3 / 2).min(bound)),
        "the gas of the simulation times the adjustment, at most the bound of the entries"
    );
}

#[scenario]
async fn a_close_that_asks_for_more_than_the_bound_of_the_entries_is_refused_before_the_delete() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    dust(&world, 0, 16);
    let bound = ManagerStep::CloseDeployments
        .expected_gas_over(Path::Direct, &[Entries::plain(17), Entries::plain(1)]);
    world.node.script_simulated_gas(vec![bound + 1]);
    let before = broadcast(&world);

    let refused = rb(&world, "alice").await.unwrap_err();

    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert!(
        refused
            .message
            .contains(&format!("more than the {bound} the plan assumed")),
        "the refusal names the bound of the entries, not the fixed one: {refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn an_owners_own_grant_entries_are_counted_and_a_close_over_their_bound_is_refused_before_anything_is_signed()
 {
    use aura_chain_sdk::aura::base::deposit::v1::Source;
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    // The owner deposited from its own grants through the CLI (K-59, which the cut allows): 16
    // entries of 16 granters. Their close costs more than a balance entry's slope says, and no
    // bound covers it.
    let world = world_with_logs().await;
    for granter in 0..16 {
        entry_in(
            &world,
            0,
            &format!("aura1granter{granter}"),
            Source::Grant,
            "uact",
            1,
        );
    }
    let planned = rb_plan(&world, "alice").await.unwrap();
    let bound = ManagerStep::CloseDeployments
        .expected_gas_over(Path::Direct, &[Entries::plain(17), Entries::plain(1)]);
    assert_eq!(
        shown_gas(&planned, 1),
        the_most(bound),
        "the plan counts the grant entries as entries of the denomination: {planned}"
    );
    assert_eq!(
        planned["deployments"][0]["entries_of_others"],
        json!(16),
        "{planned}"
    );
    world.node.script_simulated_gas(vec![bound + 1]);
    let before = broadcast(&world);

    let refused = rb(&world, "alice").await.unwrap_err();

    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert!(
        refused.message.contains(&format!("more than the {bound}")),
        "{refused:?}"
    );
    assert_eq!(broadcast(&world), before, "nothing was signed");
}

/// One entry of `owner` in the escrow of the deployment `index`.
fn entry_in(
    world: &ExampleWorld,
    index: usize,
    owner: &str,
    source: aura_chain_sdk::aura::base::deposit::v1::Source,
    denom: &str,
    amount: u128,
) {
    let held = world.market.deployments();
    world.market.deposit_entry(
        &held[index].owner,
        held[index].dseq,
        x_ports_substitute::escrow::EscrowEntry::of(owner, source, denom, amount, 9),
    );
}

/// `extra` more open deployments of the hosting account that carry the hash of the bucket 1
/// (XS-8) and hold an escrow of nothing: `rb` closes them with the two of the replicas, so a bucket
/// of up to 8 replicas and their stale deployments has as many closes.
fn more_closes(world: &ExampleWorld, extra: u64) {
    let owner = world.market.deployments()[0].owner.clone();
    for index in 0..extra {
        world.market.add_deployment_of(
            &owner,
            9_000 + index,
            9,
            x_router_s3::replica::deployment_hash(1),
            aura_chain_sdk::aura::deployment::v1beta4::GroupSpec::default(),
        );
    }
}

/// The bound of one batch of `count` closes, and of the delete of the two active replicas.
fn close_bound(count: u64) -> u64 {
    x_router_s3::gas::ManagerStep::CloseDeployments.expected_gas(Path::Direct, count)
}

fn delete_bound() -> u64 {
    x_router_s3::gas::ManagerStep::DeleteBucket.expected_gas(Path::Direct, 2)
}

fn kinds_of(planned: &Value) -> Vec<&str> {
    planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect()
}

#[scenario]
async fn closes_that_do_not_fit_one_block_are_batched_to_fit_and_every_batch_is_simulated_before_the_delete()
 {
    let world = world_with_logs().await;
    more_closes(&world, 6);
    // 8 closes: a block takes the delete and 5 closes, and not 6.
    let limit = close_bound(5);
    assert!(delete_bound() <= limit && close_bound(6) > limit);
    world.node.set_block_max_gas(i64::try_from(limit).unwrap());

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        kinds_of(&planned),
        ["delete_bucket", "close_deployments", "close_deployments"],
        "{planned}"
    );
    assert_eq!(shown_gas(&planned, 1), close_bound(5), "{planned}");
    assert_eq!(shown_gas(&planned, 2), close_bound(3), "{planned}");
    // The first batch simulates within its bound, the second over its own: nothing is signed, the
    // delete included.
    world
        .node
        .script_simulated_gas(vec![100_000, close_bound(3) + 1]);
    let before = broadcast(&world);

    let refused = rb(&world, "alice").await.unwrap_err();

    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert!(
        refused
            .message
            .contains(&format!("more than the {}", close_bound(3))),
        "{refused:?}"
    );
    assert_eq!(broadcast(&world), before, "the bucket stays whole");
}

#[scenario]
async fn a_batch_whose_bound_is_the_blocks_gas_exactly_stays_together_and_one_gas_less_splits() {
    let world = world_with_logs().await;
    more_closes(&world, 3);
    world
        .node
        .set_block_max_gas(i64::try_from(close_bound(5)).unwrap());

    let together = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        kinds_of(&together),
        ["delete_bucket", "close_deployments"],
        "{together}"
    );
    assert_eq!(shown_gas(&together, 1), close_bound(5), "{together}");
    world
        .node
        .set_block_max_gas(i64::try_from(close_bound(5) - 1).unwrap());

    let split = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        kinds_of(&split),
        ["delete_bucket", "close_deployments", "close_deployments"],
        "{split}"
    );
    assert_eq!(shown_gas(&split, 1), close_bound(4), "{split}");
    assert_eq!(shown_gas(&split, 2), close_bound(1), "{split}");
}

#[scenario]
async fn the_plan_of_rb_counts_only_the_hosting_accounts_own_entries_as_coming_back_to_it_in_their_denomination()
 {
    use aura_chain_sdk::aura::base::deposit::v1::Source;

    let world = world_with_logs().await;
    let alone = rb_plan(&world, "alice").await.unwrap();
    // A stranger deposits in `uakt` only when the account holds it already, from the owner's own
    // deposit, and at least the minimum.
    let owner = world.market.deployments()[0].owner.clone();
    entry_in(&world, 0, &owner, Source::Balance, "uakt", 3_000_000);
    let with_the_owners_akt = rb_plan(&world, "alice").await.unwrap();
    entry_in(
        &world,
        0,
        "aura1stranger",
        Source::Balance,
        "uact",
        7_000_000,
    );
    entry_in(
        &world,
        0,
        "aura1stranger",
        Source::Balance,
        "uakt",
        x_ports_substitute::market::MIN_DEPOSIT_AKT,
    );

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        planned["money"]["deployment_deposits_back"], alone["money"]["deployment_deposits_back"],
        "a stranger's entries return to the stranger, not to the hosting account: {planned}"
    );
    assert_eq!(
        planned["deployments"][0]["deposit"],
        alone["deployments"][0]["deposit"]
    );
    assert_eq!(
        planned["deployments"][0]["entries_of_others"],
        json!(2),
        "{planned}"
    );
    // The owner's own `uakt` entry comes back to it, in `uakt`, and is no stranger's.
    assert_eq!(
        planned["deployments"][0]["deposit_akt"],
        json!({"amount": "3000000", "denom": "uakt"}),
        "{planned}"
    );
    assert_eq!(
        planned["deployments"][1]["deposit_akt"],
        json!({"amount": "0", "denom": "uakt"}),
        "{planned}"
    );
    assert_eq!(
        planned["money"]["deployment_deposits_akt_back"],
        json!({"amount": "3000000", "denom": "uakt"}),
        "{planned}"
    );
    assert_eq!(
        with_the_owners_akt["deployments"][0]["entries_of_others"],
        json!(0),
        "the owner's entry is no entry of others: {with_the_owners_akt}"
    );
    assert!(
        planned["plan"]["steps"]
            .to_string()
            .contains("3000000 uakt"),
        "{planned}"
    );
    assert_eq!(
        alone["deployments"][0]["entries_of_others"],
        json!(0),
        "{alone}"
    );
    assert!(
        planned["plan"]["steps"]
            .to_string()
            .contains("return to their depositors"),
        "{planned}"
    );
}

/// The bound of a lone close, at most 1 186 500 gas (the worst row of the cut), is under the bound
/// of the delete, at least 2 670 000: a block that takes the delete takes every lone close. So
/// while `rb` still has the bucket to delete, a block too small for a close is refused naming the
/// delete, the first step that does not fit.
#[scenario]
async fn a_block_too_small_for_the_close_of_a_dusted_escrow_refuses_rb_naming_the_delete_first() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    dust(&world, 0, 16);
    let alone =
        ManagerStep::CloseDeployments.expected_gas_over(Path::Direct, &[Entries::plain(17)]);
    assert!(alone < delete_bound());
    world
        .node
        .set_block_max_gas(i64::try_from(alone - 1).unwrap());
    let before = broadcast(&world);

    let refused = rb(&world, "alice").await.unwrap_err();

    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert!(
        refused.message.contains("deleting the bucket"),
        "the delete is the first step over the block: {refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_lone_escrow_over_the_gas_of_a_block_refuses_the_repeat_of_rb_naming_its_close() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    // With no delete left (the bucket is destroyed), a close is the first step a small block
    // refuses: the escrow of a stranger-dusted deployment goes alone in its batch.
    let world = world_with_logs().await;
    dust(&world, 0, 16);
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);
    let first = rb(&world, "alice").await.unwrap();
    assert_eq!(first["state"], json!("destroyed"), "{first}");
    let target = format!("xs3://{}", first["bucket_ref"].as_str().unwrap());
    let alone =
        ManagerStep::CloseDeployments.expected_gas_over(Path::Direct, &[Entries::plain(17)]);
    world
        .node
        .set_block_max_gas(i64::try_from(alone - 1).unwrap());
    let before = broadcast(&world);

    let refused = rb_of(&world, &target, "alice").await.unwrap_err();

    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert!(
        refused.message.contains("closing the deployments"),
        "{refused:?}"
    );
    assert!(
        refused.message.contains(&format!("{alone} gas")),
        "the lone escrow's own bound: {refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn closes_are_batched_by_the_bound_of_the_entries_of_their_escrows() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    // 5 closes, the first escrow with 17 entries: the 5 together are 3 793 200 gas and a block
    // takes 3 500 000, so the 5th goes alone.
    more_closes(&world, 3);
    dust(&world, 0, 16);
    world.node.set_block_max_gas(3_500_000);
    let first_four = ManagerStep::CloseDeployments.expected_gas_over(
        Path::Direct,
        &[
            Entries::plain(17),
            Entries::plain(1),
            Entries::plain(1),
            Entries::plain(1),
        ],
    );
    assert_eq!(first_four, 3_133_200);

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        kinds_of(&planned),
        ["delete_bucket", "close_deployments", "close_deployments"],
        "{planned}"
    );
    assert_eq!(shown_gas(&planned, 1), 3_133_200, "{planned}");
    assert_eq!(shown_gas(&planned, 2), 750_000, "{planned}");
}

#[scenario]
async fn a_balance_entry_in_uakt_is_bounded_by_the_slope_of_another_denomination() {
    use aura_chain_sdk::aura::base::deposit::v1::Source;
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    let owner = world.market.deployments()[0].owner.clone();
    entry_in(&world, 0, &owner, Source::Balance, "uakt", 5);

    let planned = rb_plan(&world, "alice").await.unwrap();

    assert_eq!(
        shown_gas(&planned, 1),
        the_most(ManagerStep::CloseDeployments.expected_gas_over(
            Path::Direct,
            &[
                Entries {
                    balance: 1,
                    denom: 1
                },
                Entries::plain(1)
            ]
        )),
        "{planned}"
    );
}

// Step 14b-3: the owner's decision E1, the prepay of the escrow of each replica's deployment.

/// The hosting account of `acme` holds `uakt` and `uact` to spare, and the market's least deposit
/// is `least` `uact`.
fn hosting_funded(world: &ExampleWorld, least: u128) {
    world.market.set_min_deposit(least);
    hosting_with_funds_to_spare(world);
}

#[scenario]
async fn the_prepay_is_the_ceiling_price_times_the_blocks_of_the_period_in_each_deployment() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);

    // Without the flag it is 30 days: 432 000 blocks at 10 `uact` a block.
    let by_default = plan(&world, json!({"prepay": null}), "alice")
        .await
        .unwrap();
    let explicit = plan(&world, json!({"prepay": "30d"}), "alice")
        .await
        .unwrap();
    assert_eq!(by_default["prepay"], explicit["prepay"]);
    assert_eq!(
        by_default["prepay"],
        json!({
            "period": "30d",
            "blocks": "432000",
            "ceiling": {"amount": "4320000", "denom": "uact"},
            "minimum": {"amount": "500000", "denom": "uact"},
            "deposit": {"amount": "4320000", "denom": "uact"},
            "raised_to_minimum": false,
        })
    );
    for replica in [&by_default["primary"], &by_default["backups"][0]] {
        assert_eq!(
            replica["deployment"]["deposit"],
            json!({"amount": "4320000", "denom": "uact"})
        );
    }
    // The deposits and the ceilings of the reserves are what the hosting account pays in ACT.
    assert_eq!(
        by_default["funding"]["act_needed"],
        json!((2 * (4_320_000 + 4_320_000)).to_string())
    );

    // Hours and days, whole, at the block time of 6 s; a price that is no whole unit rounds up.
    let seven = plan(&world, json!({"prepay": "7d"}), "alice")
        .await
        .unwrap();
    assert_eq!(seven["prepay"]["blocks"], json!("100800"));
    assert_eq!(seven["prepay"]["deposit"]["amount"], json!("1008000"));
    let cheap = plan(
        &world,
        json!({"prepay": "30d", "max_price": "3.000001uact"}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(cheap["prepay"]["ceiling"]["amount"], json!("1296001"));
}

#[scenario]
async fn the_prepay_below_the_chains_minimum_is_raised_to_it_and_the_plan_says_so() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);

    let planned = plan(&world, json!({"prepay": "1h"}), "alice")
        .await
        .unwrap();

    // 600 blocks at 10 `uact` is 6 000, under the minimum of 500 000.
    assert_eq!(planned["prepay"]["ceiling"]["amount"], json!("6000"));
    assert_eq!(planned["prepay"]["deposit"]["amount"], json!("500000"));
    assert_eq!(planned["prepay"]["raised_to_minimum"], json!(true));
    assert_eq!(
        planned["primary"]["deployment"]["deposit"]["amount"],
        json!("500000")
    );
    let steps = planned["plan"]["steps"].to_string();
    assert!(
        steps.contains("deposit raised to the chain's minimum: 500000 uact instead of 6000 uact"),
        "{steps}"
    );

    // A prepay that is the minimum exactly is not raised and says nothing of it.
    hosting_funded(&world, 1_008_000);
    let exact = plan(&world, json!({"prepay": "7d"}), "alice")
        .await
        .unwrap();
    assert_eq!(exact["prepay"]["raised_to_minimum"], json!(false));
    assert!(
        !exact["plan"]["steps"]
            .to_string()
            .contains("raised to the chain's minimum")
    );
}

#[scenario]
async fn the_plan_says_the_prepay_is_a_ceiling_and_the_unspent_rest_comes_back_at_the_close() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);

    let planned = plan(&world, json!({"prepay": "30d"}), "alice")
        .await
        .unwrap();

    let steps = planned["plan"]["steps"].to_string();
    assert!(steps.contains("a ceiling"), "{steps}");
    assert!(steps.contains("lasts longer"), "{steps}");
    assert!(
        steps.contains("comes back at MsgCloseDeployment"),
        "{steps}"
    );
}

#[scenario]
async fn a_prepay_has_no_longest_period_and_only_one_that_overflows_is_refused() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);

    // No maximum: ten years is planned (the account's funds are another refusal).
    let ten_years = plan(&world, json!({"prepay": "3650d"}), "alice").await;
    if let Err(refused) = &ten_years {
        assert_ne!(refused.code, "period_invalid", "{refused:?}");
    }
    // The blocks times the price of the most expensive group overflow the amount.
    let refused = plan(
        &world,
        json!({"prepay": "200000000000d", "max_price": "10000000uact"}),
        "alice",
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "period_invalid", "{refused:?}");
}

#[scenario]
async fn mb_prepays_each_deployment_and_the_swap_covers_the_deposits_and_the_reserves() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 1_000_000, 100_000_000, 0);
    // 90 days: 12 960 000 `uact` in each escrow, so that the shortfall is over the module's
    // least mint.
    let request = json!({"prepay": "90d"});
    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    let needed = 2 * (12_960_000 + 4_320_000);
    assert_eq!(planned["funding"]["act_needed"], json!(needed.to_string()));
    let shortfall = needed - REPLICAS_ACT;
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!(shortfall.to_string())
    );

    let made = make(
        &world,
        json!({"prepay": "90d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(
        amount_of(&made["swap"]["amount"]),
        least_burn(shortfall, 1_000_000)
    );
    // Each escrow holds its prepay to the unit, and the close gives it back whole.
    let held = world.market.deployments();
    assert_eq!(held.len(), 2);
    for deployment in &held {
        assert_eq!(deployment.escrow(), 12_960_000);
    }
    let closing = rb_plan(&world, "alice").await.unwrap();
    assert_eq!(
        closing["money"]["deployment_deposits_back"]["amount"],
        json!("25920000")
    );
}

// Step 14b-3: the escrow of the replicas, shown by `bucket show` and funded by `bucket fund`.

const ATOMS: u128 = 1_000_000_000_000_000_000;

fn fund_request(period: &str) -> Value {
    json!({"bucket": "xs3://logs.acme", "for": period})
}

async fn fund_plan(
    world: &ExampleWorld,
    period: &str,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call(
            "s3.bucket.query.fund",
            fund_request(period),
            Some(key),
        ))
        .await
}

async fn fund(
    world: &ExampleWorld,
    request: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call("s3.bucket.command.fund", request, key))
        .await
}

/// A whole `mb` of `logs.acme` with an hour of prepay at the least deposit of `least` `uact`.
async fn logs_with_least_deposit(least: u128) -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(least);
    let made = make(&world, json!({}), "alice").await.unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");

    world
}

/// The price of the lease of the deployment `dseq`, in whole `uact` a block.
fn lease_price_of(world: &ExampleWorld, dseq: u64) -> u128 {
    let lease = world
        .market
        .leases()
        .into_iter()
        .find(|lease| lease.id.as_ref().is_some_and(|id| id.dseq == dseq))
        .expect("the deployment has a lease");

    lease.price.unwrap().amount.parse::<u128>().unwrap() / ATOMS
}

#[scenario]
async fn bucket_show_gives_each_escrow_as_the_chain_would_settle_it_and_its_runway_at_the_leases_price()
 {
    let world = logs_with_least_deposit(500_000).await;
    empty_blocks(&world, 100);

    let shown = flow_on(&world)
        .call(bucket_call("show", "logs.acme"))
        .await
        .unwrap();

    let escrows = shown["escrows"].as_array().unwrap();
    assert_eq!(escrows.len(), 2, "{shown}");
    let height = world.node.height();
    for (escrow, held) in escrows.iter().zip(world.market.deployments()) {
        let price = lease_price_of(&world, held.dseq);
        let drawn = price * u128::from(height - held.account.settled_at);
        let balance = 500_000 - drawn;
        assert_eq!(escrow["state"], json!("open"));
        assert_eq!(escrow["dseq"], json!(held.dseq.to_string()));
        assert_eq!(escrow["price_per_block"], json!(format!("{price}uact")));
        assert_eq!(
            escrow["balance"],
            json!({"amount": balance.to_string(), "denom": "uact"}),
            "{escrow}"
        );
        assert_eq!(
            escrow["runway_blocks"],
            json!((balance / price).to_string())
        );
        assert_eq!(
            escrow["runway_days"],
            json!(x_router_s3::period::days_text(balance / price))
        );
    }
}

/// An `mb` of an hour at 10 `uact` a block (6 000 each, the least deposit being 100), and then
/// 700 blocks: the leases draw 9 and 7 a block, so the escrows ran dry, though the chain stored
/// them as open (it settles only when something touches them).
async fn logs_that_ran_dry() -> ExampleWorld {
    let world = logs_with_least_deposit(100).await;
    empty_blocks(&world, 1_000);

    world
}

#[scenario]
async fn bucket_show_says_zero_days_for_an_escrow_that_ran_dry_with_its_stored_state_beside() {
    let world = logs_that_ran_dry().await;

    let shown = flow_on(&world)
        .call(bucket_call("show", "logs.acme"))
        .await
        .unwrap();

    for escrow in shown["escrows"].as_array().unwrap() {
        assert_eq!(escrow["state"], json!("open"), "{escrow}");
        assert_eq!(escrow["balance"]["amount"], json!("0"), "{escrow}");
        assert_eq!(escrow["runway_blocks"], json!("0"));
        assert_eq!(escrow["runway_days"], json!("0.0"));
    }
}

#[scenario]
async fn fund_deposits_the_price_times_the_blocks_into_each_escrow_in_one_hosting_exec() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let before: Vec<u128> = world
        .market
        .deployments()
        .iter()
        .map(|d| d.escrow())
        .collect();
    let prices: Vec<u128> = world
        .market
        .deployments()
        .iter()
        .map(|d| lease_price_of(&world, d.dseq))
        .collect();

    let planned = fund_plan(&world, "30d", "alice").await.unwrap();

    let deposits: Vec<u128> = prices.iter().map(|price| price * 432_000).collect();
    let listed: Vec<u128> = planned["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|replica| amount_of(&replica["deposit"]))
        .collect();
    assert_eq!(listed, deposits, "{planned}");
    assert_eq!(amount_of(&planned["total"]), deposits.iter().sum::<u128>());
    assert_eq!(planned["funding"]["swap"], json!(null));
    let transactions = planned["transactions"].as_array().unwrap();
    assert_eq!(transactions.len(), 1, "one batch of two escrows: {planned}");
    assert_eq!(transactions[0]["what"], json!("deposit_escrows"));
    assert_eq!(
        gas_of(&transactions[0]),
        x_router_s3::gas::ManagerStep::DepositEscrows
            .expected_gas_over(Path::Direct, &[x_router_s3::escrow::Entries::plain(1); 2])
    );
    let steps = planned["plan"]["steps"].to_string();
    assert!(
        steps.contains("price of the replica's lease times"),
        "{steps}"
    );

    let sent = broadcast(&world);
    let before_hosting = hosting_holds(&world, "uact");
    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "30d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        broadcast(&world) - sent,
        1,
        "one MsgHostingExec for both escrows"
    );
    for ((held, was), deposit) in world
        .market
        .deployments()
        .iter()
        .zip(&before)
        .zip(&deposits)
    {
        assert_eq!(held.escrow(), was + deposit);
    }
    assert_eq!(
        before_hosting - hosting_holds(&world, "uact"),
        deposits.iter().sum::<u128>()
    );
}

#[scenario]
async fn fund_refuses_a_period_that_is_none_before_the_chain_is_asked() {
    let world = logs_with_least_deposit(500_000).await;
    let asked = world.network.calls().len();

    for period in ["", "30", "0d", "1.5d", "99999999999999999999d"] {
        let refused = fund_plan(&world, period, "alice").await.unwrap_err();
        assert_eq!(refused.code, "period_invalid", "{period}: {refused:?}");
        assert!(refused.message.starts_with("--for: "), "{refused:?}");
    }
    assert_eq!(world.network.calls().len(), asked);
}

#[scenario]
async fn fund_skips_a_replica_with_no_lease_and_says_so() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    // A deployment of the bucket that no provider has leased yet.
    let held = world.market.deployments();
    world.market.add_deployment_of(
        &held[0].owner,
        held[0].dseq + 4096,
        9,
        held[0].hash.clone(),
        held[0].group.clone(),
    );

    let planned = fund_plan(&world, "30d", "alice").await.unwrap();

    let skipped = planned["skipped"].as_array().unwrap();
    assert!(!skipped.is_empty(), "{planned}");
    assert!(
        skipped[0]["reason"]
            .as_str()
            .unwrap()
            .contains("no active lease: nothing to fund")
    );
    assert!(
        planned["plan"]["steps"]
            .to_string()
            .contains("no active lease: nothing to fund")
    );
}

#[scenario]
async fn fund_tops_up_an_escrow_stored_as_open_that_ran_dry_and_warns_that_a_withdraw_comes_first()
{
    let world = logs_that_ran_dry().await;
    hosting_with_funds_to_spare(&world);

    let planned = fund_plan(&world, "1h", "alice").await.unwrap();

    let codes: Vec<&str> = planned["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["escrow_ran_dry"], "{planned}");
    assert!(
        planned["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("withdraw")
    );
    assert!(
        planned["replicas"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["ran_dry"] == json!(true))
    );

    // The top-up lands before any withdraw: the provider's withdraw then draws what the escrow
    // owes from the new deposit, and the deployment stays.
    fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1h", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();
    for held in world.market.deployments() {
        let provider = lease_provider_of(&world, held.dseq);
        let (market, owner, dseq) = (world.market.clone(), held.owner.clone(), held.dseq);
        let done = Cell::new(false);
        world.node.on_end_block(move |_height, bank| {
            if !done.replace(true) {
                market
                    .withdraw_lease(bank, &provider, &owner, dseq)
                    .unwrap();
            }
        });
    }
    empty_blocks(&world, 1);
    for held in world.market.deployments() {
        assert!(held.open, "the deployment {} stays", held.dseq);
        assert_eq!(
            held.account.state,
            x_ports_substitute::escrow::EscrowState::Open
        );
    }
}

#[scenario]
async fn fund_swaps_the_act_the_hosting_account_lacks_by_the_active_key_only() {
    let world = logs_with_least_deposit(500_000).await;
    world.node.set_blocks_with_time(true);
    hosting_with_funds_to_spare(&world);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![("uakt".to_owned(), 100_000_000), ("uact".to_owned(), 1_000)],
        ),
    );

    let planned = fund_plan(&world, "90d", "alice").await.unwrap();

    let total = amount_of(&planned["total"]);
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!((total - 1_000).to_string())
    );
    assert!(
        planned["funding"]["swap"]["burn_ceiling"].is_object(),
        "{planned}"
    );
    assert_eq!(planned["transactions"][0]["what"], json!("mint_act"));
    assert_eq!(gas_of(&planned["transactions"][0]), 140_000);
    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "90d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(
        amount_of(&made["swap"]["amount"]),
        least_burn(total - 1_000, 1_000_000)
    );
    assert_eq!(made["failure"], json!(null), "{made}");

    // A key that holds a grant is refused the swap with the hint, before anything is signed.
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![("uakt".to_owned(), 100_000_000), ("uact".to_owned(), 1_000)],
        ),
    );
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    let refused = fund_plan(&world, "90d", "bob").await.unwrap_err();
    assert_eq!(refused.code, "swap_needs_active_key", "{refused:?}");
}

// Step 14b-3: G2 for the swap and the create of `mb`.

#[scenario]
async fn the_swap_plans_its_bound_and_signs_the_gas_of_its_simulation_up_to_it() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 1_000_000, 100_000_000, 0);
    let planned = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();

    // The plan holds the bound of the swap, 140 000, whatever a simulation says.
    let swap = &planned["transactions"][0];
    assert_eq!(swap["what"], json!("swap"));
    assert_eq!(gas_of(swap), 140_000);
    assert_eq!(swap["gas_assumed"], json!(true));
    world.node.script_simulated_gas(vec![80_000]);
    let again = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();
    assert_eq!(digest_of(&planned), digest_of(&again));

    // The command simulates the swap right before it signs it: 80 000 times the adjustment of 1.5.
    world.node.script_simulated_gas(vec![80_000, 100_000]);
    let made = make(
        &world,
        json!({"prepay": "90d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(made["swap"]["transaction"]["gas_wanted"], json!(120_000));
    // The create, which follows the swap, is simulated then too: 100 000 times 1.5 is under its
    // bound of 170 000.
    assert_eq!(made["transaction"]["gas_wanted"], json!(150_000));

    // A simulation of the swap over the bound signs nothing.
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 1_000_000, 100_000_000, 0);
    world.node.script_simulated_gas(vec![140_001]);
    let refused = make(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "swap_gas_over_expected", "{refused:?}");
    assert_eq!(world.bme.pending(), 0);
}

#[scenario]
async fn the_create_plans_its_bound_signs_the_gas_of_its_simulation_up_to_it_and_the_digest_ignores_it()
 {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);
    world.node.script_simulated_gas(vec![80_000]);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(planned["transactions"][0]["what"], json!("create"));
    assert_eq!(gas_of(&planned["transactions"][0]), 170_000);
    world.node.script_simulated_gas(vec![150_000]);
    let other = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        digest_of(&planned),
        digest_of(&other),
        "no simulation in the digest"
    );

    // The command plans again, and signs the gas of that simulation times the adjustment.
    world.node.script_simulated_gas(vec![80_000, 80_000]);
    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();
    assert_eq!(made["transaction"]["gas_wanted"], json!(120_000));
    assert_eq!(made["transaction"]["gas_used"], json!(100_000));

    // Over its bound a simulation is refused by the plan, as before the swap.
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);
    world.node.script_simulated_gas(vec![170_001]);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "create_gas_over_expected", "{refused:?}");
}

// Fix round of step 14b-3: the escrows the chain closed with their deployments, the batches of
// `bucket fund` that stop, the numbers the chain cannot take, and the top-up of `mb`'s repeat.

/// The provider of each lease of the bucket withdraws what its lease has drawn at the next block
/// (`MsgWithdrawLease`): the settlement finds an escrow that ran dry overdrawn, and the chain
/// closes its deployment.
fn providers_withdraw(world: &ExampleWorld) {
    for held in world.market.deployments() {
        let provider = lease_provider_of(world, held.dseq);
        let (market, owner, dseq) = (world.market.clone(), held.owner.clone(), held.dseq);
        let done = Cell::new(false);
        world.node.on_end_block(move |_height, bank| {
            if !done.replace(true) {
                market
                    .withdraw_lease(bank, &provider, &owner, dseq)
                    .unwrap();
            }
        });
    }
    empty_blocks(world, 1);
}

#[scenario]
async fn fund_refuses_a_replica_whose_escrow_the_providers_withdraw_overdrew_and_the_chain_closed()
{
    use x_ports_substitute::escrow::EscrowState;

    let world = logs_that_ran_dry().await;
    hosting_with_funds_to_spare(&world);
    // The bucket has had a leader, so its replicas are retained when their deployments close.
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    providers_withdraw(&world);
    // What the chain leaves: the deployments closed with their escrows overdrawn, the leases out
    // of funds, and the replicas, which the bucket keeps, retained. No active deployment is left
    // that carries the state.
    for held in world.market.deployments() {
        assert!(!held.open, "the deployment {} is closed", held.dseq);
        assert_eq!(held.account.state, EscrowState::Overdrawn);
    }
    let shown = flow_on(&world)
        .call(bucket_call("show", "logs.acme"))
        .await
        .unwrap();
    assert_eq!(shown["replicas"].as_array().unwrap().len(), 2, "{shown}");
    for replica in shown["replicas"].as_array().unwrap() {
        assert_eq!(replica["replica_state"], json!("retained"), "{shown}");
    }

    let refused = fund_plan(&world, "30d", "alice").await.unwrap_err();

    assert_eq!(refused.code, "replica_escrow_unusable", "{refused:?}");
    assert!(
        refused.message.contains("x s3 bucket replace"),
        "{refused:?}"
    );
    assert!(refused.message.contains("primary"), "{refused:?}");
    assert!(refused.message.contains("overdrawn"), "{refused:?}");
    // The command refuses it too, before anything is signed.
    let sent = broadcast(&world);
    let refused = fund(&world, fund_request("30d"), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "replica_escrow_unusable", "{refused:?}");
    assert_eq!(broadcast(&world), sent);
}

/// `logs.acme` with a third replica at a place of its own, whose block takes one deposit only: the
/// three escrows are three batches. The third has a lease at 5 `uact` a block, scripted, and no
/// funds.
async fn logs_of_three_deposits_in_three_blocks() -> (ExampleWorld, u64) {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let held = world.market.deployments();
    let dseq = held[0].dseq + 4096;
    let mut group = held[0].group.clone();
    group.name = "backup-2".to_owned();
    world
        .market
        .add_deployment_of(&held[0].owner, dseq, 9, held[0].hash.clone(), group);
    let mut lease = world.market.leases()[0].clone();
    lease.id.as_mut().unwrap().dseq = dseq;
    lease.price = Some(aura_chain_sdk::cosmos::base::v1beta1::DecCoin {
        denom: "uact".to_owned(),
        amount: (5 * ATOMS).to_string(),
    });
    world.market.script_lease(lease);
    let one = ManagerStep::DepositEscrows.expected_gas_over(Path::Direct, &[Entries::plain(1)]);
    let two = ManagerStep::DepositEscrows.expected_gas_over(Path::Direct, &[Entries::plain(1); 2]);
    assert!(two > one);
    world.node.set_block_max_gas(i64::try_from(one).unwrap());

    (world, one)
}

fn escrow_of_place(world: &ExampleWorld, index: usize) -> u128 {
    world.market.deployments()[index].escrow()
}

#[scenario]
async fn a_failed_batch_of_fund_sends_no_later_one_and_lists_what_it_did_not_send() {
    let (world, one) = logs_of_three_deposits_in_three_blocks().await;
    let planned = fund_plan(&world, "1d", "alice").await.unwrap();
    assert_eq!(
        planned["transactions"].as_array().unwrap().len(),
        3,
        "{planned}"
    );
    let before: Vec<u128> = (0..3).map(|index| escrow_of_place(&world, index)).collect();
    // The first batch lands, the simulation of the second is over its bound.
    world.node.script_simulated_gas(vec![one, one + 1]);
    let sent = broadcast(&world);
    let hosting = hosting_holds(&world, "uact");

    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(
        made["failure"]["code"],
        json!("gas_over_expected"),
        "{made}"
    );
    let places = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|each| each["place"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(places(&made["funded"]), ["primary"], "{made}");
    assert_eq!(
        places(&made["not_funded"]),
        ["backup-1", "backup-2"],
        "{made}"
    );
    assert_eq!(made["outcome_unknown"], json!([]), "{made}");
    // One transaction went, and exactly the first deposit is on the chain.
    assert_eq!(broadcast(&world) - sent, 1);
    let first = amount_of(&made["funded"][0]["amount"]);
    assert_eq!(escrow_of_place(&world, 0), before[0] + first);
    assert_eq!(escrow_of_place(&world, 1), before[1]);
    assert_eq!(escrow_of_place(&world, 2), before[2]);
    assert_eq!(hosting - hosting_holds(&world, "uact"), first);
}

#[scenario]
async fn a_batch_of_fund_whose_outcome_is_unknown_is_listed_apart_with_its_hash_and_not_as_not_funded()
 {
    let (world, _) = logs_of_three_deposits_in_three_blocks().await;
    let planned = fund_plan(&world, "1d", "alice").await.unwrap();
    let before: Vec<u128> = (0..3).map(|index| escrow_of_place(&world, index)).collect();
    // The node takes the batches after the first, and no look finds them.
    let market = world.market.clone();
    let first = before[0];
    hide_transactions_when(&world, move || market.deployments()[0].escrow() > first);

    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"]["code"], json!("tx_not_included"), "{made}");
    let funded: Vec<&str> = made["funded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["place"].as_str().unwrap())
        .collect();
    assert_eq!(funded, ["primary"], "{made}");
    // The second batch may be on the chain: it is listed apart, with the hash of its transaction,
    // and never as a batch that was not sent.
    let unknown = made["outcome_unknown"].as_array().unwrap();
    assert_eq!(unknown.len(), 1, "{made}");
    assert!(
        names_a_transaction_hash(unknown[0]["transaction"].as_str().unwrap()),
        "{made}"
    );
    assert_eq!(unknown[0]["deposits"][0]["place"], json!("backup-1"));
    let landed = amount_of(&unknown[0]["deposits"][0]["amount"]);
    assert_eq!(
        escrow_of_place(&world, 1),
        before[1] + landed,
        "it is on the chain, so a repeat of the command would pay it twice"
    );
    let not_sent: Vec<&str> = made["not_funded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["place"].as_str().unwrap())
        .collect();
    assert_eq!(not_sent, ["backup-2"], "{made}");
    assert_eq!(escrow_of_place(&world, 2), before[2], "never sent");
}

#[scenario]
async fn a_lease_the_chain_answers_at_the_price_zero_is_node_answer_unreadable_not_a_panic() {
    let (world, _) = logs_of_three_deposits_in_three_blocks().await;
    let mut lease = world.market.leases().pop().unwrap();
    lease.price = Some(aura_chain_sdk::cosmos::base::v1beta1::DecCoin {
        denom: "uact".to_owned(),
        amount: "0".to_owned(),
    });
    // The scripted lease of the third replica is replaced by one at no price.
    let held = world.market.deployments();
    let dseq = held[2].dseq + 4096;
    let mut group = held[2].group.clone();
    group.name = "backup-3".to_owned();
    world
        .market
        .add_deployment_of(&held[2].owner, dseq, 9, held[2].hash.clone(), group);
    lease.id.as_mut().unwrap().dseq = dseq;
    world.market.script_lease(lease);

    let shown = flow_on(&world)
        .call(bucket_call("show", "logs.acme"))
        .await
        .unwrap_err();
    assert_eq!(shown.code, "node_answer_unreadable", "{shown:?}");
    let refused = fund_plan(&world, "1d", "alice").await.unwrap_err();
    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
}

#[scenario]
async fn fund_refuses_a_deposit_the_chain_cannot_take_in_an_int64() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);

    // 1e14 days of 14 400 blocks at 7 and 9 `uact` fit u64 and not an int64, which the chain's
    // `AuthorizeDeposits` reads the amount as.
    let refused = fund_plan(&world, "100000000000000d", "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "period_invalid", "{refused:?}");
    assert!(
        refused.message.contains("9223372036854775807"),
        "{refused:?}"
    );
    assert!(refused.message.starts_with("--for: "), "{refused:?}");
}

#[scenario]
async fn mb_refuses_a_prepay_the_chain_cannot_take_in_an_int64() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);

    // 10 000 000 `uact` a block for 1e8 days: 1.44e19, over an int64 and under a u64.
    let refused = plan(
        &world,
        json!({"prepay": "100000000d", "max_price": "10000000uact"}),
        "alice",
    )
    .await
    .unwrap_err();

    assert_eq!(refused.code, "period_invalid", "{refused:?}");
    assert!(
        refused.message.contains("9223372036854775807"),
        "{refused:?}"
    );
    assert!(refused.message.starts_with("--prepay: "), "{refused:?}");
}

#[scenario]
async fn the_plan_of_mb_says_the_swap_covers_the_deposit_only_when_it_plans_one() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);
    let without = plan(&world, json!({"prepay": "30d"}), "alice")
        .await
        .unwrap();
    assert_eq!(without["funding"]["swap"], json!(null));
    let steps = without["plan"]["steps"].to_string();
    assert!(!steps.contains("the swap covers it"), "{steps}");
    assert!(steps.contains("no swap is needed for it"), "{steps}");

    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 1_000_000, 100_000_000, 0);
    let with = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();
    assert_ne!(with["funding"]["swap"], json!(null));
    let steps = with["plan"]["steps"].to_string();
    assert!(
        steps.contains("the swap above covers what the hosting account lacks of it"),
        "{steps}"
    );
}

// The repeat of `mb` tops up the escrows of the replicas it holds (the owner's decision E1, the
// lead's reading (a)): the lease's price times the blocks of `--prepay`, less the funds the escrow
// stores, which change only at a settlement.

fn top_up_of(planned: &Value, place: &str) -> Value {
    planned["top_ups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|each| each["place"] == json!(place))
        .unwrap_or_else(|| panic!("no top-up of {place}: {planned}"))
        .clone()
}

#[scenario]
async fn a_repeat_right_after_a_finished_mb_tops_up_nothing_and_sends_nothing() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let sent = broadcast(&world);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    for place in ["primary", "backup-1"] {
        let each = top_up_of(&planned, place);
        assert_eq!(each["top_up"]["amount"], json!("0"), "{each}");
        assert_eq!(each["stored_funds"]["amount"], json!("500000"), "{each}");
    }
    assert_eq!(planned["transactions"], json!([]), "{planned}");
    let steps = planned["plan"]["steps"].to_string();
    assert!(steps.contains("nothing to top up"), "{steps}");
    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();
    assert_eq!(made["topped_up"], json!([]), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(broadcast(&world), sent, "a finished repeat sends nothing");
}

#[scenario]
async fn a_repeat_with_a_longer_prepay_tops_up_the_difference_against_the_stored_funds_exactly() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    // The leases draw on, and nothing settles the escrows: the funds they store stay 500 000.
    empty_blocks(&world, 2_000);
    let held = world.market.deployments();
    let targets: Vec<u128> = held
        .iter()
        .map(|each| lease_price_of(&world, each.dseq) * 1_296_000)
        .collect();
    let topups: Vec<u128> = targets.iter().map(|target| target - 500_000).collect();
    let hosting = hosting_holds(&world, "uact");
    let sent = broadcast(&world);

    let planned = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();

    for (place, (target, topup)) in ["primary", "backup-1"]
        .into_iter()
        .zip(targets.iter().zip(&topups))
    {
        let each = top_up_of(&planned, place);
        assert_eq!(amount_of(&each["target"]), *target, "{each}");
        assert_eq!(amount_of(&each["stored_funds"]), 500_000, "{each}");
        assert_eq!(amount_of(&each["top_up"]), *topup, "{each}");
    }
    let kinds: Vec<&str> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["deposit_escrows"], "{planned}");
    assert_eq!(
        gas_of(&planned["transactions"][0]),
        x_router_s3::gas::ManagerStep::DepositEscrows
            .expected_gas_over(Path::Direct, &[x_router_s3::escrow::Entries::plain(1); 2])
    );
    let steps = planned["plan"]["steps"].to_string();
    assert!(
        steps.contains("unsettled draws"),
        "the sentence of the stored funds: {steps}"
    );
    assert!(steps.contains("x s3 bucket fund"), "{steps}");
    assert_eq!(
        planned["funding"]["act_needed"],
        json!(topups.iter().sum::<u128>().to_string())
    );

    let made = make(
        &world,
        json!({"prepay": "90d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        broadcast(&world) - sent,
        1,
        "one MsgHostingExec of both deposits"
    );
    let listed: Vec<u128> = made["topped_up"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| amount_of(&each["amount"]))
        .collect();
    assert_eq!(listed, topups, "{made}");
    for (index, topup) in topups.iter().enumerate() {
        assert_eq!(escrow_of_place(&world, index), 500_000 + topup);
    }
    assert_eq!(
        hosting - hosting_holds(&world, "uact"),
        topups.iter().sum::<u128>()
    );
    // The stored funds are the target now: a repeat tops up nothing.
    let again = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();
    assert_eq!(again["transactions"], json!([]), "{again}");
}

#[scenario]
async fn a_repeat_tops_up_an_escrow_stored_as_open_that_ran_dry_and_warns() {
    let world = logs_that_ran_dry().await;
    hosting_with_funds_to_spare(&world);

    let planned = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();

    let codes: Vec<&str> = planned["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"escrow_ran_dry"), "{planned}");
    for place in ["primary", "backup-1"] {
        let each = top_up_of(&planned, place);
        assert_eq!(each["ran_dry"], json!(true), "{each}");
        assert_eq!(each["state"], json!("open"), "{each}");
        assert_eq!(amount_of(&each["stored_funds"]), 6_000, "{each}");
        assert_eq!(
            amount_of(&each["top_up"]),
            amount_of(&each["target"]) - 6_000,
            "{each}"
        );
    }
}

#[scenario]
async fn a_repeat_refuses_an_escrow_the_chain_stored_as_overdrawn_or_closed_and_points_to_replace()
{
    use x_ports_substitute::escrow::EscrowState;

    for state in [EscrowState::Overdrawn, EscrowState::Closed] {
        let world = logs_with_least_deposit(500_000).await;
        hosting_with_funds_to_spare(&world);
        let held = world.market.deployments();
        world
            .market
            .script_escrow_state(&held[1].owner, held[1].dseq, state);

        let refused = plan(&world, json!({"prepay": "90d"}), "alice")
            .await
            .unwrap_err();

        assert_eq!(refused.code, "replica_escrow_unusable", "{refused:?}");
        assert!(
            refused.message.contains("x s3 bucket replace"),
            "{refused:?}"
        );
        assert!(refused.message.contains("backup-1"), "{refused:?}");
    }
}

#[scenario]
async fn a_delegated_key_tops_up_through_the_hosting_grant_that_lists_the_deposit() {
    use prost::Name;
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let deposit = aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit::type_url();
    let world = world_of_pulumi_scoped(true, true, std::slice::from_ref(&deposit));
    let made = make(&world, json!({"max_price": "10uact"}), "pulumi")
        .await
        .unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
    hosting_with_funds_to_spare(&world);
    let longer = json!({"max_price": "10uact", "prepay": "90d"});

    // The grant lists no `MsgAccountDeposit`: the plan names it, and the command signs nothing.
    let seen = plan(&world, longer.clone(), "pulumi").await.unwrap();
    assert_eq!(seen["hosting"]["grant"], json!("missing"), "{seen}");
    assert_eq!(seen["hosting"]["lacking"], json!([deposit]), "{seen}");
    let sent = broadcast(&world);
    let refused = make(&world, longer.clone(), "pulumi").await.unwrap_err();
    assert_eq!(refused.code, "hosting_grant_missing", "{refused:?}");
    assert!(refused.message.contains(&deposit), "{refused:?}");
    assert_eq!(broadcast(&world), sent);

    let alice = substitute_public_key("alice").address();
    let pulumi = substitute_public_key("pulumi").address();
    let mut listed: Vec<String> = inner_types()
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each.as_str().unwrap().to_owned())
        .collect();
    listed.push(aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit::type_url());
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &listed, None);
    let planned = plan(&world, longer.clone(), "pulumi").await.unwrap();
    assert_eq!(
        gas_of(&planned["transactions"][0]),
        ManagerStep::DepositEscrows.expected_gas_over(Path::Exec, &[Entries::plain(1); 2]),
        "{planned}"
    );
    let before: Vec<u128> = (0..2).map(|index| escrow_of_place(&world, index)).collect();

    let made = make(
        &world,
        json!({"max_price": "10uact", "prepay": "90d", "plan_digest": digest_of(&planned)}),
        "pulumi",
    )
    .await
    .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    for (index, each) in made["topped_up"].as_array().unwrap().iter().enumerate() {
        // The deposit is the target of 90 days at the price of the lease less what the escrow
        // stored, exactly, and the escrow holds the target after it.
        let dseq = world.market.deployments()[index].dseq;
        let target = lease_price_of(&world, dseq) * 1_296_000;
        assert_eq!(amount_of(&each["amount"]), target - before[index]);
        assert_eq!(escrow_of_place(&world, index), target);
    }
    assert_eq!(made["topped_up"].as_array().unwrap().len(), 2, "{made}");
}

// Step 14b-4a: the leftovers of the repeat of `mb`, its swaps and its top-ups.

#[scenario]
async fn the_refund_of_a_paused_deployments_close_counts_against_what_the_hosting_account_lacks() {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(5_000_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    // What the close of the paused deployment returns: the funds its escrow stores.
    let refund = escrow_of_place(&world, 0);
    assert!(0 < refund && refund < 5_000_000, "{refund}");

    // The deployment is made again with a deposit of 5 000 000 `uact`, and the replica declared
    // at it takes the ceiling of its reserve, 432 000 blocks at 10 `uact`, from the account.
    let to_pay = 5_000_000 + 4_320_000;
    hosting_with_funds_to_spare(&world);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        planned["funding"]["act_needed"],
        json!((to_pay - refund).to_string()),
        "the close comes before the new deployment, and gives its funds back first: {planned}"
    );

    // An account that holds exactly that has no shortfall and needs no swap.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), to_pay - refund),
            ],
        ),
    );
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["swap"], json!(null), "{made}");
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(
        sent(&world, &made),
        ["close", "deploy", "lease", "declare", "update"]
    );
}

#[scenario]
async fn the_plan_reads_the_ledger_before_the_balance_it_counts() {
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);

    plan(&world, json!({}), "alice").await.unwrap();

    // The balance of `uact` is read again after the ledger, and that read is the one counted: a
    // swap that settles between the two reads is counted twice and never not at all, so a
    // command sent without a digest cannot burn AKT twice.
    let bodies: Vec<String> = world
        .network
        .calls()
        .iter()
        .map(|call| String::from_utf8_lossy(&call.body).to_lowercase())
        .collect();
    let ledger = bodies
        .iter()
        .position(|body| body.contains("aura.bme.v1.query/ledgerrecords"))
        .expect("the ledger is read");
    let last_act_balance = bodies
        .iter()
        .rposition(|body| body.contains("spendablebalancebydenom") && body.contains("75616374"))
        .expect("the balance of uact is read");
    assert!(ledger < last_act_balance, "{ledger} {last_act_balance}");
}

/// A repeat whose first call made the bucket, whose second swapped for the shortfall of 17 640 000
/// `uact` of the 18 640 000 the replicas take and was not answered by an epoch block, and whose
/// account was then emptied of ACT: the swap that waits covers all but about 1 000 000 `uact`.
async fn repeat_with_a_swap_that_waits_and_covers_all_but_a_part() -> (ExampleWorld, u128) {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    // No minimum of a mint, so that a swap for what is left is sized by what it lacks.
    world.bme.set_min_mint(0);
    first_mb_stopped_after_the_create(&world, &unlock).await;
    world.node.set_blocks_with_time(false);
    let second = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    assert_eq!(
        second["failure"]["code"],
        json!("swap_not_settled"),
        "{second}"
    );
    assert_eq!(world.bme.pending(), 1);
    let akt = akt_of(&world, &account_of_hosting());
    let burned = 100_000_000 - akt;
    assert_eq!(burned, least_burn(17_640_000, 1_000_000));
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), akt), ("uact".to_owned(), 0)]),
    );

    (world, burned)
}

#[scenario]
async fn a_repeat_waits_for_the_swap_that_waits_and_swaps_exactly_what_the_account_then_lacks() {
    for how in ["settles", "cancelled", "never_settles"] {
        let (world, burned) = repeat_with_a_swap_that_waits_and_covers_all_but_a_part().await;
        let request = json!({"max_price": "10uact"});
        match how {
            "settles" => world.node.set_blocks_with_time(true),
            "cancelled" => {
                world.node.set_blocks_with_time(true);
                let bme = world.bme.clone();
                world.node.on_end_block(move |_height, _bank| {
                    if bme.pending() > 0 {
                        bme.set_min_mint(u128::MAX);
                    }
                });
            }
            _ => {}
        }
        let planned = plan(&world, request.clone(), "alice").await.unwrap();
        let counted = received_of(burned, 1_000_000);
        assert_eq!(
            planned["funding"]["act_incoming"],
            json!(counted.to_string()),
            "{how}: {planned}"
        );
        assert_eq!(
            planned["funding"]["act_shortfall"],
            json!((18_640_000 - counted).to_string()),
            "{how}: {planned}"
        );
        let before = broadcast(&world);
        let mut with_digest = request;
        with_digest["plan_digest"] = digest_of(&planned);

        let second = make(&world, with_digest, "alice")
            .await
            .unwrap_or_else(|error| panic!("{how}: the bucket exists, so an answer: {error:?}"));

        if how == "settles" {
            // The swap that waited gave `got`, and the swap of this call covers what the account
            // then lacks of the 18 640 000: no `swap_fell_short`, and no more than that.
            let got = received_of(burned, 1_000_000);
            assert_eq!(second["failure"], json!(null), "{second}");
            assert_eq!(second["unfinished"], json!(null), "{second}");
            assert_eq!(
                amount_of(&second["swap"]["amount"]),
                least_burn(18_640_000 - got, 1_000_000),
                "{second}"
            );
            assert_eq!(
                sent(&world, &second),
                ["swap", "deploy", "lease", "lease", "declare", "update"]
            );
            continue;
        }
        // The swap that waits is cancelled or does not settle: an answer, with no swap of this
        // call sent and nothing of the replicas.
        let code = if how == "cancelled" {
            "swap_cancelled"
        } else {
            "swap_not_settled"
        };
        assert_eq!(second["failure"]["code"], json!(code), "{how}: {second}");
        assert_eq!(second["swap"], json!(null), "{how}: {second}");
        assert_eq!(second["replica_transactions"], json!([]), "{how}");
        assert_eq!(broadcast(&world), before, "{how}: no swap was sent");
    }
}

#[scenario]
async fn a_pending_swap_whose_mint_is_under_the_modules_minimum_counts_for_no_act() {
    let (world, _) = repeat_with_a_swap_that_waits_and_covers_all_but_a_part().await;
    // The module's minimum rises above what the swap that waits mints: it would cancel it.
    world.bme.set_min_mint(30_000_000);

    let planned = plan(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();

    let pending = planned["funding"]["pending_swaps"].as_array().unwrap();
    assert_eq!(pending.len(), 1, "{planned}");
    assert_eq!(pending[0]["act_incoming"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["act_incoming"], json!("0"));
    assert_eq!(planned["funding"]["act_shortfall"], json!("18640000"));
}

/// The node, except that a transaction it is sent is taken at `check_tx` and its block refuses it
/// at the ante handler, which takes no fee and writes nothing: the node behind it never sees it.
struct AnteHandlerRefusesInTheBlock(Rc<x_ports_substitute::SubstituteNode>);

impl x_ports_substitute::SubstituteServer for AnteHandlerRefusesInTheBlock {
    fn answer(
        &self,
        call: &x_ports_substitute::network::ReceivedCall,
    ) -> x_ports_substitute::network::ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        let result = match parsed["method"].as_str() {
            Some("broadcast_tx_sync") => {
                json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": "AA"})
            }
            Some("tx") => json!({
                "hash": "AA", "height": "1201", "index": 0,
                "tx_result": {
                    "code": 32, "data": null, "codespace": "sdk", "info": "",
                    "log": "account sequence mismatch, expected 1, got 0",
                    "gas_wanted": "150000", "gas_used": "0", "events": [],
                },
            }),
            _ => return self.0.answer(call),
        };

        x_ports_substitute::network::ServerAnswer::Answer(x_ports::network::HttpAnswer {
            status: 200,
            body: serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "result": result}))
                .unwrap(),
        })
    }
}

#[scenario]
async fn a_swap_the_block_refused_before_its_fee_was_taken_is_an_error_of_a_repeat() {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    first_mb_stopped_after_the_create(&world, &unlock).await;
    let rpc = world.networks()[0].rpc.clone();
    world.network.place(
        &rpc,
        Rc::new(AnteHandlerRefusesInTheBlock(world.node.clone())),
    );
    let before = broadcast(&world);

    // The swap changed nothing and paid no fee, so there is nothing to answer for: with a fee
    // taken (`a_swap_of_a_repeat_that_stops_after_its_broadcast_is_an_answer_whatever_stopped_it`)
    // it is an answer.
    let refused = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_refused", "{refused:?}");
    assert!(refused.message.contains("paid no fee"), "{refused:?}");
    assert_eq!(broadcast(&world) - before, 1, "the swap, and nothing after");
    assert_eq!(world.bme.pending(), 0);
}

#[scenario]
async fn the_key_that_may_not_swap_is_refused_before_the_oracle_is_asked() {
    let world = ExampleWorld::new();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let (bob, by_bob) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    // The oracle's price cannot be used, which any question to it would say.
    world.bme.set_price_healthy(false);

    for refused in [
        plan(&world, by_bob.clone(), "bob").await.unwrap_err(),
        make(&world, by_bob, "bob").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "swap_needs_active_key", "{refused:?}");
    }
    nothing_was_sent(&world);
}

#[scenario]
async fn the_place_of_a_paused_deployment_stays_in_the_answer_when_the_deployments_after_its_close_are_refused()
 {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);
    // The ACT of the hosting account is gone once the paused deployment is closed: the batch of
    // the new deployments is refused when the key simulates it.
    let (market, account) = (
        world.market.clone(),
        x_ports::chain::identity::hosting_account(1),
    );
    world.node.on_end_block(move |_height, bank| {
        if !market.deployments()[0].open {
            let held = bank.balance(&account, "uact");
            if held > 0 {
                bank.take(&account, "uact", held).ok();
            }
        }
    });

    let made = make(&world, json!({}), "alice").await.expect("an answer");

    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    assert_eq!(sent(&world, &made), ["close"]);
    // The place keeps the deployment it had, closed, and not the sequence of the one that was
    // never made.
    let replicas = made["replicas"].as_array().unwrap();
    assert_eq!(replicas.len(), 2, "{made}");
    assert_eq!(replicas[0]["dseq"], json!(held.dseq.to_string()), "{made}");
    assert_eq!(replicas[0]["state"], json!("closed"), "{made}");
    assert_eq!(replicas[1]["state"], json!("open"), "{made}");
}

#[scenario]
async fn the_blocks_gas_limit_is_checked_against_the_create_the_plan_assumes() {
    let world = ExampleWorld::without_buckets();
    hosting_funded(&world, 500_000);
    let unlimited = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(unlimited["transactions"][0]["what"], json!("create"));
    let create_bound = gas_of(&unlimited["transactions"][0]);

    // A limit one below the create's bound, which is under the bound of the deployments.
    world
        .node
        .set_block_max_gas(i64::try_from(create_bound - 1).unwrap());
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();

    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert!(
        refused.message.contains("the creation of the bucket"),
        "{refused:?}"
    );
    assert!(
        refused.message.contains(&create_bound.to_string()),
        "{refused:?}"
    );
}

#[scenario]
async fn the_create_after_a_swap_signs_its_bound_when_its_simulation_times_the_adjustment_is_over_it()
 {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 1_000_000, 100_000_000, 0);
    // The swap's simulation, and the create's: 120 000 is under the create's bound of 170 000,
    // and its adjusted gas, 180 000, is over it.
    world.node.script_simulated_gas(vec![80_000, 120_000]);

    let made = make(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();

    assert_eq!(made["swap"]["transaction"]["gas_wanted"], json!(120_000));
    assert_eq!(made["transaction"]["gas_wanted"], json!(170_000), "{made}");
    assert_eq!(
        amount_of(&made["transaction"]["fee"]),
        u128::from(170_000_u64.div_ceil(40))
    );
}

#[scenario]
async fn the_top_up_of_a_repeat_signs_the_gas_of_its_simulation_up_to_its_bound_and_never_above() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let longer = json!({"prepay": "90d"});
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();
    let bound = gas_of(&planned["transactions"][0]);
    assert_eq!(
        bound,
        ManagerStep::DepositEscrows.expected_gas_over(Path::Direct, &[Entries::plain(1); 2])
    );
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);

    // A simulation above the bound signs nothing.
    world.node.script_simulated_gas(vec![bound + 1]);
    let sent = broadcast(&world);
    let refused = make(&world, request.clone(), "alice").await.unwrap();
    assert_eq!(
        refused["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{refused}"
    );
    assert_eq!(refused["topped_up"], json!([]), "{refused}");
    assert_eq!(broadcast(&world), sent);

    // A simulation whose adjusted gas is above the bound signs exactly the bound.
    let used = bound * 4 / 5;
    assert!(used <= bound && bound < (used * 3).div_ceil(2));
    world.node.script_simulated_gas(vec![used]);
    let made = make(&world, request, "alice").await.unwrap();
    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["replica_transactions"][0]["gas_wanted"], json!(bound));
    assert_eq!(
        amount_of(&made["replica_transactions"][0]["fee"]),
        u128::from(bound.div_ceil(40))
    );
}

#[scenario]
async fn a_repeat_whose_top_ups_take_more_act_than_the_account_holds_swaps_for_them() {
    let world = logs_with_least_deposit(500_000).await;
    world.node.set_blocks_with_time(true);
    let held = world.market.deployments();
    let topups: Vec<u128> = held
        .iter()
        .map(|each| lease_price_of(&world, each.dseq) * 1_296_000 - 500_000)
        .collect();
    let needed: u128 = topups.iter().sum();
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 1_000_000),
            ],
        ),
    );
    let longer = json!({"prepay": "90d"});

    let planned = plan(&world, longer.clone(), "alice").await.unwrap();

    assert_eq!(planned["funding"]["act_needed"], json!(needed.to_string()));
    assert_eq!(
        planned["funding"]["act_shortfall"],
        json!((needed - 1_000_000).to_string()),
        "{planned}"
    );
    let kinds: Vec<&str> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["swap", "deposit_escrows"], "{planned}");
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);

    let made = make(&world, request, "alice").await.unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        amount_of(&made["swap"]["amount"]),
        least_burn(needed - 1_000_000, 1_000_000)
    );
    for (index, topup) in topups.iter().enumerate() {
        assert_eq!(escrow_of_place(&world, index), 500_000 + topup);
    }
}

#[scenario]
async fn the_bound_of_a_top_up_counts_every_entry_of_the_escrow_it_goes_to() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    // Three strangers deposit into the primary's escrow: it holds four entries.
    dust(&world, 0, 3);

    let planned = plan(&world, json!({"prepay": "90d"}), "alice")
        .await
        .unwrap();

    assert_eq!(
        gas_of(&planned["transactions"][0]),
        ManagerStep::DepositEscrows
            .expected_gas_over(Path::Direct, &[Entries::plain(4), Entries::plain(1)]),
        "{planned}"
    );
}

#[scenario]
async fn a_top_up_over_an_int64_is_refused_and_a_target_over_it_that_needs_none_is_not() {
    // The lease of the backup is scripted at 2e14 `uact` a block, which no bid of the group's
    // price makes: 432 000 blocks of it are 8.6e19, over an int64 and under a u128.
    let price = 200_000_000_000_000 * ATOMS;
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let backup = world.market.deployments()[1].clone();
    world.market.script_lease_price(backup.dseq, price);

    let refused = plan(&world, json!({"prepay": "30d"}), "alice")
        .await
        .unwrap_err();

    assert_eq!(refused.code, "period_invalid", "{refused:?}");
    assert!(
        refused.message.contains("9223372036854775807"),
        "{refused:?}"
    );
    assert!(refused.message.starts_with("--prepay: "), "{refused:?}");

    // An escrow that stores more than the target needs no deposit, so the amount the chain
    // reads as an int64 is not in question, though the target is over it.
    world.market.deposit_entry(
        &backup.owner,
        backup.dseq,
        x_ports_substitute::escrow::EscrowEntry::of_balance(
            "aura1stranger0",
            100_000_000_000_000_000_000,
            9,
        ),
    );
    let planned = plan(&world, json!({"prepay": "30d"}), "alice")
        .await
        .unwrap();
    let each = top_up_of(&planned, "backup-1");
    assert!(
        amount_of(&each["target"]) > 9_223_372_036_854_775_807,
        "{each}"
    );
    assert_eq!(each["top_up"]["amount"], json!("0"), "{each}");
}

// Step 14b-4a, fix round: the ACT of a swap that waits is counted at the oracle's price, and a
// paused deployment's close gives back only what the hosting account paid.

#[scenario]
async fn a_repeat_after_an_unsettled_swap_with_only_the_akt_the_first_plan_asked_finishes_with_no_swap()
 {
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let first_plan = plan(&world, json!({}), "alice").await.unwrap();
    let ceiling = amount_of(&first_plan["funding"]["swap"]["burn_ceiling"]);
    replica_deposits_in_act(&world, 20_000_000, ceiling, 0);
    let first = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(first.code, "swap_not_settled", "{first:?}");
    let burned = ceiling - akt_of(&world, &account_of_hosting());
    assert_eq!(burned, least_burn(20_000_000, 1_000_000));
    world.node.set_blocks_with_time(true);

    // The swap that waits gives what the steps take at the oracle's price: the repeat swaps
    // nothing, and the AKT the first plan asked is all it needs.
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let incoming = received_of(burned, 1_000_000);
    assert_eq!(
        planned["funding"]["act_incoming"],
        json!(incoming.to_string()),
        "{planned}"
    );
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["swap"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(akt_of(&world, &account_of_hosting()), ceiling - burned);
}

#[scenario]
async fn a_key_that_may_not_swap_plans_a_new_bucket_whose_swap_that_waits_covers_what_it_pays() {
    let (world, burned) = first_mb_whose_swap_did_not_settle().await;
    world.node.set_blocks_with_time(true);
    let (bob, by_bob) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );

    // No swap is left to make, so the key that may not make one is refused nothing.
    let planned = plan(&world, by_bob, "bob").await.unwrap();

    assert_eq!(
        planned["funding"]["act_incoming"],
        json!(received_of(burned, 1_000_000).to_string()),
        "{planned}"
    );
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
}

#[scenario]
async fn a_swap_that_waits_raised_to_the_modules_minimum_counts_all_its_act_and_no_second_swap_follows()
 {
    let world = ExampleWorld::without_buckets();
    replica_deposits_in_act(&world, 4_000_000, 100_000_000, 0);
    let first_plan = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(first_plan["funding"]["act_shortfall"], json!("4000000"));
    assert_eq!(
        first_plan["funding"]["swap"]["raised_to_min_mint"],
        json!(true),
        "{first_plan}"
    );
    assert!(
        !first_plan["plan"]["steps"]
            .to_string()
            .contains("after the swaps that wait have settled"),
        "no swap waits, so the swap is not sized again: {first_plan}"
    );
    let first = make(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(first.code, "swap_not_settled", "{first:?}");
    world.node.set_blocks_with_time(true);

    // The minimum mint, 10 000 000 `uact`, less the spread of 25 basis points: 9 975 000.
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    assert_eq!(
        planned["funding"]["act_incoming"],
        json!("9975000"),
        "{planned}"
    );
    assert_eq!(planned["funding"]["act_shortfall"], json!("0"), "{planned}");
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["swap"], json!(null), "{made}");
    assert_eq!(made["unfinished"], json!(null), "{made}");
    assert_eq!(
        akt_of(&world, &account_of_hosting()),
        90_000_000,
        "the AKT was burned once"
    );
}

#[scenario]
async fn a_paused_deployments_close_gives_back_only_the_hosting_accounts_own_entries() {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(5_000_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    let own = escrow_of_place(&world, 0);
    // A stranger deposits into the paused escrow: its entry goes back to the stranger.
    dust(&world, 0, 1);
    assert_eq!(
        escrow_of_place(&world, 0),
        own + x_ports_substitute::market::MIN_DEPOSIT
    );

    hosting_with_funds_to_spare(&world);
    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["funding"]["act_needed"],
        json!((5_000_000 + 4_320_000 - own).to_string()),
        "{planned}"
    );
}

#[scenario]
async fn a_key_that_may_not_swap_meets_the_oracle_first_when_a_swap_waits() {
    let (world, _) = first_mb_whose_swap_did_not_settle().await;
    let (bob, by_bob) = bob_of_acme(&world);
    world.node.set_grant(
        &substitute_public_key("alice").address(),
        &bob,
        &x_ports::chain::grants::hosting_exec_type_url(),
        None,
    );
    world.bme.set_price_healthy(false);

    // With a swap that waits the plan needs the oracle to know whether any swap is left, and
    // only a swap that is left may be refused to the key.
    for refused in [
        plan(&world, by_bob.clone(), "bob").await.unwrap_err(),
        make(&world, by_bob, "bob").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "swap_price_unavailable", "{refused:?}");
    }
}

#[scenario]
async fn the_swap_after_the_waits_is_what_the_account_then_lacks_at_the_price_of_the_moment() {
    // The oracle's price rises while the swap that waits settles: it gives more than the plan
    // counted. At 1.10 it gives all the steps take and nothing is swapped; at 1.03 the account
    // lacks 18 640 000 less what it gave, and the swap of the call is sized for that, exactly.
    for (price, swaps) in [(1_100_000, false), (1_030_000, true)] {
        let (world, burned) = repeat_with_a_swap_that_waits_and_covers_all_but_a_part().await;
        world.node.set_blocks_with_time(true);
        let bme = world.bme.clone();
        world.node.on_end_block(move |_height, _bank| {
            if bme.pending() > 0 {
                bme.set_akt_price(price);
            }
        });
        let request = json!({"max_price": "10uact"});
        let planned = plan(&world, request.clone(), "alice").await.unwrap();
        assert!(
            planned["plan"]["steps"].to_string().contains(
                "after the swaps that wait have settled, the command swaps what the hosting \
                 account then still lacks of what the steps take, at most that burn, or nothing"
            ),
            "{planned}"
        );
        let mut with_digest = request;
        with_digest["plan_digest"] = digest_of(&planned);

        let second = make(&world, with_digest, "alice").await.unwrap();

        let got = received_of(burned, price);
        assert_eq!(second["failure"], json!(null), "{price}: {second}");
        assert_eq!(second["unfinished"], json!(null), "{price}: {second}");
        if swaps {
            assert!(got < 18_640_000);
            assert_eq!(
                amount_of(&second["swap"]["amount"]),
                least_burn(18_640_000 - got, price),
                "{second}"
            );
        } else {
            assert!(got >= 18_640_000);
            assert_eq!(second["swap"], json!(null), "{second}");
            assert_eq!(
                sent(&world, &second),
                ["deploy", "lease", "lease", "declare", "update"]
            );
        }
    }
}

// Step 14b-4b: the leftovers of `rb`, `bucket update`, `bucket fund` and the substitute.

#[scenario]
async fn a_close_that_fails_after_a_delete_whose_answer_was_lost_still_names_the_delete() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    hide_the_delete_only(&world);
    // The simulation of the batch before the delete and the delete's pass, the close asks for
    // more gas than the plan assumed.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!("deleted"), "{answer}");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(
        answer["failure"]["code"],
        json!("gas_over_expected"),
        "the later failure gives the code: {answer}"
    );
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains("would use 90000000 gas"),
        "the close's failure is in the message: {message}"
    );
    assert!(
        names_a_transaction_hash(message),
        "the delete that landed is named: {message}"
    );
    assert_eq!(answer["closed"], json!([]));
    assert_eq!(
        answer["still_open"].as_array().unwrap().len(),
        2,
        "{answer}"
    );
}

/// A bucket deleted with replicas that keep their data, and its closes made: the escrows are
/// stored as closed, and the replicas are retained.
async fn logs_deleted_with_their_replicas_retained() -> ExampleWorld {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    hosting_with_funds_to_spare(&world);
    let answer = rb(&world, "alice").await.unwrap();
    assert_eq!(answer["state"], json!("deleted"), "{answer}");
    assert_eq!(answer["unfinished"], json!(null), "{answer}");

    world
}

#[scenario]
async fn fund_of_a_deleted_bucket_is_bucket_deleted_before_any_escrow_is_read() {
    let world = logs_deleted_with_their_replicas_retained().await;
    let sent = broadcast(&world);
    let reads = world.network.calls().len();

    for refused in [
        fund_plan(&world, "1d", "alice").await.unwrap_err(),
        fund(&world, fund_request("1d"), "alice").await.unwrap_err(),
    ] {
        assert_eq!(refused.code, "bucket_deleted", "{refused:?}");
        assert!(refused.message.contains("logs.acme"), "{refused:?}");
        assert!(refused.message.contains("is deleted"), "{refused:?}");
        assert!(
            refused.message.contains("replicas are closing"),
            "{refused:?}"
        );
        assert!(
            !refused.message.contains("bucket replace"),
            "a deleted bucket has nothing to replace: {refused:?}"
        );
    }
    assert_eq!(broadcast(&world), sent, "nothing was signed");
    let bodies: String = world.network.calls()[reads..]
        .iter()
        .map(|call| String::from_utf8_lossy(&call.body).to_lowercase())
        .collect();
    assert!(
        !bodies.contains("aura.deployment") && !bodies.contains("aura.market"),
        "the plan refuses before it reads the deployments, leases or escrows"
    );
}

#[scenario]
async fn a_delegated_key_whose_scope_lacks_the_deposit_is_refused_by_fund_and_the_top_up_as_by_rb()
{
    use prost::Name;

    let deposit = aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit::type_url();
    // The key's scope lists no `MsgAccountDeposit`, though the active key's grant does.
    let world = world_of_pulumi_scoped(true, true, &[]);
    let made = make(&world, json!({"max_price": "10uact"}), "pulumi")
        .await
        .unwrap();
    assert_eq!(made["unfinished"], json!(null), "{made}");
    hosting_with_funds_to_spare(&world);
    let alice = substitute_public_key("alice").address();
    let pulumi = substitute_public_key("pulumi").address();
    let mut listed: Vec<String> = inner_types()
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each.as_str().unwrap().to_owned())
        .collect();
    listed.push(deposit);
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &listed, None);
    let longer = json!({"max_price": "10uact", "prepay": "90d"});
    let sent = broadcast(&world);

    // As for the closes of `rb`: the plan holds, and the command is refused before anything is
    // signed, by the signer's check of the key's scope.
    plan(&world, longer.clone(), "pulumi").await.unwrap();
    fund_plan(&world, "1d", "pulumi").await.unwrap();
    // `fund` has landed nothing, so it is an error, as `rb`'s is; `mb`, whose bucket exists,
    // answers with the same failure and no top-up.
    let refused = fund(&world, fund_request("1d"), "pulumi")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope", "{refused:?}");
    let answer = make(&world, longer.clone(), "pulumi").await.unwrap();
    assert_eq!(
        answer["failure"]["code"],
        json!("approval_out_of_scope"),
        "{answer}"
    );
    assert_eq!(answer["topped_up"], json!([]), "{answer}");
    assert_eq!(broadcast(&world), sent, "nothing was signed");
}

#[scenario]
async fn a_second_batch_of_fund_the_chain_refuses_is_an_answer_with_the_first_funded() {
    use x_ports_substitute::escrow::EscrowState;

    let (world, _) = logs_of_three_deposits_in_three_blocks().await;
    let planned = fund_plan(&world, "1d", "alice").await.unwrap();
    let before: Vec<u128> = (0..3).map(|index| escrow_of_place(&world, index)).collect();
    // Once the first batch is in, the account of the second deployment is stored as closed, which
    // `AccountDeposit` refuses.
    let (market, first) = (world.market.clone(), before[0]);
    let second = world.market.deployments()[1].clone();
    world.node.on_end_block(move |_height, _bank| {
        if market.deployments()[0].escrow() > first {
            market.script_escrow_state(&second.owner, second.dseq, EscrowState::Closed);
        }
    });
    let sent = broadcast(&world);

    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .expect("an answer, not an error: a deposit landed");

    assert_eq!(made["failure"]["code"], json!("chain_refused"), "{made}");
    let places = |list: &Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|each| each["place"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(places(&made["funded"]), ["primary"], "{made}");
    assert_eq!(
        places(&made["not_funded"]),
        ["backup-1", "backup-2"],
        "{made}"
    );
    assert_eq!(made["outcome_unknown"], json!([]), "{made}");
    assert_eq!(made["transactions"].as_array().unwrap().len(), 1, "{made}");
    assert_eq!(broadcast(&world) - sent, 1, "no later batch was sent");
    assert_eq!(
        escrow_of_place(&world, 0),
        before[0] + amount_of(&made["funded"][0]["amount"])
    );
    assert_eq!(escrow_of_place(&world, 1), before[1]);
    assert_eq!(escrow_of_place(&world, 2), before[2]);
}

#[scenario]
async fn the_close_bound_of_an_escrow_with_the_owners_entry_and_one_stranger_has_one_slope() {
    use x_router_s3::escrow::Entries;
    use x_router_s3::gas::ManagerStep;

    let world = world_with_logs().await;
    let alone = rb_plan(&world, "alice").await.unwrap();

    dust(&world, 0, 1);
    let dusted = rb_plan(&world, "alice").await.unwrap();

    let bound = |first| {
        ManagerStep::CloseDeployments.expected_gas_over(Path::Direct, &[first, Entries::plain(1)])
    };
    assert_eq!(shown_gas(&alone, 1), bound(Entries::plain(1)), "{alone}");
    assert_eq!(shown_gas(&dusted, 1), bound(Entries::plain(2)), "{dusted}");
    assert_eq!(
        shown_gas(&dusted, 1) - shown_gas(&alone, 1),
        25_200,
        "the one entry beyond the measured one costs its slope: {dusted}"
    );
}

#[scenario]
async fn the_akt_check_of_a_repeat_leaves_out_the_deposit_of_a_bucket_that_exists() {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    // The bucket's deposit is 3 000 000 `uakt`, which the first call paid with the create.
    world.xs3.set_params(Params {
        bucket_deposit: Some(ChainCoin {
            denom: "uakt".to_owned(),
            amount: "3000000".to_owned(),
        }),
        ..default_params()
    });
    first_mb_stopped_after_the_create(&world, &unlock).await;
    let request = json!({"max_price": "10uact"});
    let generous = plan(&world, request.clone(), "alice").await.unwrap();
    let ceiling = amount_of(&generous["funding"]["swap"]["burn_ceiling"]);
    // The account holds exactly the most the swap may burn: the bucket's deposit is paid already,
    // so it is no part of what the check asks the account for.
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![("uakt".to_owned(), ceiling), ("uact".to_owned(), 1_000_000)],
        ),
    );

    let planned = plan(&world, request.clone(), "alice").await.unwrap();
    let mut with_digest = request;
    with_digest["plan_digest"] = digest_of(&planned);
    let second = make(&world, with_digest, "alice").await.unwrap();

    assert_eq!(second["unfinished"], json!(null), "{second}");
    assert_ne!(second["swap"], json!(null), "{second}");
    let shortfall: u128 = planned["funding"]["act_shortfall"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        amount_of(&second["swap"]["amount"]),
        least_burn(shortfall, 1_000_000),
        "the least burn for what the account lacks: {second}"
    );
    assert!(amount_of(&second["swap"]["amount"]) <= ceiling, "{second}");
}

#[scenario]
async fn the_close_of_a_paused_deployment_is_bound_by_the_entries_of_its_escrow() {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(5_000_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);
    let close_of = |planned: &Value| -> u64 {
        gas_of(
            planned["transactions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|each| each["what"] == json!("close_deployment"))
                .unwrap(),
        )
    };

    let alone = plan(&world, json!({}), "alice").await.unwrap();
    dust(&world, 0, 1);
    let dusted = plan(&world, json!({}), "alice").await.unwrap();

    // The measured close holds the owner's one entry; a stranger's is one slope beyond it.
    let measured = Step::CloseDeployment.expected_gas(Path::Direct, 1, 20);
    assert_eq!(close_of(&alone), measured, "{alone}");
    assert_eq!(close_of(&dusted), measured + 25_200, "{dusted}");
    // The command signs at most that bound: a simulation of the close over it is refused.
    world.node.script_simulated_gas(vec![measured + 25_200 + 1]);
    let refused = make(&world, json!({"plan_digest": digest_of(&dusted)}), "alice").await;
    let code = match &refused {
        Ok(answer) => answer["failure"]["code"].clone(),
        Err(error) => json!(error.code),
    };
    assert_eq!(code, json!("replicas_gas_over_expected"), "{refused:?}");
}

// Step leftovers L1: what the answers of `rb` say when its last reads fail, and the closes of a
// repeat of `mb` that a stranger's entries must not inflate.

/// The node, except that the read of a bucket by its identifier is never answered once `silent`
/// says so.
struct BucketReadSilent {
    node: Rc<x_ports_substitute::SubstituteNode>,
    silent: Box<dyn Fn() -> bool>,
}

impl x_ports_substitute::SubstituteServer for BucketReadSilent {
    fn answer(
        &self,
        call: &x_ports_substitute::network::ReceivedCall,
    ) -> x_ports_substitute::network::ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        if parsed["method"] == json!("abci_query")
            && parsed["params"]["path"] == json!(x_ports::chain::xs3::BUCKET.path())
            && (self.silent)()
        {
            return x_ports_substitute::network::ServerAnswer::Silent;
        }

        self.node.answer(call)
    }
}

/// The read of the bucket 1 by its identifier fails once the bucket is deleted: the read after
/// the closes.
fn bucket_read_fails_after_the_delete(world: &ExampleWorld) {
    let xs3 = world.xs3.clone();
    let rpc = world.networks()[0].rpc.clone();
    world.network.place(
        &rpc,
        Rc::new(BucketReadSilent {
            node: world.node.clone(),
            silent: Box::new(move || {
                xs3.bucket(1)
                    .is_some_and(|bucket| bucket.deleted || bucket.destroyed)
            }),
        }),
    );
}

#[scenario]
async fn a_failed_close_and_a_failed_read_of_the_bucket_after_it_are_both_in_the_failure() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    bucket_read_fails_after_the_delete(&world);
    // The batch before the delete and the delete pass, the close asks for more gas than the plan
    // assumed.
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 90_000_000]);

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!(null), "{answer}");
    assert_eq!(answer["failure"]["code"], json!("gas_over_expected"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains("would use 90000000 gas"),
        "the close's failure: {message}"
    );
    assert!(
        message.contains("the read of the bucket for its state failed too"),
        "the failure that left `state` null: {message}"
    );
}

#[scenario]
async fn the_close_of_a_paused_deployment_that_asks_too_much_is_named_the_close_of_a_paused_one() {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(5_000_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);
    let planned = plan(&world, json!({}), "alice").await.unwrap();
    let measured = Step::CloseDeployment.expected_gas(Path::Direct, 1, 20);
    world.node.script_simulated_gas(vec![measured + 1]);

    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();

    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains("closing the paused deployment of a place"),
        "{message}"
    );
    assert!(!message.contains("without a bid"), "{message}");
}

#[scenario]
async fn a_dusted_escrow_of_a_place_that_closes_nothing_does_not_raise_the_checks_of_the_closes() {
    let [deployments, lease_a, lease_b, declare, _] = bounds_of_two(Path::Direct, Path::Direct);
    let world = ExampleWorld::without_buckets();
    world
        .node
        .script_simulated_gas(vec![100_000, deployments, lease_a, lease_b, declare + 1]);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);
    // The backup's escrow holds 16 strangers' entries and is closed by no step of the repeat.
    dust(&world, 1, 16);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    let of = |what: &str| -> Vec<&Value> {
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|each| each["what"] == json!(what))
            .collect()
    };
    let fee = |what: &str| -> u128 {
        of(what)
            .into_iter()
            .map(|each| amount_of(&each["fee"]))
            .max()
            .unwrap_or(0)
    };
    // The block takes the heaviest transaction the plan shows, and the key pays what it shows.
    let heaviest = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(gas_of)
        .max()
        .unwrap();
    world
        .node
        .set_block_max_gas(i64::try_from(heaviest).unwrap());
    let total = fee("create_deployments")
        + fee("close_deployment")
        + fee("create_lease").max(fee("close_deployment"))
        + fee("declare_replicas")
        + fee("update_bucket");
    let alice = substitute_public_key("alice").address();
    let mut account = world.node.account(&alice).unwrap();
    account.balances = vec![("uakt".to_owned(), total)];
    world.node.set_account(&alice, account.clone());

    let fits = plan(&world, json!({}), "alice").await;

    assert!(
        fits.is_ok(),
        "the stranger's entries are no close of this call: {fits:?}"
    );
    account.balances = vec![("uakt".to_owned(), total - 1)];
    world.node.set_account(&alice, account);
    let refused = plan(&world, json!({}), "alice").await.unwrap_err();
    assert_eq!(refused.code, "signer_funds_insufficient", "{refused:?}");
    assert!(
        refused.message.contains(&format!("{total} uakt")),
        "{refused:?}"
    );
}

// Step leftovers L1: what the tests of 14b-4a and 14b-4b left unpinned.

/// The world of a repeat whose primary the provider paused, with a deposit of 5 000 000 `uact`.
async fn world_with_a_paused_place() -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(5_000_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);

    world
}

/// What the account `address` holds of `denom`, 0 when it has no account.
fn akt_or_act_of(world: &ExampleWorld, address: &x_core::Address, denom: &str) -> u128 {
    world.node.account(address).map_or(0, |account| {
        account
            .balances
            .iter()
            .find(|(held, _)| held == denom)
            .map_or(0, |(_, amount)| *amount)
    })
}

fn close_of(planned: &Value) -> u64 {
    gas_of(
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|each| each["what"] == json!("close_deployment"))
            .unwrap(),
    )
}

#[scenario]
async fn a_paused_close_gives_the_hosting_account_its_entries_and_each_stranger_his_own() {
    use aura_chain_sdk::aura::base::deposit::v1::Source;

    let world = world_with_a_paused_place().await;
    let own = escrow_of_place(&world, 0);
    let stranger = substitute_public_key("stranger").address();
    entry_in(
        &world,
        0,
        stranger.as_str(),
        Source::Balance,
        "uact",
        MIN_DEPOSIT,
    );
    let planned = plan(&world, json!({}), "alice").await.unwrap();

    // The step names the hosting account's own entries, not the stranger's.
    let steps = planned["plan"]["steps"].to_string();
    assert!(
        steps.contains(&format!("{own} uact as the chain stores it")),
        "{steps}"
    );

    let hosting = account_of_hosting();
    let before = akt_or_act_of(&world, &hosting, "uact");
    let known: Vec<u64> = world
        .market
        .deployments()
        .iter()
        .map(|held| held.dseq)
        .collect();

    let made = make(&world, json!({"plan_digest": digest_of(&planned)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        akt_or_act_of(&world, &stranger, "uact"),
        MIN_DEPOSIT,
        "the stranger's entry went back to the stranger"
    );
    // The hosting account got its own entries back. It paid the escrow of the deployment the
    // command made after the close, and the reserve of the lease that deployment got, the lease's
    // price (9 `uact`, under the plan's ceiling of 10) times the grace blocks (XS-15): the plan
    // counts the ceiling, the chain takes the price.
    assert!(own > 0);
    let made_after = world
        .market
        .deployments()
        .into_iter()
        .find(|held| !known.contains(&held.dseq))
        .expect("the command made a deployment");
    // The inputs of the sum are the scenario's: the deployment holds the least deposit the market
    // asks (5 000 000 `uact`), and its lease is at the 9 `uact` the primary's provider bid.
    assert_eq!(made_after.escrow(), 5_000_000);
    let price = lease_price_of(&world, made_after.dseq);
    assert_eq!(price, 9);
    let reserve = price * u128::from(default_params().grace_reserve_blocks);
    assert_eq!(
        akt_or_act_of(&world, &hosting, "uact"),
        before + own - made_after.escrow() - reserve,
        "{made}"
    );
}

#[scenario]
async fn an_entry_of_the_hosting_account_in_uakt_is_no_act_refund_of_a_paused_close() {
    use aura_chain_sdk::aura::base::deposit::v1::Source;

    let world = world_with_a_paused_place().await;
    let alone = plan(&world, json!({}), "alice").await.unwrap();
    let owner = world.market.deployments()[0].owner.clone();
    entry_in(&world, 0, &owner, Source::Balance, "uakt", 3_000_000);

    let planned = plan(&world, json!({}), "alice").await.unwrap();

    assert_eq!(
        planned["funding"]["act_needed"], alone["funding"]["act_needed"],
        "{planned}"
    );
}

#[scenario]
async fn the_close_of_a_dusted_paused_deployment_signs_exactly_its_bound_at_its_bound() {
    let world = world_with_a_paused_place().await;
    dust(&world, 0, 1);
    let dusted = plan(&world, json!({}), "alice").await.unwrap();
    let bound = Step::CloseDeployment.expected_gas(Path::Direct, 1, 20) + 25_200;
    assert_eq!(close_of(&dusted), bound, "{dusted}");
    // The simulation takes exactly the bound, which the bound of one entry less would refuse.
    world.node.script_simulated_gas(vec![bound]);

    let made = make(&world, json!({"plan_digest": digest_of(&dusted)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(
        made["replica_transactions"][0]["gas_wanted"],
        json!(bound),
        "the key signs the bound, not the simulation times the adjustment: {made}"
    );
}

#[scenario]
async fn a_grant_that_ends_inside_the_run_of_fund_is_refused_by_its_plan_and_its_command() {
    use prost::Name;

    let deposit = aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit::type_url();
    let world = world_of_pulumi_scoped(true, true, std::slice::from_ref(&deposit));
    make(&world, json!({"max_price": "10uact"}), "pulumi")
        .await
        .unwrap();
    hosting_with_funds_to_spare(&world);
    let alice = substitute_public_key("alice").address();
    let pulumi = substitute_public_key("pulumi").address();
    let mut listed: Vec<String> = inner_types()
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each.as_str().unwrap().to_owned())
        .collect();
    listed.push(deposit);
    let now = world.node.block_time();
    let soon = UnixTime {
        seconds: now.seconds + 1,
        nanoseconds: now.nanoseconds,
    };
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &listed, Some(soon));
    let before = broadcast(&world);

    let planned = fund_plan(&world, "1d", "pulumi").await.unwrap_err();
    let made = fund(&world, fund_request("1d"), "pulumi")
        .await
        .unwrap_err();

    assert_eq!(planned.code, "grant_expires_too_soon", "{planned:?}");
    assert_eq!(made.code, "grant_expires_too_soon", "{made:?}");
    assert_eq!(broadcast(&world), before, "nothing was signed");
    world
        .node
        .set_hosting_exec_grant(&alice, &pulumi, &listed, None);
    fund_plan(&world, "1d", "pulumi").await.unwrap();
}

#[scenario]
async fn a_read_of_the_bucket_that_fails_after_the_closes_leaves_state_null_and_says_why() {
    let world = world_with_logs().await;
    world.xs3.script_settings(1, |bucket| bucket.term = 1);
    bucket_read_fails_after_the_delete(&world);

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!(null), "{answer}");
    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert_eq!(
        answer["failure"]["code"],
        json!("request_timed_out"),
        "{answer}"
    );
}

#[scenario]
async fn a_bucket_the_chain_no_longer_has_after_the_closes_is_node_answer_unreadable() {
    use prost::Message;

    struct Missing {
        node: Rc<x_ports_substitute::SubstituteNode>,
        xs3: x_ports_substitute::SubstituteXs3,
    }

    impl x_ports_substitute::SubstituteServer for Missing {
        fn answer(
            &self,
            call: &x_ports_substitute::network::ReceivedCall,
        ) -> x_ports_substitute::network::ServerAnswer {
            let mut parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
            if parsed["method"] == json!("abci_query")
                && parsed["params"]["path"] == json!(x_ports::chain::xs3::BUCKET.path())
                && self
                    .xs3
                    .bucket(1)
                    .is_some_and(|bucket| bucket.deleted || bucket.destroyed)
            {
                let other = aura_chain_sdk::aura::xs3::v1::QueryBucketRequest { bucket_id: 999 };
                parsed["params"]["data"] = json!(hex::encode(other.encode_to_vec()));
                let mut asked = call.clone();
                asked.body = serde_json::to_vec(&parsed).unwrap();

                return self.node.answer(&asked);
            }

            self.node.answer(call)
        }
    }

    let world = world_with_logs().await;
    let rpc = world.networks()[0].rpc.clone();
    world.network.place(
        &rpc,
        Rc::new(Missing {
            node: world.node.clone(),
            xs3: world.xs3.clone(),
        }),
    );

    let answer = rb(&world, "alice").await.expect("an answer, not an error");

    assert_eq!(answer["state"], json!(null), "{answer}");
    assert_eq!(
        answer["failure"]["code"],
        json!("node_answer_unreadable"),
        "{answer}"
    );
}

// Step "faults of the substitute chain": what the answers of the commands say when the node
// misbehaves after it took a transaction (X-48: the answer names what landed).

use x_ports_substitute::chain_node::{Fault, FaultCall};

/// The hashes of the transactions the node took after the first `already`.
fn taken_after(world: &ExampleWorld, already: usize) -> Vec<String> {
    world.node.included_tx_hashes().split_off(already)
}

#[scenario]
async fn the_delete_of_rb_whose_answer_cannot_be_shown_names_its_transaction_and_the_closes_go_on()
{
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    // The first look at a transaction from now is the delete's: its height is a number no answer
    // of x shows.
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let answer = rb(&world, "alice").await.expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 2, "the delete and one batch of closes");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the deletion of the bucket is on the chain in the transaction {}, and its answer \
             cannot be shown: ",
            taken[0]
        )),
        "{message}"
    );
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert!(world.xs3.bucket(1).unwrap().deleted || world.xs3.bucket(1).unwrap().destroyed);
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn the_close_batch_of_rb_whose_answer_cannot_be_shown_names_its_transaction() {
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    // The second look from now is the batch's, after the delete's.
    world
        .node
        .arm_fault(FaultCall::Tx, 2, Fault::HeightBeyondSafeInteger);

    let answer = rb(&world, "alice").await.expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 2, "the delete and one batch of closes");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the close of the deployments is on the chain in the transaction {}, and its answer \
             cannot be shown: ",
            taken[1]
        )),
        "{message}"
    );
    assert!(
        answer["transaction"].is_object(),
        "the delete's own answer is whole: {answer}"
    );
    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert_eq!(answer["still_open"], json!([]), "{answer}");
    assert_eq!(answer["may_still_be_open"], json!([]), "{answer}");
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn the_update_of_a_bucket_whose_answer_cannot_be_shown_names_its_transaction() {
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let answer = update(&world, json!({"expiry": ["tmp/:9"]}), "alice")
        .await
        .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the update");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the update of the settings is on the chain in the transaction {}, and its answer \
             cannot be shown: ",
            taken[0]
        )),
        "{message}"
    );
    assert_eq!(world.xs3.bucket(1).unwrap().expiry.len(), 1, "it landed");
}

/// A first `mb` of `logs.acme` with the look number `nth` from now answered with a height no answer
/// shows. The hosting account holds funds to spare, so no swap comes first: the transactions are
/// the create, the batch of deployments, the two leases, the declarations and the update, in this
/// order.
async fn first_mb_with_an_unshowable_look(nth: u32) -> (ExampleWorld, Value, Vec<String>) {
    let world = ExampleWorld::without_buckets();
    hosting_with_funds_to_spare(&world);
    world
        .node
        .arm_fault(FaultCall::Tx, nth, Fault::HeightBeyondSafeInteger);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");
    let taken = world.node.included_tx_hashes();

    (world, made, taken)
}

/// That the failure of `made` names the transaction `hash` as what `what` did: it is on the chain.
fn names_what_landed(made: &Value, what: &str, hash: &str) {
    assert_eq!(
        made["failure"]["code"],
        json!("node_answer_unreadable"),
        "{made}"
    );
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "{what} is on the chain in the transaction {hash}, and its answer cannot be shown: "
        )),
        "{message}"
    );
}

#[scenario]
async fn the_create_of_mb_whose_answer_cannot_be_shown_names_its_transaction() {
    let (world, made, taken) = first_mb_with_an_unshowable_look(1).await;

    assert_eq!(taken.len(), 6, "{made}");
    names_what_landed(&made, "the creation of the bucket", &taken[0]);
    assert_eq!(made["transaction"], json!(null), "{made}");
    assert!(world.xs3.bucket(1).is_some(), "the create landed");
    assert_eq!(
        made["unfinished"],
        json!(null),
        "the replica steps went on: {made}"
    );
}

#[scenario]
async fn the_deployments_of_mb_whose_answer_cannot_be_shown_name_their_transaction() {
    let (world, made, taken) = first_mb_with_an_unshowable_look(2).await;

    names_what_landed(&made, "the creation of the deployments", &taken[1]);
    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(world.market.deployments().len(), 2, "the batch landed");
}

#[scenario]
async fn the_lease_of_mb_whose_answer_cannot_be_shown_names_its_transaction() {
    let (world, made, taken) = first_mb_with_an_unshowable_look(3).await;

    names_what_landed(&made, "the lease of a replica", &taken[2]);
    assert_eq!(world.market.leases().len(), 1, "the lease landed");
}

#[scenario]
async fn the_declarations_and_the_primary_of_mb_whose_answer_cannot_be_shown_are_named() {
    let (_, made, taken) = first_mb_with_an_unshowable_look(5).await;
    names_what_landed(&made, "the declaration of the replicas", &taken[4]);

    let (_, made, taken) = first_mb_with_an_unshowable_look(6).await;
    names_what_landed(&made, "the setting of the primary of the bucket", &taken[5]);
}

#[scenario]
async fn the_create_and_the_deployments_of_mb_both_unshowable_are_both_named() {
    // A chain whose height is past 2^53 gives every later look such a height too.
    let world = ExampleWorld::without_buckets();
    hosting_with_funds_to_spare(&world);
    for nth in [1, 2] {
        world
            .node
            .arm_fault(FaultCall::Tx, nth, Fault::HeightBeyondSafeInteger);
    }

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    let taken = world.node.included_tx_hashes();
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "the creation of the deployments is on the chain in the transaction {}",
            taken[1]
        )),
        "{message}"
    );
    assert!(
        message.contains(&format!(
            "the creation of the bucket is on the chain in the transaction {}",
            taken[0]
        )),
        "the later step does not hide the create: {message}"
    );
}

#[scenario]
async fn the_swap_of_mb_whose_answer_cannot_be_shown_names_its_transaction() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    // The first look at a transaction from now is the swap's.
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    // Nothing else was made, so the swap's failure is the error of the call.
    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    let taken = world.node.included_tx_hashes();
    assert_eq!(refused.code, "node_answer_unreadable", "{refused:?}");
    assert!(
        refused.message.starts_with(&format!(
            "the swap is on the chain in the transaction {}, and its answer cannot be shown: ",
            taken[0]
        )),
        "{}",
        refused.message
    );
}

#[scenario]
async fn the_swap_of_a_repeat_that_falls_short_and_cannot_be_shown_names_its_transaction() {
    let (world, unlock) = stopped_after_the_create_needing_another_swap();
    first_mb_stopped_after_the_create(&world, &unlock).await;
    let bme = world.bme.clone();
    world.node.on_end_block(move |_height, _bank| {
        if bme.pending() > 0 {
            bme.set_akt_price(900_000);
        }
    });
    let already = world.node.included_tx_hashes().len();
    // The first look at a transaction from now is the swap's.
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let second = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("the bucket exists, so an answer");

    let taken = taken_after(&world, already);
    assert_eq!(
        second["failure"]["code"],
        json!("swap_fell_short"),
        "{second}"
    );
    let message = second["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "the swap is on the chain in the transaction {}, and its answer cannot be shown: ",
            taken[0]
        )),
        "{message}"
    );
    assert_eq!(second["swap"], json!(null), "{second}");
}

#[scenario]
async fn the_swap_before_the_top_ups_of_a_repeat_whose_answer_cannot_be_shown_names_its_transaction()
 {
    let world = logs_with_least_deposit(500_000).await;
    world.node.set_blocks_with_time(true);
    world.node.set_account(
        &account_of_hosting(),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), 1_000_000),
            ],
        ),
    );
    let longer = json!({"prepay": "90d"});
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let made = make(&world, request, "alice")
        .await
        .expect("the bucket exists, so an answer");

    let taken = taken_after(&world, already);
    names_what_landed(&made, "the swap", &taken[0]);
}

#[scenario]
async fn a_swap_the_module_cancels_names_its_transaction() {
    let world = ExampleWorld::without_buckets();
    world.node.set_blocks_with_time(true);
    replica_deposits_in_act(&world, 20_000_000, 100_000_000, 0);
    let bme = world.bme.clone();
    world.node.on_end_block(move |_height, _bank| {
        if bme.pending() > 0 {
            bme.set_min_mint(u128::MAX);
        }
    });

    let refused = make(&world, json!({}), "alice").await.unwrap_err();

    let taken = world.node.included_tx_hashes();
    assert_eq!(refused.code, "swap_cancelled", "{refused:?}");
    assert!(refused.message.contains(&taken[0]), "{}", refused.message);
}

#[scenario]
async fn an_unshowable_create_and_a_cut_after_the_deployments_of_mb_name_both() {
    let world = ExampleWorld::without_buckets();
    hosting_with_funds_to_spare(&world);
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 2, Fault::CutAfterSending);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    let taken = world.node.included_tx_hashes();
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(message.contains(&taken[1]), "the batch: {message}");
    assert!(
        message.contains(&format!(
            "the creation of the bucket is on the chain in the transaction {}",
            taken[0]
        )),
        "the later step does not hide the create: {message}"
    );
}

/// A repeat of `mb` whose place 0 holds an open deployment with no lease, no bid will come to: the
/// command closes it for want of a bid, and the look number `nth` from now answers a height no
/// answer shows.
async fn repeat_with_a_close_without_a_bid_and_an_unshowable_look(
    nth: u32,
) -> (Value, Vec<String>, usize) {
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let old = world.market.deployments()[0].clone();
    let market = world.market.clone();
    let (owner, dseq) = (old.owner.clone(), old.dseq);
    at_next_block(&world, 1, move |bank| {
        market.run_out_escrow(bank, &owner, dseq).unwrap();
    });
    world.xs3.script_replicas(1, vec![]);
    world.market.add_deployment_of(
        &old.owner,
        old.dseq + 4096,
        9,
        old.hash.clone(),
        old.group.clone(),
    );
    hosting_with_funds_to_spare(&world);
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, nth, Fault::HeightBeyondSafeInteger);

    let made = make(&world, json!({}), "alice").await.unwrap();

    (made, taken_after(&world, already), already)
}

#[scenario]
async fn the_close_without_a_bid_of_mb_whose_answer_cannot_be_shown_names_its_transaction() {
    let (made, taken, _) = repeat_with_a_close_without_a_bid_and_an_unshowable_look(1).await;

    assert_eq!(taken.len(), 1, "the close alone: {made}");
    names_what_landed(
        &made,
        "the close of the deployment of a replica without a bid",
        &taken[0],
    );
}

/// A repeat whose place 0 holds a deployment the provider paused: the command closes it first.
async fn repeat_with_a_paused_close_and_an_unshowable_look(nth: u32) -> (Value, Vec<String>) {
    let world = world_with_a_paused_place().await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, nth, Fault::HeightBeyondSafeInteger);

    let made = make(&world, json!({}), "alice").await.unwrap();

    (made, taken_after(&world, already))
}

#[scenario]
async fn the_close_of_a_paused_deployment_of_mb_whose_answer_cannot_be_shown_names_its_transaction()
{
    let (made, taken) = repeat_with_a_paused_close_and_an_unshowable_look(1).await;

    names_what_landed(
        &made,
        "the close of the paused deployment of a place",
        &taken[0],
    );
}

#[scenario]
async fn the_top_up_of_mb_whose_answer_cannot_be_shown_names_its_transaction() {
    // A repeat of a whole bucket with a longer prepay tops up the escrows first.
    let world = ExampleWorld::without_buckets();
    hosting_with_funds_to_spare(&world);
    make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .unwrap();
    hosting_with_funds_to_spare(&world);
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let made = make(
        &world,
        json!({"max_price": "10uact", "prepay": "30d"}),
        "alice",
    )
    .await
    .unwrap();

    let taken = taken_after(&world, already);
    assert!(!taken.is_empty(), "the repeat sent a top-up: {made}");
    names_what_landed(&made, "the top-up of the escrows", &taken[0]);
}

#[scenario]
async fn the_deposits_of_fund_whose_answer_cannot_be_shown_name_their_transaction() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let planned = fund_plan(&world, "1d", "alice").await.unwrap();
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the one batch of both escrows");
    names_what_landed(
        &made,
        "the deposits into the escrows of the replicas",
        &taken[0],
    );
    assert_eq!(made["funded"].as_array().unwrap().len(), 2, "{made}");
    assert_eq!(made["transactions"], json!([]), "{made}");
}

#[scenario]
async fn a_cut_after_the_create_of_mb_is_an_error_that_names_the_transaction_that_landed() {
    let world = ExampleWorld::without_buckets();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let refused = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect_err("no answer, and no block seen: no bucket is known");

    assert_eq!(refused.code, "request_failed", "{refused:?}");
    let taken = world.node.included_tx_hashes();
    assert!(world.xs3.bucket(1).is_some(), "the create landed");
    assert!(
        refused.message.contains(taken.last().unwrap()),
        "the error names the create: {refused:?}"
    );
    assert!(world.market.deployments().is_empty(), "no replica step");
}

#[scenario]
async fn a_cut_after_the_deployments_of_mb_is_unknown_and_names_the_transaction_that_landed() {
    let world = ExampleWorld::without_buckets();
    // The create is the first broadcast, the batch of deployments the second.
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 2, Fault::CutAfterSending);

    let made = make(&world, json!({"max_price": "10uact"}), "alice")
        .await
        .expect("an answer");

    assert_eq!(
        made["unfinished"]["code"],
        json!("replica_steps_interrupted"),
        "{made}"
    );
    assert_eq!(made["failure"]["code"], json!("request_failed"), "{made}");
    let landed = world.node.included_tx_hashes();
    let message = made["failure"]["message"].as_str().unwrap();
    assert!(
        message.contains(landed.last().unwrap()),
        "the failure names the batch that landed: {message}"
    );
    assert_eq!(world.market.deployments().len(), 2, "the batch landed");
    assert_eq!(
        replicas_of(&made),
        [("unknown".to_owned(), None), ("unknown".to_owned(), None)]
    );
}

#[scenario]
async fn a_cut_after_the_delete_of_rb_that_landed_goes_on_with_the_closes() {
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let answer = rb(&world, "alice").await.expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 2, "the delete and one batch of closes");
    assert_eq!(
        answer["failure"]["code"],
        json!("request_failed"),
        "{answer}"
    );
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(message.contains(&taken[0]), "{message}");
    // The read of the bucket found the delete, so the closes went on.
    assert_eq!(answer["closed"].as_array().unwrap().len(), 2, "{answer}");
    assert_eq!(answer["still_open"], json!([]), "{answer}");
    assert!(world.market.deployments().iter().all(|held| !held.open));
}

#[scenario]
async fn a_cut_after_the_closes_of_rb_lists_them_as_maybe_still_open() {
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 2, Fault::CutAfterSending);

    let answer = rb(&world, "alice").await.expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 2, "the delete and one batch of closes");
    assert_eq!(
        answer["failure"]["code"],
        json!("request_failed"),
        "{answer}"
    );
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(message.contains(&taken[1]), "{message}");
    assert_eq!(answer["closed"], json!([]), "{answer}");
    assert_eq!(
        answer["may_still_be_open"].as_array().unwrap().len(),
        2,
        "{answer}"
    );
    assert_eq!(
        answer["unfinished"]["code"],
        json!("deployments_still_open")
    );
    assert!(
        world.market.deployments().iter().all(|held| !held.open),
        "they are closed, which the repeat finds out"
    );
}

#[scenario]
async fn a_cut_after_the_update_of_a_bucket_is_an_error_that_names_the_transaction_that_landed() {
    let world = world_with_logs().await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let refused = update(&world, json!({"expiry": ["tmp/:9"]}), "alice")
        .await
        .expect_err("no answer: x does not know what landed");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the update");
    assert_eq!(refused.code, "request_failed", "{refused:?}");
    assert!(refused.message.contains(&taken[0]), "{refused:?}");
    assert_eq!(world.xs3.bucket(1).unwrap().expiry.len(), 1, "it landed");
}

#[scenario]
async fn a_cut_after_a_batch_of_fund_lists_its_deposits_apart_with_the_hash_that_landed() {
    let world = logs_with_least_deposit(500_000).await;
    hosting_with_funds_to_spare(&world);
    let planned = fund_plan(&world, "1d", "alice").await.unwrap();
    let before: Vec<u128> = (0..2).map(|index| escrow_of_place(&world, index)).collect();
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let made = fund(
        &world,
        json!({"bucket": "xs3://logs.acme", "for": "1d", "plan_digest": digest_of(&planned)}),
        "alice",
    )
    .await
    .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the one batch of both escrows");
    assert_eq!(made["failure"]["code"], json!("request_failed"), "{made}");
    assert_eq!(made["funded"], json!([]), "{made}");
    let unknown = made["outcome_unknown"].as_array().unwrap();
    assert_eq!(unknown.len(), 1, "{made}");
    assert_eq!(unknown[0]["transaction"], json!(taken[0]), "{made}");
    assert_eq!(
        unknown[0]["deposits"].as_array().unwrap().len(),
        2,
        "{made}"
    );
    assert!(
        (0..2).all(|index| escrow_of_place(&world, index) > before[index]),
        "the deposits landed"
    );
}

#[scenario]
async fn a_dusted_deployment_with_no_bid_is_closed_at_a_bound_that_follows_its_entries() {
    // A repeat whose place 0 holds an open deployment with no lease: its provider's lease ran
    // out of funds, the group is open, and strangers deposited into the escrow.
    let world = ExampleWorld::without_buckets();
    make(&world, json!({}), "alice").await.unwrap();
    let old = world.market.deployments()[0].clone();
    let market = world.market.clone();
    let (owner, dseq) = (old.owner.clone(), old.dseq);
    at_next_block(&world, 1, move |bank| {
        market.run_out_escrow(bank, &owner, dseq).unwrap();
    });
    world.xs3.script_replicas(1, vec![]);
    let open_dseq = old.dseq + 4096;
    world.market.add_deployment_of(
        &old.owner,
        open_dseq,
        9,
        old.hash.clone(),
        old.group.clone(),
    );
    hosting_with_funds_to_spare(&world);
    let alone = plan(&world, json!({}), "alice").await.unwrap();
    let close_of_the_place = |planned: &Value| {
        planned["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|each| each["what"] == json!("close_deployment") && each["replica"] == json!(0))
            .map(gas_of)
            .unwrap_or_else(|| panic!("a conditional close of the place 0: {planned}"))
    };
    for stranger in 0..2 {
        world.market.deposit_entry(
            &old.owner,
            open_dseq,
            x_ports_substitute::escrow::EscrowEntry::of_balance(
                &format!("aura1stranger{stranger}"),
                MIN_DEPOSIT,
                9,
            ),
        );
    }

    let dusted = plan(&world, json!({}), "alice").await.unwrap();

    // The escrow `add_deployment_of` makes has no entry, and the bound covers one entry; the two
    // entries of strangers are one beyond it, which costs one slope.
    let bound = close_of_the_place(&alone) + 25_200;
    assert_eq!(close_of_the_place(&dusted), bound, "{dusted}");

    // The only simulation of the command is the close's; it takes exactly the bound, which the
    // simulation times the adjustment would pass, so the key signs the bound itself.
    world.node.script_simulated_gas(vec![bound]);
    let made = make(&world, json!({"plan_digest": digest_of(&dusted)}), "alice")
        .await
        .unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    let signed = made["replica_transactions"].as_array().unwrap();
    assert_eq!(signed.len(), 1, "the close alone: {made}");
    assert_eq!(
        signed[0]["gas_wanted"],
        json!(bound),
        "the close with no bid is signed at the bound of the escrow's entries: {made}"
    );
    assert!(
        world
            .market
            .deployments()
            .iter()
            .all(|held| held.dseq != open_dseq || !held.open),
        "the dusted deployment is closed"
    );
}

// `bucket primary`: the manager names a replica by its provider, and one `MsgUpdateBucket` sends
// the chain's settings unchanged with only the primary replaced (step 14c-1a).

fn primary_request(provider: &str) -> Value {
    json!({"bucket": "xs3://logs.acme", "provider": provider})
}

async fn primary_plan(
    world: &ExampleWorld,
    request: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call("s3.bucket.query.primary", request, Some(key)))
        .await
}

async fn primary(
    world: &ExampleWorld,
    request: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call("s3.bucket.command.primary", request, key))
        .await
}

/// The leases of the replicas of `logs.acme` in the chain's order: the primary's, then the backup's.
async fn leases_of(world: &ExampleWorld) -> Vec<Value> {
    let shown = flow_on(world)
        .call(bucket_call("replicas", "logs.acme"))
        .await
        .unwrap();

    shown["replicas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|replica| replica["lease"].clone())
        .collect()
}

fn lease_id_of(lease: &Value) -> LeaseId {
    LeaseId {
        owner: lease["owner"].as_str().unwrap().to_owned(),
        dseq: lease["dseq"].as_str().unwrap().parse().unwrap(),
        gseq: u32::try_from(lease["gseq"].as_u64().unwrap()).unwrap(),
        oseq: u32::try_from(lease["oseq"].as_u64().unwrap()).unwrap(),
        provider: lease["provider"].as_str().unwrap().to_owned(),
        bseq: u32::try_from(lease["bseq"].as_u64().unwrap()).unwrap(),
    }
}

/// Replaces the replicas of `logs.acme` by the two it has, the backup in the given state and mode.
async fn backup_scripted(world: &ExampleWorld, state: ReplicaState, mode: ReplicaMode) -> String {
    let leases = leases_of(world).await;
    let replica = |lease: &Value, state: ReplicaState, mode: ReplicaMode| Replica {
        bucket_id: 1,
        lease: Some(lease_id_of(lease)),
        state: state as i32,
        mode: mode as i32,
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![
            replica(&leases[0], ReplicaState::Voting, ReplicaMode::Sync),
            replica(&leases[1], state, mode),
        ],
    );

    leases[1]["provider"].as_str().unwrap().to_owned()
}

#[scenario]
async fn the_plan_and_the_answer_of_primary_for_a_voting_sync_replica() {
    let world = world_with_logs().await;
    fixed_settings(&world);
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let before = broadcast(&world);

    let planned = primary_plan(&world, primary_request(&backup), "alice")
        .await
        .unwrap();

    assert_eq!(planned["address"], json!("logs.acme"), "{planned}");
    assert_eq!(planned["identity"], json!("acme"));
    assert_eq!(planned["plan"]["consent"], json!("required"));
    assert_eq!(
        planned["signer"],
        json!({"signer": provider("alice"), "via": "direct"})
    );
    assert_eq!(planned["replica"]["lease"], leases[1], "{planned}");
    assert_eq!(planned["replica"]["replica_state"], json!("voting"));
    assert_eq!(planned["replica"]["mode"], json!("sync"));
    // The old and the new primary, and every other setting sent as the chain holds it.
    assert_eq!(planned["before"]["primary"], leases[0], "{planned}");
    assert_eq!(planned["after"]["primary"], leases[1], "{planned}");
    let (mut was, mut will) = (planned["before"].clone(), planned["after"].clone());
    was["primary"] = json!(null);
    will["primary"] = json!(null);
    assert_eq!(was, will, "only the primary differs: {planned}");
    assert_eq!(
        planned["after"]["expiry"],
        json!([{"prefix": "tmp/", "days": 4}])
    );
    assert_eq!(broadcast(&world), before, "a plan signs nothing");

    let mut request = primary_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    let answered = primary(&world, request, "alice").await.unwrap();

    assert_eq!(answered["failure"], json!(null), "{answered}");
    assert_eq!(answered["address"], json!("logs.acme"));
    assert_eq!(answered["settings"]["primary"], leases[1], "{answered}");
    assert_eq!(
        answered["settings"]["expiry"],
        json!([{"prefix": "tmp/", "days": 4}])
    );
    assert!(answered["transaction"]["hash"].is_string(), "{answered}");
    assert_eq!(broadcast(&world), before + 1);
    let held = world.xs3.bucket(1).unwrap();
    assert_eq!(held.primary, Some(lease_id_of(&leases[1])));
    assert_eq!(held.retention.unwrap().noncurrent_days, 9, "kept");
    assert_eq!(held.append_only_prefixes, ["logs/"], "kept");
    assert_eq!(held.notification_prefixes, ["events/"], "kept");
}

#[scenario]
async fn primary_makes_a_learning_sync_replica_the_primary() {
    let world = world_with_logs().await;
    let backup = backup_scripted(&world, ReplicaState::Learning, ReplicaMode::Sync).await;
    let leases = leases_of(&world).await;

    let planned = primary_plan(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(planned["replica"]["replica_state"], json!("learning"));
    assert_eq!(planned["after"]["primary"], leases[1], "{planned}");

    let mut request = primary_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    let answered = primary(&world, request, "alice").await.unwrap();

    assert_eq!(answered["settings"]["primary"], leases[1], "{answered}");
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(lease_id_of(&leases[1]))
    );
}

#[scenario]
async fn primary_refuses_a_target_that_is_no_sync_replica_learning_or_voting() {
    // No replica of that provider.
    let world = world_with_logs().await;
    let before = broadcast(&world);
    let nobody = provider("nobody");
    for refused in [
        primary_plan(&world, primary_request(&nobody), "alice")
            .await
            .unwrap_err(),
        primary(&world, primary_request(&nobody), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "primary_unusable", "{refused:?}");
        assert!(refused.message.contains(&nobody), "{refused:?}");
        assert!(refused.message.contains("no replica"), "{refused:?}");
        assert!(
            refused.message.contains("nothing was signed"),
            "{refused:?}"
        );
    }

    // A replica that is retained, or in the mode async: the message names both.
    for (state, mode, words) in [
        (
            ReplicaState::Retained,
            ReplicaMode::Sync,
            ["retained", "sync"],
        ),
        (
            ReplicaState::Voting,
            ReplicaMode::Async,
            ["voting", "async"],
        ),
        (
            ReplicaState::Learning,
            ReplicaMode::Async,
            ["learning", "async"],
        ),
    ] {
        let world = world_with_logs().await;
        let backup = backup_scripted(&world, state, mode).await;
        let before = broadcast(&world);
        for refused in [
            primary_plan(&world, primary_request(&backup), "alice")
                .await
                .unwrap_err(),
            primary(&world, primary_request(&backup), "alice")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refused.code, "primary_unusable", "{words:?}: {refused:?}");
            assert!(refused.message.contains(&backup), "{refused:?}");
            for word in words {
                assert!(refused.message.contains(word), "{word}: {refused:?}");
            }
        }
        assert_eq!(broadcast(&world), before, "{words:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn primary_takes_a_provider_that_is_no_address_as_provider_invalid() {
    let world = world_with_logs().await;
    let before = broadcast(&world);

    for text in ["provider-a", "aura1notanaddress"] {
        for refused in [
            primary_plan(&world, primary_request(text), "alice")
                .await
                .unwrap_err(),
            primary(&world, primary_request(text), "alice")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refused.code, "provider_invalid", "{text:?}: {refused:?}");
        }
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_state_of_the_old_primary_does_not_block_primary() {
    // The chain's primary is no replica of the bucket at all.
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let mut gone = lease_id_of(&leases[0]);
    gone.dseq += 1000;
    world
        .xs3
        .script_settings(1, |bucket| bucket.primary = Some(gone.clone()));
    let planned = primary_plan(
        &world,
        primary_request(leases[1]["provider"].as_str().unwrap()),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(
        planned["before"]["primary"]["dseq"],
        json!(gone.dseq.to_string())
    );
    let mut request = primary_request(leases[1]["provider"].as_str().unwrap());
    request["plan_digest"] = digest_of(&planned);
    primary(&world, request, "alice").await.unwrap();
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(lease_id_of(&leases[1]))
    );

    // The old primary is a replica that is retained.
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let replica = |lease: &Value, state: ReplicaState| Replica {
        bucket_id: 1,
        lease: Some(lease_id_of(lease)),
        state: state as i32,
        mode: ReplicaMode::Sync as i32,
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![
            replica(&leases[0], ReplicaState::Retained),
            replica(&leases[1], ReplicaState::Voting),
        ],
    );
    let answered = primary(
        &world,
        primary_request(leases[1]["provider"].as_str().unwrap()),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(answered["settings"]["primary"], leases[1], "{answered}");
}

#[scenario]
async fn making_the_primary_the_primary_already_is_refused_as_already_primary_and_signs_nothing() {
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let primary_provider = leases[0]["provider"].as_str().unwrap().to_owned();
    let before = broadcast(&world);

    for refused in [
        primary_plan(&world, primary_request(&primary_provider), "alice")
            .await
            .unwrap_err(),
        primary(&world, primary_request(&primary_provider), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "already_primary", "{refused:?}");
        assert!(refused.message.contains(&primary_provider), "{refused:?}");
        assert!(
            refused.message.contains("nothing was signed"),
            "{refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn primary_is_bound_by_the_gas_and_the_fee_of_the_update_of_settings() {
    let bound = ManagerStep::UpdateSettings.expected_gas(Path::Direct, 2);
    let world = world_with_logs().await;
    let backup = leases_of(&world).await[1]["provider"]
        .as_str()
        .unwrap()
        .to_owned();

    // The plan shows the bound and the fee of the bound, and the digest holds the bound only.
    let planned = primary_plan(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(planned["transaction"]["what"], json!("update_settings"));
    assert_eq!(gas_of(&planned["transaction"]), bound, "{planned}");
    assert_eq!(
        amount_of(&planned["transaction"]["fee"]),
        u128::from(bound.div_ceil(40))
    );
    world.node.script_simulated_gas(vec![200_000]);
    assert_eq!(
        primary_plan(&world, primary_request(&backup), "alice")
            .await
            .unwrap(),
        planned
    );

    // A simulation lower than the bound signs its gas times the adjustment and the fee of that.
    let mut request = primary_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    let answered = primary(&world, request.clone(), "alice").await.unwrap();
    assert_eq!(
        answered["transaction"]["gas_wanted"],
        json!(300_000),
        "{answered}"
    );
    assert_eq!(amount_of(&answered["transaction"]["fee"]), 7_500);

    // A simulation at the bound signs exactly what the plan showed.
    let world = world_with_logs().await;
    world.node.script_simulated_gas(vec![bound]);
    let answered = primary(&world, primary_request(&backup_of(&world).await), "alice")
        .await
        .unwrap();
    assert_eq!(answered["transaction"]["gas_wanted"], json!(bound));
    assert_eq!(
        amount_of(&answered["transaction"]["fee"]),
        u128::from(bound.div_ceil(40))
    );

    // One above the bound signs nothing.
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    world.node.script_simulated_gas(vec![bound + 1]);
    let refused = primary(&world, primary_request(&backup), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // A plan that changed since the person saw it is refused before anything is signed.
    let mut stale = primary_request(&backup);
    stale["plan_digest"] = digest_of(&json!({"another": "plan"}));
    let refused = primary(&world, stale, "alice").await.unwrap_err();
    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

async fn backup_of(world: &ExampleWorld) -> String {
    leases_of(world).await[1]["provider"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[scenario]
async fn primary_is_signed_by_the_active_key_of_the_buckets_identity_itself_or_by_its_grant() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        None,
    );
    make(
        &world,
        json!({"identity": "acme/bob", "primary": provider("provider-a")}),
        "alice",
    )
    .await
    .unwrap();
    let backup = backup_of(&world).await;

    // `alice` holds the grant of `bob`'s `MsgUpdateBucket`: she sends it in her `MsgExec`, and the
    // plan shows the exec bound.
    let planned = primary_plan(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "grant"})
    );
    assert_eq!(
        gas_of(&planned["transaction"]),
        ManagerStep::UpdateSettings.expected_gas(Path::Exec, 2)
    );
    primary(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary.unwrap().provider,
        backup
    );

    // `bob` sends it directly.
    let planned = primary_plan(&world, primary_request(&provider("provider-a")), "bob")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "direct"})
    );

    // A key with no grant is refused before anything is signed.
    let world = ExampleWorld::without_buckets();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    let refused = primary(&world, primary_request(&backup), "bob")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn primary_is_signed_by_a_delegated_key_through_its_grant_and_refused_without_the_scope() {
    // The delegated key `pulumi` has `MsgUpdateBucket` in its scope and the grant of `alice`.
    let world = world_of_pulumi(true, true);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let planned = primary_plan(&world, primary_request(&backup), "pulumi")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": provider("alice"), "via": "grant"}),
        "{planned}"
    );
    assert_eq!(
        gas_of(&planned["transaction"]),
        ManagerStep::UpdateSettings.expected_gas(Path::Exec, 2)
    );
    let answered = primary(&world, primary_request(&backup), "pulumi")
        .await
        .unwrap();
    assert_eq!(answered["failure"], json!(null), "{answered}");
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary.unwrap().provider,
        backup
    );

    // Its scope does not list the message.
    let world = world_of_pulumi(false, true);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    let refused = primary(&world, primary_request(&backup), "pulumi")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert!(
        refused.message.contains("scope does not list"),
        "{refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_primary_whose_answer_cannot_be_shown_names_its_transaction() {
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let answer = primary(&world, primary_request(&backup), "alice")
        .await
        .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the update");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the change of the primary is on the chain in the transaction {}, and its answer \
             cannot be shown: ",
            taken[0]
        )),
        "{message}"
    );
    assert_eq!(
        answer["settings"]["primary"], leases[1],
        "it landed: {answer}"
    );
}

#[scenario]
async fn a_cut_after_the_change_of_the_primary_is_an_error_that_names_the_transaction_that_landed()
{
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let refused = primary(&world, primary_request(&backup), "alice")
        .await
        .expect_err("no answer: x does not know what landed");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the update");
    assert_eq!(refused.code, "request_failed", "{refused:?}");
    assert!(refused.message.contains(&taken[0]), "{refused:?}");
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(lease_id_of(&leases[1])),
        "it landed"
    );
}

// `bucket suspend`: the manager names a replica by its provider, and one `MsgSuspendReplica` sets
// it from voting back to learning; the last leading replica only with `--read-only` (step 14c-1b).

fn suspend_request(provider: &str) -> Value {
    json!({"bucket": "xs3://logs.acme", "provider": provider})
}

fn suspend_read_only_request(provider: &str) -> Value {
    json!({"bucket": "xs3://logs.acme", "provider": provider, "read_only": true})
}

async fn suspend_plan(
    world: &ExampleWorld,
    request: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(call("s3.bucket.query.suspend", request, Some(key)))
        .await
}

async fn suspend(
    world: &ExampleWorld,
    request: Value,
    key: &str,
) -> Result<Value, korea_core::neutral::CallError> {
    flow_on(world)
        .call(managed_call("s3.bucket.command.suspend", request, key))
        .await
}

/// The replicas of `logs.acme` as `bucket replicas` shows them, in the chain's order.
async fn replicas_shown(world: &ExampleWorld) -> Vec<Value> {
    let shown = flow_on(world)
        .call(bucket_call("replicas", "logs.acme"))
        .await
        .unwrap();

    shown["replicas"].as_array().unwrap().clone()
}

/// Replaces the replicas of `logs.acme` by the two it has, in the given states and modes, and
/// gives the bucket the term and `min_copies` given and the first replica as its leader (when the
/// term is above 0). Returns the providers of the two.
async fn scripted_pair(
    world: &ExampleWorld,
    first: (ReplicaState, ReplicaMode),
    second: (ReplicaState, ReplicaMode),
    term: u64,
    min_copies: u32,
) -> [String; 2] {
    let leases = leases_of(world).await;
    let replica = |lease: &Value, (state, mode): (ReplicaState, ReplicaMode)| Replica {
        bucket_id: 1,
        lease: Some(lease_id_of(lease)),
        state: state as i32,
        mode: mode as i32,
        voting_since: if state == ReplicaState::Voting { 7 } else { 0 },
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![replica(&leases[0], first), replica(&leases[1], second)],
    );
    let leader = lease_id_of(&leases[0]);
    world.xs3.script_settings(1, |bucket| {
        bucket.term = term;
        bucket.min_copies = min_copies;
        if term > 0 {
            bucket.leader = Some(leader);
        }
    });

    [
        leases[0]["provider"].as_str().unwrap().to_owned(),
        leases[1]["provider"].as_str().unwrap().to_owned(),
    ]
}

const VOTING_SYNC: (ReplicaState, ReplicaMode) = (ReplicaState::Voting, ReplicaMode::Sync);
const VOTING_ASYNC: (ReplicaState, ReplicaMode) = (ReplicaState::Voting, ReplicaMode::Async);
const LEARNING_SYNC: (ReplicaState, ReplicaMode) = (ReplicaState::Learning, ReplicaMode::Sync);

#[scenario]
async fn the_plan_and_the_answer_of_suspend_for_a_voting_replica() {
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let before = broadcast(&world);
    let voting_since = replicas_shown(&world).await[1]["voting_since"].clone();

    let planned = suspend_plan(&world, suspend_request(&backup), "alice")
        .await
        .unwrap();

    assert_eq!(planned["address"], json!("logs.acme"), "{planned}");
    assert_eq!(planned["identity"], json!("acme"));
    assert_eq!(planned["plan"]["consent"], json!("required"));
    assert_eq!(
        planned["signer"],
        json!({"signer": provider("alice"), "via": "direct"})
    );
    assert_eq!(planned["replica"]["lease"], leases[1], "{planned}");
    assert_eq!(planned["replica"]["replica_state"], json!("voting"));
    assert_eq!(planned["replica"]["mode"], json!("sync"));
    assert_eq!(planned["replica"]["leads"], json!(false));
    // The primary stays voting and leading: the bucket has a leading replica after the change,
    // and, at term 0, no leader yet.
    assert_eq!(
        planned["effect"],
        json!({"replica_state": "learning", "bucket_state": "new", "leading_replicas": 1}),
        "{planned}"
    );
    assert_eq!(planned["transaction"]["what"], json!("suspend_replica"));
    let steps = planned["plan"]["steps"].to_string();
    assert!(steps.contains("MsgSuspendReplica"), "{steps}");
    assert!(
        steps.contains("voting again when its server confirms it"),
        "{steps}"
    );
    assert!(
        steps.contains("no deposit, reserve or escrow moves"),
        "{steps}"
    );
    assert_eq!(planned["warnings"], json!([]), "{planned}");
    assert!(
        steps.contains("1.5 times the simulated gas, rounded up to 10 000"),
        "{steps}"
    );
    assert_eq!(broadcast(&world), before, "a plan signs nothing");

    let mut request = suspend_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    let answered = suspend(&world, request, "alice").await.unwrap();

    assert_eq!(answered["failure"], json!(null), "{answered}");
    assert_eq!(answered["address"], json!("logs.acme"));
    assert_eq!(answered["replica"]["lease"], leases[1], "{answered}");
    assert_eq!(answered["replica"]["replica_state"], json!("learning"));
    assert_eq!(answered["bucket_state"], json!("new"));
    assert!(answered["transaction"]["hash"].is_string(), "{answered}");
    assert_eq!(broadcast(&world), before + 1);
    // The primary's replica is untouched, and the suspended one keeps when it began to vote.
    let held = replicas_shown(&world).await;
    assert_eq!(held[0]["replica_state"], json!("voting"), "{held:?}");
    assert_eq!(held[1]["replica_state"], json!("learning"), "{held:?}");
    assert_eq!(held[1]["voting_since"], voting_since, "kept: {held:?}");
}

#[scenario]
async fn suspend_refuses_a_replica_that_is_not_voting() {
    for (state, word) in [
        (ReplicaState::Learning, "learning"),
        (ReplicaState::Retained, "retained"),
    ] {
        let world = world_with_logs().await;
        let [_, backup] =
            scripted_pair(&world, VOTING_SYNC, (state, ReplicaMode::Sync), 0, 1).await;
        let before = broadcast(&world);
        for refused in [
            suspend_plan(&world, suspend_request(&backup), "alice")
                .await
                .unwrap_err(),
            suspend(&world, suspend_request(&backup), "alice")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refused.code, "replica_not_voting", "{word}: {refused:?}");
            assert!(refused.message.contains(&backup), "{refused:?}");
            assert!(refused.message.contains(word), "{refused:?}");
            assert!(
                refused.message.contains("nothing was signed"),
                "{refused:?}"
            );
        }
        assert_eq!(broadcast(&world), before, "{word}");
    }

    // A provider with a retained replica and a voting one: the voting one is suspended.
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let mut retained = lease_id_of(&leases[1]);
    retained.dseq += 1000;
    let replica = |lease: LeaseId, state: ReplicaState| Replica {
        bucket_id: 1,
        lease: Some(lease),
        state: state as i32,
        mode: ReplicaMode::Sync as i32,
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![
            replica(lease_id_of(&leases[0]), ReplicaState::Voting),
            replica(retained, ReplicaState::Retained),
            replica(lease_id_of(&leases[1]), ReplicaState::Voting),
        ],
    );
    let answered = suspend(&world, suspend_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(answered["replica"]["lease"], leases[1], "{answered}");
    assert_eq!(answered["replica"]["replica_state"], json!("learning"));
}

#[scenario]
async fn suspend_refuses_a_provider_with_no_replica_and_one_that_is_no_address() {
    let world = world_with_logs().await;
    let before = broadcast(&world);
    let nobody = provider("nobody");
    for refused in [
        suspend_plan(&world, suspend_request(&nobody), "alice")
            .await
            .unwrap_err(),
        suspend(&world, suspend_request(&nobody), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "replica_not_found", "{refused:?}");
        assert!(refused.message.contains(&nobody), "{refused:?}");
        assert!(
            refused.message.contains("nothing was signed"),
            "{refused:?}"
        );
    }
    for text in ["provider-a", "aura1notanaddress"] {
        for refused in [
            suspend_plan(&world, suspend_request(text), "alice")
                .await
                .unwrap_err(),
            suspend(&world, suspend_request(text), "alice")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(refused.code, "provider_invalid", "{text:?}: {refused:?}");
        }
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn suspending_the_last_leading_replica_is_refused_without_read_only_and_makes_the_bucket_read_only_with_it()
 {
    // Term 1, the primary leads and is the only replica voting: it is the last leading replica.
    let world = world_with_logs().await;
    let [primary_provider, _] = scripted_pair(&world, VOTING_SYNC, LEARNING_SYNC, 1, 1).await;
    let before = broadcast(&world);

    for refused in [
        suspend_plan(&world, suspend_request(&primary_provider), "alice")
            .await
            .unwrap_err(),
        suspend(&world, suspend_request(&primary_provider), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "last_leading_replica", "{refused:?}");
        assert!(refused.message.contains(&primary_provider), "{refused:?}");
        assert!(refused.message.contains("--read-only"), "{refused:?}");
        assert!(refused.message.contains("read-only"), "{refused:?}");
        assert!(
            refused.message.contains("x s3 bucket recover"),
            "the way out: {refused:?}"
        );
        assert!(
            refused.message.contains("nothing was signed"),
            "{refused:?}"
        );
    }
    assert_eq!(broadcast(&world), before);

    // With `--read-only` the plan says what follows, and the command suspends it.
    let planned = suspend_plan(
        &world,
        suspend_read_only_request(&primary_provider),
        "alice",
    )
    .await
    .unwrap();
    assert_eq!(planned["replica"]["leads"], json!(true), "{planned}");
    assert_eq!(
        planned["effect"],
        json!({"replica_state": "learning", "bucket_state": "read_only", "leading_replicas": 0}),
        "{planned}"
    );
    let steps = planned["plan"]["steps"].to_string();
    assert!(steps.contains("read-only"), "{steps}");
    assert!(steps.contains("x s3 bucket recover"), "{steps}");
    // The chain takes no certificate of a server in a read-only bucket: only the manager's
    // recovery after the freshness window ends it, so the plan does not promise a server's return.
    assert!(!steps.contains("confirms it again"), "{steps}");
    assert!(!steps.contains("confirming it again"), "{steps}");
    assert!(!steps.contains("brings a replica back"), "{steps}");
    assert!(steps.contains("ends the read-only state"), "{steps}");
    assert!(steps.contains("30 s"), "{steps}");
    assert_eq!(
        planned["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|warning| warning["code"].clone())
            .collect::<Vec<_>>(),
        [json!("bucket_becomes_read_only")],
        "{planned}"
    );

    let mut request = suspend_read_only_request(&primary_provider);
    request["plan_digest"] = digest_of(&planned);
    let answered = suspend(&world, request, "alice").await.unwrap();
    assert_eq!(answered["failure"], json!(null), "{answered}");
    assert_eq!(answered["replica"]["replica_state"], json!("learning"));
    // The chain's leader stays the replica that was suspended, with no leading replica left.
    assert_eq!(answered["replica"]["leads"], json!(true), "{answered}");
    assert_eq!(answered["bucket_state"], json!("read_only"), "{answered}");
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_some());
    assert_eq!(broadcast(&world), before + 1);

    // At term 0 the bucket has no leader and takes no read-only state: no flag is needed.
    let world = world_with_logs().await;
    let [primary_provider, _] = scripted_pair(&world, VOTING_SYNC, LEARNING_SYNC, 0, 1).await;
    let answered = suspend(&world, suspend_request(&primary_provider), "alice")
        .await
        .unwrap();
    assert_eq!(answered["bucket_state"], json!("new"), "{answered}");
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_none());
}

#[scenario]
async fn the_last_leading_replica_follows_the_mode_and_min_copies_of_the_bucket() {
    // Another replica voting in the mode sync leads too: no flag is needed.
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 1, 2).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    assert_eq!(planned["effect"]["bucket_state"], json!("active"));
    assert_eq!(planned["effect"]["leading_replicas"], json!(1));
    let answered = suspend(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    assert_eq!(answered["bucket_state"], json!("active"), "{answered}");
    // Whether the replica still leads is the chain's election at the end of the block, which the
    // substitute does not run: no word on `leads` here.
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_none());

    // A replica voting in the mode async leads only in a bucket of `min_copies` 1.
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_ASYNC, 1, 1).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["effect"]["bucket_state"],
        json!("active"),
        "{planned}"
    );
    assert_eq!(planned["effect"]["leading_replicas"], json!(1));

    let world = world_with_logs().await;
    let [first, second] = scripted_pair(&world, VOTING_SYNC, VOTING_ASYNC, 1, 2).await;
    let before = broadcast(&world);
    let refused = suspend(&world, suspend_request(&first), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "last_leading_replica", "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // A replica that does not lead (voting in the mode async, `min_copies` 2) is suspended
    // freely, even when it is the only other replica.
    let planned = suspend_plan(&world, suspend_request(&second), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["effect"]["bucket_state"],
        json!("active"),
        "{planned}"
    );
    assert_eq!(planned["effect"]["leading_replicas"], json!(1));

    // A bucket that is read-only already stays so.
    let world = world_with_logs().await;
    let [_, second] = scripted_pair(&world, LEARNING_SYNC, VOTING_ASYNC, 1, 2).await;
    world.xs3.script_settings(1, |bucket| {
        bucket
            .read_only_since
            .get_or_insert_with(Default::default)
            .seconds = 5;
    });
    let planned = suspend_plan(&world, suspend_request(&second), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["effect"]["bucket_state"],
        json!("read_only"),
        "{planned}"
    );
}

#[scenario]
async fn suspend_is_bound_by_the_gas_and_the_fee_of_its_step() {
    // The chain's limit of the row, `replicaGasLimits` (aura-node 6e3025cc, step 6 of
    // `app/xs3_replica_steps_gas_test.go`): 1.5 times the simulated gas (1.76M direct, 1.78M
    // through `MsgExec`), rounded up to 10 000.
    let bound: u64 = 2_650_000;
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;

    // The plan shows the bound and the fee of the bound, and the digest holds the bound only.
    let planned = suspend_plan(&world, suspend_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(gas_of(&planned["transaction"]), bound, "{planned}");
    assert_eq!(
        amount_of(&planned["transaction"]["fee"]),
        u128::from(bound.div_ceil(40))
    );
    world.node.script_simulated_gas(vec![200_000]);
    assert_eq!(
        suspend_plan(&world, suspend_request(&backup), "alice")
            .await
            .unwrap(),
        planned
    );

    // A simulation lower than the bound signs its gas times the adjustment and the fee of that.
    let mut request = suspend_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    let answered = suspend(&world, request, "alice").await.unwrap();
    assert_eq!(
        answered["transaction"]["gas_wanted"],
        json!(300_000),
        "{answered}"
    );
    assert_eq!(amount_of(&answered["transaction"]["fee"]), 7_500);

    // A simulation at the bound signs exactly what the plan showed.
    let world = world_with_logs().await;
    world.node.script_simulated_gas(vec![bound]);
    let answered = suspend(&world, suspend_request(&backup_of(&world).await), "alice")
        .await
        .unwrap();
    assert_eq!(answered["transaction"]["gas_wanted"], json!(bound));
    assert_eq!(
        amount_of(&answered["transaction"]["fee"]),
        u128::from(bound.div_ceil(40))
    );

    // One above the bound signs nothing.
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    world.node.script_simulated_gas(vec![bound + 1]);
    let refused = suspend(&world, suspend_request(&backup), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "gas_over_expected", "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // A plan that changed since the person saw it is refused before anything is signed.
    let mut stale = suspend_request(&backup);
    stale["plan_digest"] = digest_of(&json!({"another": "plan"}));
    let refused = suspend(&world, stale, "alice").await.unwrap_err();
    assert_eq!(refused.code, "plan_changed", "{refused:?}");
    assert_eq!(broadcast(&world), before);

    // A block that takes less gas than the bound refuses the plan.
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    world
        .node
        .set_block_max_gas(i64::try_from(bound - 1).unwrap());
    let refused = suspend_plan(&world, suspend_request(&backup), "alice")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "transaction_over_block_gas", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn suspend_is_signed_by_the_active_key_of_the_buckets_identity_itself_or_by_its_grant() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &aura_chain_sdk::aura::xs3::v1::MsgSuspendReplica::type_url(),
        None,
    );
    world.node.set_grant(
        &bob,
        &substitute_public_key("alice").address(),
        &aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        None,
    );
    make(
        &world,
        json!({"identity": "acme/bob", "primary": provider("provider-a")}),
        "alice",
    )
    .await
    .unwrap();
    let backup = backup_of(&world).await;

    // `alice` holds the grant of `bob`'s `MsgSuspendReplica`: she sends it in her `MsgExec`, and
    // the plan shows the exec bound.
    let planned = suspend_plan(&world, suspend_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "grant"})
    );
    assert_eq!(gas_of(&planned["transaction"]), 2_670_000, "{planned}");
    suspend(&world, suspend_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(
        replicas_shown(&world).await[1]["replica_state"],
        json!("learning")
    );

    // `bob` sends it directly.
    let planned = suspend_plan(&world, suspend_request(&provider("provider-a")), "bob")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": bob.to_string(), "via": "direct"})
    );
    assert_eq!(gas_of(&planned["transaction"]), 2_650_000, "{planned}");

    // A key with no grant is refused before anything is signed.
    let world = ExampleWorld::without_buckets();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    let refused = suspend(&world, suspend_request(&backup), "bob")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn suspend_is_signed_by_a_delegated_key_through_its_grant_and_refused_without_the_scope() {
    use prost::Name;

    let message = aura_chain_sdk::aura::xs3::v1::MsgSuspendReplica::type_url();

    // The delegated key `pulumi` has `MsgSuspendReplica` in its scope and the grant of `alice`.
    let world = world_of_pulumi_for(&message, true, true, &[]);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let planned = suspend_plan(&world, suspend_request(&backup), "pulumi")
        .await
        .unwrap();
    assert_eq!(
        planned["signer"],
        json!({"signer": provider("alice"), "via": "grant"}),
        "{planned}"
    );
    assert_eq!(gas_of(&planned["transaction"]), 2_670_000, "{planned}");
    let answered = suspend(&world, suspend_request(&backup), "pulumi")
        .await
        .unwrap();
    assert_eq!(answered["failure"], json!(null), "{answered}");
    assert_eq!(answered["replica"]["replica_state"], json!("learning"));

    // Its scope does not list the message.
    let world = world_of_pulumi_for(&message, false, true, &[]);
    make(&world, json!({}), "alice").await.unwrap();
    let backup = backup_of(&world).await;
    let before = broadcast(&world);
    let refused = suspend(&world, suspend_request(&backup), "pulumi")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "bucket_manager_not_allowed", "{refused:?}");
    assert!(
        refused.message.contains("scope does not list"),
        "{refused:?}"
    );
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn the_suspension_whose_answer_cannot_be_shown_names_its_transaction() {
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let answer = suspend(&world, suspend_request(&backup), "alice")
        .await
        .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the suspension");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["failure"]["code"], json!("node_answer_unreadable"));
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the suspension of the replica is on the chain in the transaction {}, and its \
             answer cannot be shown: ",
            taken[0]
        )),
        "{message}"
    );
    assert_eq!(
        answer["replica"]["replica_state"],
        json!("learning"),
        "it landed: {answer}"
    );
}

#[scenario]
async fn a_cut_after_the_suspension_is_an_error_that_names_the_transaction_that_landed() {
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let refused = suspend(&world, suspend_request(&backup), "alice")
        .await
        .expect_err("no answer: x does not know what landed");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the suspension");
    assert_eq!(refused.code, "request_failed", "{refused:?}");
    assert!(refused.message.contains(&taken[0]), "{refused:?}");
    assert_eq!(
        replicas_shown(&world).await[1]["replica_state"],
        json!("learning"),
        "it landed"
    );
}

#[scenario]
async fn the_plan_of_suspend_states_the_one_case_that_holds() {
    let step_two = |planned: &Value| planned["plan"]["steps"][1].as_str().unwrap().to_owned();

    // No leader yet.
    let world = world_with_logs().await;
    let planned = suspend_plan(&world, suspend_request(&backup_of(&world).await), "alice")
        .await
        .unwrap();
    let text = step_two(&planned);
    assert!(text.contains("no leader yet (term 0)"), "{text}");
    assert!(!text.contains(" or "), "one case, not a list: {text}");

    // Another replica keeps leading.
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 1, 2).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    let text = step_two(&planned);
    assert!(text.contains("keeps 1 leading replica"), "{text}");
    assert!(!text.contains(" or the "), "one case, not a list: {text}");

    // The replica does not lead.
    let world = world_with_logs().await;
    let [_, second] = scripted_pair(&world, VOTING_SYNC, VOTING_ASYNC, 1, 2).await;
    let planned = suspend_plan(&world, suspend_request(&second), "alice")
        .await
        .unwrap();
    let text = step_two(&planned);
    assert!(text.contains("does not lead"), "{text}");
    assert!(!text.contains("keeps"), "one case, not a list: {text}");
    // An async replica at min_copies 2 is no copy the leader counts: no stall.
    assert_eq!(planned["warnings"], json!([]), "{planned}");

    // The bucket is read-only already.
    let world = world_with_logs().await;
    let [_, second] = scripted_pair(&world, LEARNING_SYNC, VOTING_ASYNC, 1, 2).await;
    world.xs3.script_settings(1, |bucket| {
        bucket
            .read_only_since
            .get_or_insert_with(Default::default)
            .seconds = 5;
    });
    let planned = suspend_plan(&world, suspend_request(&second), "alice")
        .await
        .unwrap();
    let text = step_two(&planned);
    assert!(text.contains("read-only already"), "{text}");
    assert!(!text.contains("keeps"), "one case, not a list: {text}");

    // `--read-only` where it changes nothing says so.
    let world = world_with_logs().await;
    let planned = suspend_plan(
        &world,
        suspend_read_only_request(&backup_of(&world).await),
        "alice",
    )
    .await
    .unwrap();
    let text = step_two(&planned);
    assert!(
        text.starts_with("--read-only changes nothing here"),
        "{text}"
    );
}

#[scenario]
async fn the_plan_of_suspend_warns_of_a_write_stall_at_min_copies_2() {
    // Two voting replicas in the mode sync and min_copies 2: one copy stays, and the leader
    // confirms no write on one copy (XS-23, XS-75).
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 1, 2).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    let warnings = planned["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{planned}");
    assert_eq!(warnings[0]["code"], json!("writes_wait_for_a_second_copy"));
    let text = warnings[0]["text"].as_str().unwrap();
    assert!(text.contains("min_copies 2"), "{text}");
    assert!(text.contains("XS-23"), "{text}");
    assert!(text.contains("until the replica returns"), "{text}");
    assert!(!text.contains("voting again"), "{text}");

    // The same with min_copies 1 stalls nothing, and so does a bucket with no leader yet.
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 1, 1).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    assert_eq!(planned["warnings"], json!([]), "{planned}");
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 0, 2).await;
    let planned = suspend_plan(&world, suspend_request(&first), "alice")
        .await
        .unwrap();
    assert_eq!(planned["warnings"], json!([]), "{planned}");

    // The last leading replica of a bucket of min_copies 2 makes the bucket read-only, which is
    // no stall of writes that waits for a copy: the read-only warning alone.
    let world = world_with_logs().await;
    let [first, _] = scripted_pair(&world, VOTING_SYNC, LEARNING_SYNC, 1, 2).await;
    let planned = suspend_plan(&world, suspend_read_only_request(&first), "alice")
        .await
        .unwrap();
    let codes: Vec<&str> = planned["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["bucket_becomes_read_only"], "{planned}");
}

#[scenario]
async fn an_async_replica_that_leads_alone_at_min_copies_1_is_the_last_leading_replica() {
    let world = world_with_logs().await;
    let [_, second] = scripted_pair(&world, LEARNING_SYNC, VOTING_ASYNC, 1, 1).await;
    let before = broadcast(&world);

    for refused in [
        suspend_plan(&world, suspend_request(&second), "alice")
            .await
            .unwrap_err(),
        suspend(&world, suspend_request(&second), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "last_leading_replica", "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);

    let answered = suspend(&world, suspend_read_only_request(&second), "alice")
        .await
        .unwrap();
    assert_eq!(answered["bucket_state"], json!("read_only"), "{answered}");
    assert_eq!(answered["replica"]["replica_state"], json!("learning"));
}

#[scenario]
async fn a_grant_of_suspend_that_ends_inside_the_run_is_refused_naming_the_message_it_is_of() {
    use prost::Name;

    let world = ExampleWorld::without_buckets();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/bob", "acme", &bob);
    world.node.set_grant(
        &bob,
        &alice,
        &aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        None,
    );
    make(
        &world,
        json!({"identity": "acme/bob", "primary": provider("provider-a")}),
        "alice",
    )
    .await
    .unwrap();
    let backup = backup_of(&world).await;
    let now = world.node.block_time();
    let until = UnixTime {
        seconds: now.seconds + 5,
        nanoseconds: now.nanoseconds,
    };
    world.node.set_grant(
        &bob,
        &alice,
        &aura_chain_sdk::aura::xs3::v1::MsgSuspendReplica::type_url(),
        Some(until),
    );
    let before = broadcast(&world);

    for refused in [
        suspend_plan(&world, suspend_request(&backup), "alice")
            .await
            .unwrap_err(),
        suspend(&world, suspend_request(&backup), "alice")
            .await
            .unwrap_err(),
    ] {
        assert_eq!(refused.code, "grant_expires_too_soon", "{refused:?}");
        assert!(refused.message.contains("MsgSuspendReplica"), "{refused:?}");
        assert!(!refused.message.contains("MsgUpdateBucket"), "{refused:?}");
    }
    assert_eq!(broadcast(&world), before);
}

#[scenario]
async fn a_read_that_fails_after_the_suspension_is_an_answer_that_names_the_transaction() {
    // The read of the bucket fails.
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    let reads = bucket_reads_fail(&world);
    let answered = suspend(&world, suspend_request(&backup), "alice")
        .await
        .expect("the suspension landed, so the answer is no error");
    assert!(reads.get() >= 1, "{answered}");
    assert!(answered["transaction"]["hash"].is_string(), "{answered}");
    assert_eq!(answered["replica"], json!(null), "{answered}");
    assert_eq!(answered["bucket_state"], json!(null), "{answered}");
    assert!(answered["failure"]["code"].is_string(), "{answered}");

    // The read of the replicas fails: the bucket's state is still read.
    let world = world_with_logs().await;
    let [_, backup] = scripted_pair(&world, VOTING_SYNC, VOTING_SYNC, 1, 1).await;
    let scripted = {
        let leases = leases_of(&world).await;
        [VOTING_SYNC, VOTING_SYNC]
            .into_iter()
            .zip(leases)
            .map(|((state, mode), lease)| Replica {
                bucket_id: 1,
                lease: Some(lease_id_of(&lease)),
                state: state as i32,
                mode: mode as i32,
                ..Replica::default()
            })
            .collect::<Vec<_>>()
    };
    let calls = Rc::new(Cell::new(0));
    let counted = calls.clone();
    world
        .node
        .answer_query(x_ports::chain::xs3::REPLICAS, move |_| {
            counted.set(counted.get() + 1);
            if counted.get() == 1 {
                return Ok(aura_chain_sdk::aura::xs3::v1::QueryReplicasResponse {
                    replicas: scripted.clone(),
                });
            }
            Err(x_ports_substitute::chain_node::NodeRefusal::status(
                x_ports_substitute::chain_node::GrpcCode::Internal,
                "the node is down",
            ))
        });
    let answered = suspend(&world, suspend_request(&backup), "alice")
        .await
        .expect("an answer");
    assert!(answered["transaction"]["hash"].is_string(), "{answered}");
    assert_eq!(answered["replica"], json!(null), "{answered}");
    assert_eq!(answered["bucket_state"], json!("active"), "{answered}");
    assert!(answered["failure"]["code"].is_string(), "{answered}");
}

#[scenario]
async fn a_read_that_fails_after_a_suspension_whose_answer_cannot_be_shown_keeps_the_first_failure()
{
    let world = world_with_logs().await;
    let backup = backup_of(&world).await;
    bucket_reads_fail(&world);
    let already = world.node.included_tx_hashes().len();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let answer = suspend(&world, suspend_request(&backup), "alice")
        .await
        .expect("an answer");

    let taken = taken_after(&world, already);
    assert_eq!(taken.len(), 1, "the suspension");
    assert_eq!(answer["transaction"], json!(null), "{answer}");
    assert_eq!(answer["replica"], json!(null), "{answer}");
    assert_eq!(answer["bucket_state"], json!(null), "{answer}");
    let message = answer["failure"]["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "the suspension of the replica is on the chain in the transaction {}, and its \
             answer cannot be shown: ",
            taken[0]
        )),
        "the transaction first, not the failed read: {message}"
    );
}

#[scenario]
async fn primary_sends_every_other_setting_unchanged_and_targets_the_active_replica_of_a_provider_that_also_has_a_retained_one()
 {
    let world = world_with_logs().await;
    fixed_settings(&world);
    let backup = backup_of(&world).await;
    let was = world.xs3.bucket(1).unwrap();
    primary(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    let held = world.xs3.bucket(1).unwrap();
    assert_eq!(held.primary.as_ref().unwrap().provider, backup);
    assert_eq!(
        Bucket {
            primary: None,
            ..held
        },
        Bucket {
            primary: None,
            ..was
        },
        "only the primary changes"
    );

    // The retained replica of the same provider comes first in the chain's order.
    let world = world_with_logs().await;
    let leases = leases_of(&world).await;
    let backup = leases[1]["provider"].as_str().unwrap().to_owned();
    let mut old = lease_id_of(&leases[1]);
    old.dseq += 1000;
    let replica = |lease: LeaseId, state: ReplicaState| Replica {
        bucket_id: 1,
        lease: Some(lease),
        state: state as i32,
        mode: ReplicaMode::Sync as i32,
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![
            replica(lease_id_of(&leases[0]), ReplicaState::Voting),
            replica(old, ReplicaState::Retained),
            replica(lease_id_of(&leases[1]), ReplicaState::Voting),
        ],
    );
    let planned = primary_plan(&world, primary_request(&backup), "alice")
        .await
        .unwrap();
    assert_eq!(planned["replica"]["lease"], leases[1], "{planned}");
    let mut request = primary_request(&backup);
    request["plan_digest"] = digest_of(&planned);
    primary(&world, request, "alice").await.unwrap();
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(lease_id_of(&leases[1]))
    );
}

// `ls xs3://<bucket>[/<prefix>]`: the objects of a bucket of custody `owner`, through the client of
// XS3 over the call's channel (step OB-1). The shipped binary has one channel, the mesh tunnel of a
// later step, and until then it answers `tunnel_not_available`; the server inside the process of
// these scenarios, the one channel they give the router, is a development dependency that R-14
// keeps out of every release.
mod objects {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::rc::Rc;

    use async_trait::async_trait;
    use futures::stream;
    use korea_core::neutral::{CallError, query};
    use serde_json::{Value, json};
    use x_core::network::LOCALNET;
    use x_core::{
        CallContext, CallContextOptions, Cancellation, ErrorKind, Failure, KeyLabel, NamedKey,
        Network,
    };
    use x_ports::port_set::{CallBinding, CallLife, FromCallPortsRead, PortSet};
    use x_ports_substitute::ExampleWorld;
    use x_ports_substitute::signer::substitute_public_key;
    use x_router_s3::XS3Router;
    use x_router_s3::failures::{
        CHANNEL_NOT_READ, LISTING_TOO_LONG, TUNNEL_ANSWER_MALFORMED, TUNNEL_CLOSED, TUNNEL_CUT,
        TUNNEL_FAILED, TUNNEL_NOT_AVAILABLE, XS3_ACCESS_DENIED, XS3_ANSWER_INVALID,
        XS3_CLIENT_REFUSED, XS3_CONFLICT, XS3_KEY_EPOCH_STALE, XS3_NOT_FOUND, XS3_NOT_LEADER,
        XS3_UNAVAILABLE, failure_of_client, failure_of_server, failure_of_transport,
    };
    use x_router_s3::objects::{MAX_LISTING_PAGES, ObjectEntry, ObjectKind, Session};
    use x_router_s3::ports::S3PortsRead;
    use x_router_s3::transport::{Access, CallTransport, NoTunnel, READ_ATTEMPTS};
    use x_scenario::scenario;
    use xs3_client::http::{
        HeaderMap, HttpRequest, HttpResponse, HttpTransport, Method, StatusCode, Uri,
    };
    use xs3_client::{
        Api, Client, ClientError, ETag, ErrorCode as ServerCode, ListedObject, PlainCode,
        PlaintextChunks, PlaintextSource, PutRequest, Refusal, ServerError, SourceFailure,
        TransportFailure, TransportKind,
    };
    use xs3_client_front::FrontTransport;
    use xs3_format::{BucketRef, ChainId, EpochKey, RandomFailed, RandomSource, WriteKey};
    use xs3_server_front::Front;
    use xs3_server_memory::{Action, MemoryConfig, MemoryServer};

    /// `vault.acme`, the bucket of custody `owner` of the world of the examples.
    const VAULT: &str = "xs3://vault.acme";
    const VAULT_ID: u64 = 2;
    const VAULT_REF: &str = "bvaultvaultvaultvaultvaul";
    const EPOCH: u64 = 1;

    /// The randomness of the writes of a test: every draw differs in its first 8 bytes.
    struct Sequence(Cell<u64>);

    impl RandomSource for Sequence {
        fn fill(&self, destination: &mut [u8]) -> Result<(), RandomFailed> {
            let draw = self.0.get();
            self.0.set(draw + 1);
            for (index, byte) in destination.iter_mut().enumerate() {
                *byte = match index {
                    0..=7 => draw.to_be_bytes()[index],
                    _ => index as u8,
                };
            }
            Ok(())
        }
    }

    /// A file in memory, given whole.
    struct Bytes(Vec<u8>);

    #[async_trait(?Send)]
    impl PlaintextSource for Bytes {
        async fn read_from(&self, offset: u64) -> Result<PlaintextChunks, SourceFailure> {
            let rest = self.0.get(offset as usize..).unwrap_or_default().to_vec();
            let chunks: Vec<Result<Vec<u8>, SourceFailure>> = if rest.is_empty() {
                vec![]
            } else {
                vec![Ok(rest)]
            };

            Ok(Box::pin(stream::iter(chunks)))
        }
    }

    fn memory_server() -> MemoryServer {
        MemoryServer::new(MemoryConfig::new(VAULT_ID, EPOCH))
    }

    /// Writes `size` bytes as `key` into the bucket the server holds.
    async fn put(server: &MemoryServer, random: &Sequence, key: &str, size: usize) {
        let write_key = WriteKey {
            bucket_id: VAULT_ID,
            epoch: EPOCH,
            key: EpochKey::from_bytes([9; 32]),
        };
        let chain = ChainId::parse("aura-local-1").unwrap();
        let api: &dyn Api = server;
        Client::new(api, random, chain, VAULT_ID)
            .put(
                PutRequest {
                    key,
                    modified_ms: 1_700_000_000_000,
                    metadata: Vec::new(),
                    size: size as u64,
                    condition: None,
                    write_key: &write_key,
                },
                &Bytes(vec![7; size]),
            )
            .await
            .unwrap();
    }

    /// The transport over the front of `server`, the one channel a test gives the router.
    fn front_of(server: &MemoryServer) -> FrontTransport {
        let front = Front::new(
            Rc::new(server.clone()),
            BucketRef::parse(VAULT_REF).unwrap(),
        );

        FrontTransport::new(front)
    }

    /// What a scripted channel does with the requests it meets.
    enum Mode {
        /// Every request goes to the server.
        Pass,
        /// The first requests fail with these failures, in order; the rest go to the server.
        Fail(RefCell<VecDeque<TransportFailure>>),
        /// The answer of every request has a body that is cut at once.
        CutBody,
        /// A listing is answered with a page that names a next token, the tokens of the list in
        /// turn and the first again after the last; the other requests go to the server.
        Tokens(Vec<&'static str>),
        /// A listing is answered with pages that name a next token the channel has not given
        /// before: the page of this number, counted from 1, names none and ends the listing, and
        /// with `None` no page does. The other requests go to the server.
        Fresh(Option<usize>),
        /// The same, except that the page of this number, counted from 1, names the token of the
        /// first page again.
        Repeat(usize),
        /// The server keeps the copy of an object at `.xs3-recovered/7/objects/<key>`: each
        /// request for it goes to the key itself.
        Recovered,
    }

    /// A channel over the front of a server with a script, counting what it was asked to send.
    struct Channel {
        inner: FrontTransport,
        mode: Mode,
        sent: Rc<Cell<u32>>,
        /// The pages of a listing the channel answered itself.
        pages: Cell<usize>,
    }

    impl Channel {
        fn new(server: &MemoryServer, mode: Mode) -> (Rc<Self>, Rc<Cell<u32>>) {
            let sent = Rc::new(Cell::new(0));
            let channel = Rc::new(Self {
                inner: front_of(server),
                mode,
                sent: sent.clone(),
                pages: Cell::new(0),
            });

            (channel, sent)
        }
    }

    #[async_trait(?Send)]
    impl HttpTransport for Channel {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportFailure> {
            self.sent.set(self.sent.get() + 1);
            match &self.mode {
                Mode::Pass => self.inner.send(request).await,
                Mode::Recovered => {
                    let mut request = request;
                    let moved = request
                        .uri
                        .to_string()
                        .replace("/.xs3-recovered/7/objects/", "/")
                        // The key of the list of segments is a value of the query.
                        .replace(".xs3-recovered%2F7%2Fobjects%2F", "");
                    request.uri = moved.parse().unwrap();

                    self.inner.send(request).await
                }
                Mode::Fail(failures) => {
                    let next = failures.borrow_mut().pop_front();
                    match next {
                        Some(failure) => Err(failure),
                        None => self.inner.send(request).await,
                    }
                }
                Mode::CutBody => {
                    let mut response = self.inner.send(request).await?;
                    response.body = Box::pin(stream::iter(vec![Err::<Vec<u8>, _>(
                        TransportFailure::cut("the body stopped"),
                    )]));

                    Ok(response)
                }
                Mode::Tokens(tokens) => {
                    if is_a_listing(&request) {
                        // A listing that goes on after this many pages never ends: fail, do not wait.
                        assert!(self.pages.get() < 50, "the listing never ends");
                        let token = tokens[self.pages.get() % tokens.len()];
                        self.pages.set(self.pages.get() + 1);

                        return Ok(page_naming(Some(token)));
                    }

                    self.inner.send(request).await
                }
                Mode::Repeat(at) => {
                    if is_a_listing(&request) {
                        assert!(
                            self.pages.get() <= MAX_LISTING_PAGES as usize,
                            "the listing went past its ceiling"
                        );
                        self.pages.set(self.pages.get() + 1);
                        let number = self.pages.get();
                        let named = if number == *at { 1 } else { number };

                        return Ok(page_naming(Some(&format!("fresh-{named}"))));
                    }

                    self.inner.send(request).await
                }
                Mode::Fresh(last) => {
                    if is_a_listing(&request) {
                        // The ceiling is the listing's end: a channel asked for one page more than
                        // it allows fails the test instead of waiting for ever.
                        assert!(
                            self.pages.get() <= MAX_LISTING_PAGES as usize,
                            "the listing went past its ceiling"
                        );
                        self.pages.set(self.pages.get() + 1);
                        let number = self.pages.get();
                        if *last == Some(number) {
                            return Ok(page_naming(None));
                        }

                        return Ok(page_naming(Some(&format!("fresh-{number}"))));
                    }

                    self.inner.send(request).await
                }
            }
        }
    }

    /// Whether `request` asks for a page of the listing of objects.
    fn is_a_listing(request: &HttpRequest) -> bool {
        request
            .uri
            .query()
            .is_some_and(|query| query.contains("list-type=2"))
    }

    /// The answer of a listing whose page holds no key and names `token` as the next, or is the
    /// last one when it names none.
    fn page_naming(token: Option<&str>) -> HttpResponse {
        let page = match token {
            Some(token) => format!(
                "<ListBucketResult><EncodingType>url</EncodingType>\
                 <NextContinuationToken>{token}</NextContinuationToken>\
                 <IsTruncated>true</IsTruncated></ListBucketResult>"
            ),
            None => "<ListBucketResult><EncodingType>url</EncodingType>\
                     <IsTruncated>false</IsTruncated></ListBucketResult>"
                .to_owned(),
        };
        let mut headers = HeaderMap::new();
        headers.insert("content-type", "application/xml".parse().unwrap());
        headers.insert("content-length", page.len().to_string().parse().unwrap());

        HttpResponse {
            status: StatusCode::OK,
            headers,
            body: Box::pin(stream::iter(vec![Ok::<Vec<u8>, TransportFailure>(
                page.into_bytes(),
            )])),
        }
    }

    /// The ports of a call of `alice`'s with the channel `channel` under the client of XS3.
    struct Call {
        context: Rc<CallContext>,
        ports: S3PortsRead,
        _life: CallLife,
        _set: PortSet,
    }

    fn call_with(world: &ExampleWorld, channel: Rc<dyn HttpTransport>) -> Call {
        call_as(world, ExampleWorld::KEY, channel)
    }

    /// The ports of a call of the key `label` with the channel `channel` under the client of XS3.
    fn call_as(world: &ExampleWorld, label: &str, channel: Rc<dyn HttpTransport>) -> Call {
        let set = PortSet::new(world.simple_ports());
        let key = NamedKey {
            label: KeyLabel::parse(label).unwrap(),
            public_key: substitute_public_key(label),
            delegated: None,
        };
        let context = Rc::new(CallContext::new(CallContextOptions {
            acting_key: Some(key),
            named_keys: Vec::new(),
            cancellation: Cancellation::new(),
        }));
        let (call_ports, life) = set.for_call(CallBinding {
            network: Network::built_in(LOCALNET),
            context: context.clone(),
        });
        let mut ports = S3PortsRead::from_call_ports_read(&call_ports.read());
        ports.channel = channel;

        Call {
            context,
            ports,
            _life: life,
            _set: set,
        }
    }

    impl Call {
        /// `ls` of `uri`, with the router's own dispatch.
        async fn ls(&self, uri: &str) -> Result<Value, CallError> {
            query::<XS3Router>(
                "s3.query.ls",
                &self.context,
                &self.ports,
                json!({ "uri": uri }),
            )
            .await
        }
    }

    fn keys(listed: &Value) -> Vec<&str> {
        listed["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|object| object["key"].as_str().unwrap())
            .collect()
    }

    // The shipped binary.

    #[scenario]
    async fn the_shipped_binary_answers_tunnel_not_available_and_sends_nothing() {
        let world = ExampleWorld::new();
        let flow = super::flow_on(&world);

        let error = flow
            .call(super::call(
                "s3.query.ls",
                json!({ "uri": VAULT }),
                Some("alice"),
            ))
            .await
            .unwrap_err();

        assert_eq!(error.code, TUNNEL_NOT_AVAILABLE.code);
        assert_eq!(error.error_type, ErrorKind::Unavailable);
        assert!(
            error.message.contains("mesh tunnel"),
            "the hint names the tunnel: {}",
            error.message
        );
        assert!(world.network.calls().iter().all(|call| !call.changing));
    }

    /// A channel that counts the requests it is asked to send and answers them as the shipped
    /// channel does.
    struct Counting {
        asked: Rc<Cell<u32>>,
    }

    #[async_trait(?Send)]
    impl HttpTransport for Counting {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportFailure> {
            self.asked.set(self.asked.get() + 1);

            NoTunnel.send(request).await
        }
    }

    #[scenario]
    async fn the_shipped_channel_gets_one_request_which_it_refuses_and_nothing_falls_back() {
        let world = ExampleWorld::new();
        let asked = Rc::new(Cell::new(0));
        let call = call_with(
            &world,
            Rc::new(Counting {
                asked: asked.clone(),
            }),
        );
        let calls_before = world.network.calls().len();

        let error = call.ls(VAULT).await.unwrap_err();

        assert_eq!(error.code, TUNNEL_NOT_AVAILABLE.code);
        // The status is the one request of the listing; the refusal ends the call, with no second
        // attempt and no other way to the bucket.
        assert_eq!(asked.get(), 1);
        let rpc = Network::built_in(LOCALNET).unwrap().rpc;
        assert!(
            world.network.calls()[calls_before..]
                .iter()
                .all(|call| call.address.starts_with(&rpc) && !call.changing),
            "nothing but reads of the chain went out"
        );
    }

    #[scenario]
    async fn the_shipped_channel_answers_every_request_with_tunnel_not_available_and_never_falls_back()
     {
        let channel = NoTunnel;
        let request = |method: Method| HttpRequest {
            method,
            uri: Uri::from_static("http://xs3.invalid/bvaultvaultvaultvaultvaul/key"),
            headers: HeaderMap::new(),
            body: Vec::new(),
        };

        for method in [
            Method::GET,
            Method::HEAD,
            Method::PUT,
            Method::POST,
            Method::DELETE,
        ] {
            let Err(failure) = channel.send(request(method.clone())).await else {
                panic!("{method} was answered");
            };
            assert_eq!(failure.kind, TransportKind::Host, "{method}");
            let ours = failure_of_transport(failure);
            assert_eq!(ours.code, "tunnel_not_available", "{method}");
            assert_eq!(ours.kind, ErrorKind::Unavailable, "{method}");
        }
    }

    // The text of a listing's URI, the chain and the custody come before the channel.

    #[scenario]
    async fn a_uri_that_is_wrong_is_refused_before_the_chain_and_the_channel_are_asked() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let (channel, sent) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);
        let before = world.network.calls().len();

        for (uri, code) in [
            ("vault.acme", "bucket_uri_invalid"),
            ("vault.acme/a", "bucket_uri_invalid"),
            ("xs3://", "bucket_address_invalid"),
            ("xs3://Vault.acme", "bucket_address_invalid"),
            ("xs3://vault", "bucket_ref_invalid"),
            ("xs3://vault.acme/a?v=2", "object_uri_invalid"),
            ("xs3://vault.acme/a b", "object_uri_invalid"),
            ("xs3://vault.acme/../a", "object_uri_invalid"),
        ] {
            let error = call.ls(uri).await.unwrap_err();
            assert_eq!(error.code, code, "{uri}: {}", error.message);
        }

        assert_eq!(
            world.network.calls().len(),
            before,
            "the chain was not asked"
        );
        assert_eq!(sent.get(), 0, "nothing reached the channel");
    }

    #[scenario]
    async fn an_unknown_bucket_and_a_bucket_of_custody_platform_are_refused_before_the_channel() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let (channel, sent) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);

        let unknown = call.ls("xs3://nothing.acme").await.unwrap_err();
        assert_eq!(unknown.code, "bucket_not_found");

        let platform = call.ls("xs3://docs.acme").await.unwrap_err();
        assert_eq!(platform.code, "bucket_custody_platform");
        assert!(
            platform.message.contains("xs3://docs.acme"),
            "{}",
            platform.message
        );
        let by_ref = call
            .ls("xs3://bdocsdocsdocsdocsdocsdocs/a/")
            .await
            .unwrap_err();
        assert_eq!(by_ref.code, "bucket_custody_platform");

        assert_eq!(sent.get(), 0);
        assert_eq!(server.state().requests(Action::Status), 0);
    }

    // The listing.

    #[scenario]
    async fn ls_of_a_bucket_lists_its_objects_with_their_names_sizes_and_versions() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let random = Sequence(Cell::new(0));
        put(&server, &random, "a/1", 10).await;
        put(&server, &random, "a/2", 20_000).await;
        put(&server, &random, "b", 30).await;
        put(&server, &random, "b", 31).await;
        let (channel, _) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);

        let listed = call.ls(VAULT).await.unwrap();

        assert_eq!(listed["organization"], json!("acme"));
        assert_eq!(listed["buckets"], json!([]));
        assert_eq!(keys(&listed), ["a/1", "a/2", "b"]);
        let objects = listed["objects"].as_array().unwrap();
        assert_eq!(objects[0]["kind"], json!("version"));
        assert_eq!(objects[0]["version"], json!("1"));
        assert_eq!(objects[0]["size"], json!("10"));
        assert_eq!(objects[1]["size"], json!("20000"));
        assert_eq!(
            objects[2]["version"],
            json!("2"),
            "the latest version of `b`"
        );
        assert_eq!(objects[2]["size"], json!("31"));
        for object in objects {
            assert!(object["recovered"].is_null());
            let stored: u64 = object["stored_size"].as_str().unwrap().parse().unwrap();
            let size: u64 = object["size"].as_str().unwrap().parse().unwrap();
            assert!(
                stored > size,
                "the ciphertext holds a header and tags: {object}"
            );
            let etag = object["etag"].as_str().unwrap();
            assert!(etag.starts_with('"') && etag.ends_with("-1\""), "{etag}");
            assert!(object["written"].as_str().unwrap().ends_with('Z'));
            assert!(object["author"].is_string());
        }
        assert_eq!(server.state().requests(Action::ListObjects), 1);
    }

    #[scenario]
    async fn ls_of_an_empty_bucket_gives_no_objects() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let (channel, _) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);

        let listed = call.ls(VAULT).await.unwrap();

        assert_eq!(listed["objects"], json!([]));
        assert_eq!(listed["buckets"], json!([]));
        assert_eq!(listed["organization"], json!("acme"));
    }

    #[scenario]
    async fn ls_with_a_prefix_lists_the_keys_under_it_and_a_slash_alone_lists_all() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let random = Sequence(Cell::new(0));
        for key in ["a/1", "a/2", "ab", "b/1"] {
            put(&server, &random, key, 10).await;
        }
        let (channel, _) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);

        let under = call.ls("xs3://vault.acme/a/").await.unwrap();
        assert_eq!(keys(&under), ["a/1", "a/2"]);
        let by_ref = call.ls(&format!("xs3://{VAULT_REF}/b")).await.unwrap();
        assert_eq!(keys(&by_ref), ["b/1"], "by its ref, as by its address");
        let slash = call.ls("xs3://vault.acme/").await.unwrap();
        assert_eq!(keys(&slash), ["a/1", "a/2", "ab", "b/1"]);
        let encoded = call.ls("xs3://vault.acme/a%20b").await.unwrap();
        assert_eq!(
            keys(&encoded),
            Vec::<&str>::new(),
            "a key with a space, written as C36 writes it"
        );
    }

    #[scenario]
    async fn a_listing_follows_every_page_of_the_server_in_its_order() {
        let world = ExampleWorld::new();
        let server = memory_server();
        let random = Sequence(Cell::new(0));
        for key in ["k1", "k2", "k3", "k4", "k5"] {
            put(&server, &random, key, 10).await;
        }
        let (channel, _) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);
        let bucket = world.xs3.bucket(VAULT_ID).unwrap();
        let session = Session::open(&call.ports, Access::Read, &bucket)
            .await
            .unwrap();

        let objects = session.list("", 2).await.unwrap();

        let listed: Vec<&str> = objects.iter().map(|object| object.key.as_str()).collect();
        assert_eq!(listed, ["k1", "k2", "k3", "k4", "k5"]);
        assert_eq!(
            server.state().requests(Action::ListObjects),
            3,
            "2, 2 and 1 keys"
        );
    }

    #[scenario]
    async fn a_continuation_token_the_server_gave_before_ends_the_listing_with_xs3_answer_invalid()
    {
        let world = ExampleWorld::new();
        // One token again and again, and a cycle of two and of three: each ends the listing.
        for tokens in [vec!["t"], vec!["a", "b"], vec!["a", "b", "c"]] {
            let (channel, _) = Channel::new(&memory_server(), Mode::Tokens(tokens.clone()));
            let call = call_with(&world, channel.clone());

            let error = call.ls(VAULT).await.unwrap_err();

            assert_eq!(
                error.code, XS3_ANSWER_INVALID.code,
                "{tokens:?}: {}",
                error.message
            );
            assert!(error.message.contains("twice"), "{}", error.message);
            assert_eq!(
                channel.pages.get(),
                tokens.len() + 1,
                "{tokens:?}: the first token that comes again ends it, after one page more"
            );
        }
    }

    #[scenario]
    async fn a_listing_that_never_ends_stops_at_the_page_ceiling_with_listing_too_long() {
        let world = ExampleWorld::new();
        let (channel, _) = Channel::new(&memory_server(), Mode::Fresh(None));
        let call = call_with(&world, channel.clone());

        let error = call.ls(VAULT).await.unwrap_err();

        // Each page names a token the server never gave before, so no repeat ends it: only the
        // ceiling does, and it is no breach of the contract by the server.
        assert_eq!(error.code, LISTING_TOO_LONG.code, "{}", error.message);
        assert_eq!(error.error_type, ErrorKind::PayloadTooLarge);
        assert_ne!(error.code, XS3_ANSWER_INVALID.code);
        assert!(error.message.contains("prefix"), "{}", error.message);
        assert_eq!(
            channel.pages.get(),
            MAX_LISTING_PAGES as usize,
            "the ceiling is the number of pages read, and no page is asked for beyond it"
        );
    }

    #[scenario]
    async fn a_token_given_before_on_the_ceilings_last_page_is_xs3_answer_invalid() {
        let world = ExampleWorld::new();
        let (channel, _) = Channel::new(&memory_server(), Mode::Repeat(MAX_LISTING_PAGES as usize));
        let call = call_with(&world, channel.clone());

        let error = call.ls(VAULT).await.unwrap_err();

        // Pages 1 to 999 name fresh tokens and the 1000th names the first again: the repeat is
        // judged before the ceiling, so the server breaking the contract is not a long listing.
        assert_eq!(error.code, XS3_ANSWER_INVALID.code, "{}", error.message);
        assert!(error.message.contains("twice"), "{}", error.message);
        assert_eq!(channel.pages.get(), MAX_LISTING_PAGES as usize);
    }

    #[scenario]
    async fn a_listing_whose_last_page_is_the_ceilings_is_whole() {
        let world = ExampleWorld::new();
        let (channel, _) = Channel::new(
            &memory_server(),
            Mode::Fresh(Some(MAX_LISTING_PAGES as usize)),
        );
        let call = call_with(&world, channel.clone());

        let listed = call.ls(VAULT).await.unwrap();

        assert_eq!(keys(&listed), Vec::<&str>::new());
        assert_eq!(channel.pages.get(), MAX_LISTING_PAGES as usize);
    }

    #[scenario]
    async fn the_organization_of_a_listing_is_that_of_the_buckets_identity_not_of_the_key() {
        let world = ExampleWorld::new();
        let bob = substitute_public_key("bob").address();
        world.aura.add_identity("bobco", &bob, &bob);
        let server = memory_server();
        let random = Sequence(Cell::new(0));
        put(&server, &random, "a", 10).await;
        let (channel, _) = Channel::new(&server, Mode::Pass);

        // `bob` acts as the identity `bobco`: the listing of `vault.acme`, a bucket of `acme`, is
        // not refused for it by x (the server's tunnel decides who reads, XS-21), and the answer
        // names the organization of the identity the bucket belongs to, which is `acme`.
        let bobs = call_as(&world, "bob", channel);
        let listed = bobs.ls(VAULT).await.unwrap();

        assert_eq!(listed["organization"], json!("acme"), "{listed}");
        assert_eq!(keys(&listed), ["a"]);
        // The buckets of the same key, listed with no URI, are those of its own organization.
        let own = query::<XS3Router>("s3.query.ls", &bobs.context, &bobs.ports, json!({}))
            .await
            .unwrap();
        assert_eq!(own["organization"], json!("bobco"), "{own}");
        assert_eq!(own["buckets"], json!([]));
    }

    /// The node, except that the read of an identity by its number is never answered.
    struct IdentityReadSilent {
        node: Rc<x_ports_substitute::SubstituteNode>,
    }

    impl x_ports_substitute::SubstituteServer for IdentityReadSilent {
        fn answer(
            &self,
            call: &x_ports_substitute::network::ReceivedCall,
        ) -> x_ports_substitute::network::ServerAnswer {
            let parsed: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
            if parsed["method"] == json!("abci_query")
                && parsed["params"]["path"]
                    == json!(x_ports::chain::identity::IDENTITY_BY_ID.path())
            {
                return x_ports_substitute::network::ServerAnswer::Silent;
            }

            self.node.answer(call)
        }
    }

    #[scenario]
    async fn the_identity_of_the_bucket_is_read_before_the_listing_so_its_failure_costs_no_page() {
        let world = ExampleWorld::new();
        let rpc = world.networks()[0].rpc.clone();
        world.network.place(
            &rpc,
            Rc::new(IdentityReadSilent {
                node: world.node.clone(),
            }),
        );
        let server = memory_server();
        let random = Sequence(Cell::new(0));
        put(&server, &random, "a", 10).await;
        let (channel, sent) = Channel::new(&server, Mode::Pass);

        let error = call_with(&world, channel).ls(VAULT).await.unwrap_err();

        assert_eq!(
            error.code,
            x_ports::network::failures::REQUEST_TIMED_OUT.code
        );
        assert_eq!(
            sent.get(),
            0,
            "a chain failure that comes after a finished listing throws it away: the chain is \
             read first, and nothing is sent to the channel"
        );
        assert_eq!(server.state().requests(Action::ListObjects), 0);
    }

    #[scenario]
    async fn the_status_of_the_leader_gives_the_limits_before_anything_is_listed() {
        let world = ExampleWorld::new();
        let server = memory_server();
        server.set_status(|status| {
            status.max_segment_bytes = 1 << 20;
            status.max_parts = 100;
        });
        let (channel, _) = Channel::new(&server, Mode::Pass);
        let call = call_with(&world, channel);
        let bucket = world.xs3.bucket(VAULT_ID).unwrap();

        let session = Session::open(&call.ports, Access::Read, &bucket)
            .await
            .unwrap();

        assert_eq!(session.limits().max_segment_bytes(), 1 << 20);
        assert_eq!(session.limits().max_parts(), 100);
        assert_eq!(server.state().requests(Action::Status), 1);
        assert_eq!(server.state().requests(Action::ListObjects), 0);
    }

    // The recovered paths.

    fn version(key: &str) -> ListedObject {
        ListedObject::Version {
            key: key.to_owned(),
            version: 3,
            author: 5,
            written_ms: 1_700_000_000_123,
            etag: ETag::parse("\"00000000000000000000000000000000-1\"").unwrap(),
            plaintext_length: 40,
            ciphertext_length: 100,
        }
    }

    fn entry(key: &str) -> ListedObject {
        ListedObject::RecoveredStreamEntry {
            key: key.to_owned(),
            version: 4,
            author: 6,
            written_ms: 1_700_000_000_000,
            etag: ETag::parse("\"11111111111111111111111111111111-1\"").unwrap(),
            size: 77,
        }
    }

    #[scenario]
    async fn a_recovered_path_is_classified_by_the_format_and_shown_as_recovered() {
        let plain = ObjectEntry::of_listed(version("docs/a.txt")).unwrap();
        assert_eq!(plain.kind, ObjectKind::Version);
        assert!(plain.recovered.is_none());
        assert_eq!(plain.written, "2023-11-14T22:13:20.123000000Z");

        let copy = ObjectEntry::of_listed(version(".xs3-recovered/7/objects/docs/a.txt")).unwrap();
        assert_eq!(copy.kind, ObjectKind::RecoveredObject);
        let recovered = copy.recovered.unwrap();
        assert_eq!(recovered.term.to_string(), "7");
        assert_eq!(recovered.name, "docs/a.txt");
        assert!(recovered.number.is_none());
        assert_eq!(copy.size.to_string(), "40");
        assert_eq!(copy.stored_size.unwrap().to_string(), "100");

        let stream = ObjectEntry::of_listed(entry(".xs3-recovered/7/streams/events/12")).unwrap();
        assert_eq!(stream.kind, ObjectKind::RecoveredStreamEntry);
        let recovered = stream.recovered.unwrap();
        assert_eq!(recovered.term.to_string(), "7");
        assert_eq!(recovered.name, "events");
        assert_eq!(recovered.number.unwrap().to_string(), "12");
        assert_eq!(stream.size.to_string(), "77", "the bytes of the entry");
        assert!(
            stream.stored_size.is_none(),
            "an entry has no ciphertext of its own"
        );
        assert_eq!(stream.version.to_string(), "4");
    }

    #[scenario]
    async fn a_recovered_path_is_shown_up_to_1089_bytes_and_no_further() {
        // The longest path is a stream entry: `.xs3-recovered/` (15 bytes), a term of 20 digits,
        // `/streams/` (9), a name of 1024 bytes, `/` and a number of 20 digits.
        let most = u64::MAX;
        let name = "n".repeat(1024);
        let longest = format!(".xs3-recovered/{most}/streams/{name}/{most}");
        assert_eq!(longest.len(), 1089);
        let shown = ObjectEntry::of_listed(entry(&longest)).unwrap();
        assert_eq!(shown.key.len(), 1089);
        assert_eq!(shown.recovered.unwrap().name.len(), 1024);

        // A name of 1025 bytes is none, and so is a key of 1025 bytes.
        let too_long = format!(".xs3-recovered/{most}/streams/{}/{most}", "n".repeat(1025));
        let error = ObjectEntry::of_listed(entry(&too_long)).unwrap_err();
        assert_eq!(error.code, XS3_ANSWER_INVALID.code, "{}", error.message);
        assert_eq!(
            ObjectEntry::of_listed(version(&"k".repeat(1025)))
                .unwrap_err()
                .code,
            XS3_ANSWER_INVALID.code
        );
        assert_eq!(
            ObjectEntry::of_listed(version(&"k".repeat(1024)))
                .unwrap()
                .key
                .len(),
            1024
        );

        // The copy of an object with a key of 1024 bytes and a term of 20 digits is 1068 bytes.
        let copy = format!(".xs3-recovered/{most}/objects/{}", "k".repeat(1024));
        assert_eq!(copy.len(), 1068);
        assert_eq!(
            ObjectEntry::of_listed(version(&copy)).unwrap().kind,
            ObjectKind::RecoveredObject
        );
    }

    #[scenario]
    async fn a_listing_that_breaks_the_form_of_a_kind_is_the_server_breaking_the_contract() {
        for listed in [
            // A version at the path of a stream entry.
            version(".xs3-recovered/7/streams/events/12"),
            // A stream entry anywhere else, or at the path of an object copy.
            entry("events/12"),
            entry(".xs3-recovered/7/objects/docs/a.txt"),
            // A path under the prefix that is none of the two forms.
            version(".xs3-recovered/seven/objects/docs/a.txt"),
            // A control character in a key.
            version("a\u{7}b"),
        ] {
            let key = listed.key().to_owned();
            let error = ObjectEntry::of_listed(listed).unwrap_err();
            assert_eq!(
                error.code, XS3_ANSWER_INVALID.code,
                "{key:?}: {}",
                error.message
            );
        }
    }

    // Each kind of failure of the transport has its code.

    #[scenario]
    async fn each_kind_of_transport_failure_has_its_code() {
        let by_kind = |failure: TransportFailure| {
            let failure = failure_of_transport(failure);
            (failure.code, failure.kind)
        };

        assert_eq!(
            by_kind(TransportFailure::closed("closed")),
            (TUNNEL_CLOSED.code.to_owned(), ErrorKind::Unavailable)
        );
        assert_eq!(
            by_kind(TransportFailure::cut("cut")),
            (TUNNEL_CUT.code.to_owned(), ErrorKind::BadGateway)
        );
        assert_eq!(
            by_kind(TransportFailure::malformed("bytes")),
            (
                TUNNEL_ANSWER_MALFORMED.code.to_owned(),
                ErrorKind::BadGateway
            )
        );
        assert_eq!(
            by_kind(TransportFailure::cancelled("stop")),
            ("cancelled".to_owned(), ErrorKind::Cancelled)
        );
        // A host failure that carries a failure of x is that failure, unchanged.
        let own = Failure::new(ErrorKind::Unavailable, "call_ended", "the call ended");
        assert_eq!(
            failure_of_transport(TransportFailure::host("ended", own.clone())),
            own
        );
        // One that carries any other error is `tunnel_failed`, with the host's message.
        let other =
            failure_of_transport(TransportFailure::host("the tunnel broke", std::fmt::Error));
        assert_eq!(other.code, TUNNEL_FAILED.code);
        assert!(
            other.message.contains("the tunnel broke"),
            "{}",
            other.message
        );
        // The same kind built by hand with no source, which a host should not make, is not lost.
        let no_source = TransportFailure {
            kind: TransportKind::Host,
            message: "lost".to_owned(),
            source: None,
        };
        assert_eq!(failure_of_transport(no_source).code, TUNNEL_FAILED.code);
    }

    #[scenario]
    async fn a_failure_of_the_channel_ends_a_listing_with_its_code_and_a_read_is_tried_again_only_when_closed()
     {
        let world = ExampleWorld::new();

        // Closed on every attempt: a read is sent `READ_ATTEMPTS` times, then the call ends.
        let server = memory_server();
        let closed = (0..READ_ATTEMPTS)
            .map(|_| TransportFailure::closed("closed"))
            .collect();
        let (channel, sent) = Channel::new(&server, Mode::Fail(RefCell::new(closed)));
        let error = call_with(&world, channel).ls(VAULT).await.unwrap_err();
        assert_eq!(error.code, TUNNEL_CLOSED.code);
        assert_eq!(error.error_type, ErrorKind::Unavailable);
        assert_eq!(sent.get(), READ_ATTEMPTS);

        // Closed once: the second attempt reads, and the listing goes on.
        let random = Sequence(Cell::new(0));
        put(&server, &random, "a", 10).await;
        let once = VecDeque::from([TransportFailure::closed("closed")]);
        let (channel, sent) = Channel::new(&server, Mode::Fail(RefCell::new(once)));
        let listed = call_with(&world, channel).ls(VAULT).await.unwrap();
        assert_eq!(keys(&listed), ["a"]);
        assert_eq!(sent.get(), 3, "status twice, then the one page");

        // The others end the call at once, without a second attempt.
        for (failure, code) in [
            (
                TransportFailure::malformed("bytes"),
                TUNNEL_ANSWER_MALFORMED.code,
            ),
            (TransportFailure::cancelled("stop"), "cancelled"),
            (TransportFailure::cut("cut"), TUNNEL_CUT.code),
            (
                TransportFailure::host("odd", std::fmt::Error),
                TUNNEL_FAILED.code,
            ),
        ] {
            let script = VecDeque::from([failure]);
            let (channel, sent) = Channel::new(&server, Mode::Fail(RefCell::new(script)));
            let error = call_with(&world, channel).ls(VAULT).await.unwrap_err();
            assert_eq!(error.code, code, "{}", error.message);
            assert_eq!(sent.get(), 1, "{code} is not tried again");
        }
    }

    #[scenario]
    async fn a_body_that_is_cut_is_tunnel_cut() {
        let world = ExampleWorld::new();
        let (channel, sent) = Channel::new(&memory_server(), Mode::CutBody);

        let error = call_with(&world, channel).ls(VAULT).await.unwrap_err();

        assert_eq!(error.code, TUNNEL_CUT.code, "{}", error.message);
        assert_eq!(sent.get(), 1);
    }

    #[scenario]
    async fn a_refusal_of_the_server_ends_a_listing_with_its_code_and_what_it_said() {
        let world = ExampleWorld::new();
        let server = memory_server();
        server.faults().refuse(
            Action::ListObjects,
            1,
            ServerError {
                refusal: Refusal::Plain(PlainCode::new(ServerCode::AccessDenied).unwrap()),
                message: "outside the scope of the tunnel".to_owned(),
            },
        );
        let (channel, _) = Channel::new(&server, Mode::Pass);

        let error = call_with(&world, channel).ls(VAULT).await.unwrap_err();

        assert_eq!(error.code, XS3_ACCESS_DENIED.code);
        assert_eq!(error.error_type, ErrorKind::Forbidden);
        assert!(error.message.contains("AccessDenied"), "{}", error.message);
        assert!(
            error.message.contains("outside the scope of the tunnel"),
            "{}",
            error.message
        );
    }

    #[scenario]
    async fn the_refusals_that_carry_a_header_say_it_and_a_code_outside_the_table_is_invalid() {
        let refused = |refusal: Refusal| {
            failure_of_server(&ServerError {
                refusal,
                message: "said".to_owned(),
            })
        };
        let plain = |code: ServerCode| Refusal::Plain(PlainCode::new(code).unwrap());

        let not_leader = refused(Refusal::NotLeader { term: 9 });
        assert_eq!(not_leader.code, XS3_NOT_LEADER.code);
        assert!(
            not_leader.message.contains("term is 9"),
            "{}",
            not_leader.message
        );
        let stale = refused(Refusal::ChainStale {
            retry_after_secs: 4,
        });
        assert_eq!(stale.code, XS3_UNAVAILABLE.code);
        assert!(stale.message.contains("4 s"), "{}", stale.message);
        let epoch = refused(Refusal::KeyEpochStale { epoch: 6 });
        assert_eq!(epoch.code, XS3_KEY_EPOCH_STALE.code);
        assert!(epoch.message.contains("epoch is 6"), "{}", epoch.message);
        assert_eq!(
            refused(plain(ServerCode::NoSuchKey)).code,
            XS3_NOT_FOUND.code
        );
        assert_eq!(
            refused(plain(ServerCode::PreconditionFailed)).code,
            XS3_CONFLICT.code
        );
    }

    #[scenario]
    async fn an_error_of_the_client_that_is_no_answer_of_the_server_has_a_code_of_its_own() {
        let randomness = failure_of_client(ClientError::Random(RandomFailed));
        assert_eq!(randomness.code, "randomness_failed");
        let refused = failure_of_client(ClientError::SourceChanged);
        assert_eq!(refused.code, XS3_CLIENT_REFUSED.code);
        assert_eq!(refused.kind, ErrorKind::BadRequest);
        let transport = failure_of_client(ClientError::Transport(TransportFailure::closed("c")));
        assert_eq!(transport.code, TUNNEL_CLOSED.code);
    }

    // The method decides read or change.

    #[scenario]
    async fn the_transport_of_a_query_sends_get_and_head_only_and_a_change_is_sent_once() {
        let server = memory_server();
        let request = |method: Method| HttpRequest {
            method,
            uri: Uri::from_static("http://xs3.invalid/bvaultvaultvaultvaultvaul/_xs3/v1/status"),
            headers: HeaderMap::new(),
            body: Vec::new(),
        };

        // A query's transport refuses a method that changes before anything is sent.
        let (channel, sent) = Channel::new(&server, Mode::Pass);
        let reading = CallTransport::new(channel, Access::Read);
        for method in [Method::PUT, Method::POST, Method::DELETE] {
            let Err(failure) = reading.send(request(method.clone())).await else {
                panic!("{method} was sent by a query");
            };
            assert_eq!(
                failure_of_transport(failure).code,
                CHANNEL_NOT_READ.code,
                "{method}"
            );
        }
        assert_eq!(sent.get(), 0);
        reading.send(request(Method::GET)).await.unwrap();
        // HEAD is a read too: it reaches the channel, whatever the server answers it.
        let _ = reading.send(request(Method::HEAD)).await;
        assert_eq!(sent.get(), 2);

        // A command's transport sends every method, a change once and a read again when closed.
        for method in [Method::PUT, Method::POST, Method::DELETE, Method::GET] {
            let closed = (0..READ_ATTEMPTS)
                .map(|_| TransportFailure::closed("closed"))
                .collect();
            let (channel, sent) = Channel::new(&server, Mode::Fail(RefCell::new(closed)));
            let changing = CallTransport::new(channel, Access::Change);
            let Err(failure) = changing.send(request(method.clone())).await else {
                panic!("{method} was answered");
            };
            assert_eq!(failure.kind, TransportKind::Closed);
            let attempts = if method == Method::GET {
                READ_ATTEMPTS
            } else {
                1
            };
            assert_eq!(sent.get(), attempts, "{method}");
        }
    }

    // `cp xs3://<bucket>/<key>[?v=<n>] <path>` (step OB-3b): a download of one object, or of one
    // version, of a bucket of custody `owner` to a file, as a stream with progress items (X-33,
    // X-34). The scenarios give the router the files port of a test, which counts what the router
    // asks of it, and the channel of the server inside the process.
    mod cp {
        use futures::StreamExt as _;
        use korea_core::neutral::{StreamPart, subscribe_command};
        use x_ports::files::unavailable_files::UnavailableFiles;
        use x_ports::files::{FileChunks, FileEntry, FileStat, FileWritten, Files, FilesRead};
        use x_ports::port_set::{FromCallPorts, SimplePorts};
        use x_ports::signer::{
            Approval, Approved, BucketOpening, KeyInfo, OpenedAnswer, Signer, SignerRead,
        };
        use x_ports_substitute::SubstituteFiles;
        use x_ports_substitute::signer::SubstituteSigner;
        use x_router_s3::key_check::S3KeyCheck;
        use x_router_s3::ports::S3Ports;

        use super::*;

        const MIB: usize = 1 << 20;
        const OUT: &str = "out.bin";
        const PART: &str = "out.bin.x-part";
        const STATE: &str = "out.bin.x-part.json";

        /// A call of the files port the router made, in the order it made it.
        #[derive(Debug, Clone, PartialEq, Eq)]
        enum FilesCall {
            Write(String),
            WriteFrom(String, u64),
            Promote(String, String),
            Remove(String),
        }

        /// The files of the world, counting what the router asks of them to change.
        struct SpyFiles {
            inner: SubstituteFiles,
            calls: Rc<RefCell<Vec<FilesCall>>>,
        }

        #[async_trait(?Send)]
        impl FilesRead for SpyFiles {
            async fn read(&self, path: &str) -> Result<FileChunks, Failure> {
                self.inner.read(path).await
            }

            async fn read_from(&self, path: &str, offset: u64) -> Result<FileChunks, Failure> {
                self.inner.read_from(path, offset).await
            }

            async fn stat(&self, path: &str) -> Result<FileStat, Failure> {
                self.inner.stat(path).await
            }

            async fn list(&self, directory: &str) -> Result<Vec<FileEntry>, Failure> {
                self.inner.list(directory).await
            }
        }

        #[async_trait(?Send)]
        impl Files for SpyFiles {
            async fn write(
                &self,
                context: &CallContext,
                path: &str,
                chunks: FileChunks,
            ) -> Result<FileWritten, Failure> {
                self.calls
                    .borrow_mut()
                    .push(FilesCall::Write(path.to_owned()));

                self.inner.write(context, path, chunks).await
            }

            async fn write_from(
                &self,
                context: &CallContext,
                part: &str,
                offset: u64,
                chunks: FileChunks,
            ) -> Result<FileWritten, Failure> {
                self.calls
                    .borrow_mut()
                    .push(FilesCall::WriteFrom(part.to_owned(), offset));

                self.inner.write_from(context, part, offset, chunks).await
            }

            async fn promote(
                &self,
                context: &CallContext,
                part: &str,
                target: &str,
            ) -> Result<FileWritten, Failure> {
                self.calls
                    .borrow_mut()
                    .push(FilesCall::Promote(part.to_owned(), target.to_owned()));

                self.inner.promote(context, part, target).await
            }

            async fn remove(&self, context: &CallContext, path: &str) -> Result<(), Failure> {
                self.calls
                    .borrow_mut()
                    .push(FilesCall::Remove(path.to_owned()));

                self.inner.remove(context, path).await
            }
        }

        /// A signer that holds the world's keys and counts the openings of a bucket's keys.
        struct CountingSigner {
            inner: Rc<SubstituteSigner>,
            openings: Rc<Cell<u32>>,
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

            async fn open_bucket_keys(
                &self,
                opening: &BucketOpening,
            ) -> Result<OpenedAnswer, Failure> {
                self.openings.set(self.openings.get() + 1);

                self.inner.open_bucket_keys(opening).await
            }
        }

        /// The ports of one call of `cp`: the queries' and the commands', with the channel under
        /// the client of XS3, and the means to cancel the call.
        struct Cp {
            context: Rc<CallContext>,
            cancellation: Cancellation,
            read: S3PortsRead,
            command: S3Ports,
            _life: CallLife,
            _set: PortSet,
        }

        /// What a stream gave: its items in order, and how it ended.
        struct Given {
            items: Vec<Value>,
            end: Result<Value, CallError>,
        }

        fn cp_on(simple: SimplePorts, channel: Rc<dyn HttpTransport>) -> Cp {
            let set = PortSet::new(simple).with_key_check(Rc::new(S3KeyCheck));
            let label = ExampleWorld::KEY;
            let key = NamedKey {
                label: KeyLabel::parse(label).unwrap(),
                public_key: substitute_public_key(label),
                delegated: None,
            };
            let cancellation = Cancellation::new();
            let context = Rc::new(CallContext::new(CallContextOptions {
                acting_key: Some(key),
                named_keys: Vec::new(),
                cancellation: cancellation.clone(),
            }));
            let (ports, life) = set.for_call(CallBinding {
                network: Network::built_in(LOCALNET),
                context: context.clone(),
            });
            let mut read = S3PortsRead::from_call_ports_read(&ports.read());
            read.channel = channel.clone();
            let mut command = S3Ports::from_call_ports(&ports);
            command.channel = channel;

            Cp {
                context,
                cancellation,
                read,
                command,
                _life: life,
                _set: set,
            }
        }

        impl Cp {
            /// The plan of the stream, the query of the same name.
            async fn plan(&self, request: Value) -> Result<Value, CallError> {
                query::<XS3Router>("s3.query.cp", &self.context, &self.read, request).await
            }

            /// The stream with its items; the call is cancelled once it gave `cancel_after`
            /// items.
            async fn run(&self, request: Value, cancel_after: Option<usize>) -> Given {
                let mut items = Vec::new();
                let opened = subscribe_command::<XS3Router>(
                    "s3.stream.cp",
                    &self.context,
                    &self.read,
                    &self.command,
                    request,
                )
                .await;
                let mut stream = match opened {
                    Ok(stream) => stream,
                    Err(error) => {
                        return Given {
                            items,
                            end: Err(error),
                        };
                    }
                };
                let end = loop {
                    match stream.next().await {
                        Some(Ok(StreamPart::Item(item))) => {
                            items.push(item);
                            if Some(items.len()) == cancel_after {
                                self.cancellation.cancel();
                            }
                        }
                        Some(Ok(StreamPart::Response(response))) => break Ok(response),
                        Some(Err(error)) => break Err(error),
                        None => panic!("the stream ended with neither its response nor an error"),
                    }
                };

                Given { items, end }
            }

            async fn cp(&self, request: Value) -> Given {
                self.run(request, None).await
            }
        }

        /// The world of the examples with a server inside the process, which holds the bucket
        /// `vault.acme` at the epoch the world's vault is at, 2, and the files port the router
        /// gets, which counts the calls that change.
        struct Setup {
            world: ExampleWorld,
            server: MemoryServer,
            random: Sequence,
            calls: Rc<RefCell<Vec<FilesCall>>>,
        }

        impl Setup {
            fn new() -> Self {
                Self::at_epoch(2)
            }

            /// The server at the epoch `epoch`, from which a scenario moves it on with
            /// `server.rotate`.
            fn at_epoch(epoch: u64) -> Self {
                Self {
                    world: ExampleWorld::new(),
                    server: MemoryServer::new(MemoryConfig::new(VAULT_ID, epoch)),
                    random: Sequence(Cell::new(0)),
                    calls: Rc::default(),
                }
            }

            /// Writes `plain` as `key` at `epoch`, with the key the world's vault opens for it:
            /// the number of the epoch, repeated 32 times.
            async fn put(&self, key: &str, epoch: u64, plain: &[u8]) {
                let write_key = WriteKey {
                    bucket_id: VAULT_ID,
                    epoch,
                    key: EpochKey::from_bytes([epoch as u8; 32]),
                };
                let chain = ChainId::parse("aura-local-1").unwrap();
                let api: &dyn Api = &self.server;
                Client::new(api, &self.random, chain, VAULT_ID)
                    .put(
                        PutRequest {
                            key,
                            modified_ms: 1_700_000_000_000,
                            metadata: Vec::new(),
                            size: plain.len() as u64,
                            condition: None,
                            write_key: &write_key,
                        },
                        &Bytes(plain.to_vec()),
                    )
                    .await
                    .unwrap();
            }

            /// The simple ports of the world with the files port that counts.
            fn simple(&self) -> SimplePorts {
                SimplePorts {
                    files: Rc::new(SpyFiles {
                        inner: self.world.files.clone(),
                        calls: self.calls.clone(),
                    }),
                    ..self.world.simple_ports()
                }
            }

            /// A call over a channel that does `mode` with the server's answers, and the count of
            /// the requests the channel was asked to send.
            fn call_through(&self, mode: Mode) -> (Cp, Rc<Cell<u32>>) {
                let (channel, sent) = Channel::new(&self.server, mode);

                (cp_on(self.simple(), channel), sent)
            }

            fn call(&self) -> (Cp, Rc<Cell<u32>>) {
                self.call_through(Mode::Pass)
            }

            fn files(&self) -> &SubstituteFiles {
                &self.world.files
            }

            /// How many reads of the chain's node the world has answered.
            fn chain_calls(&self) -> usize {
                self.world.network.calls().len()
            }

            fn calls_since(&self, before: usize) -> Vec<FilesCall> {
                self.calls.borrow()[before..].to_vec()
            }
        }

        /// A file of `length` bytes that is none of the others for another `seed`.
        fn plain(length: usize, seed: u8) -> Vec<u8> {
            (0..length)
                .map(|index| (index as u8).wrapping_mul(31).wrapping_add(seed))
                .collect()
        }

        /// The URI of the object `key` of the vault.
        fn object(key: &str) -> String {
            format!("{VAULT}/{key}")
        }

        fn request(source: &str, target: &str) -> Value {
            json!({ "source": source, "target": target })
        }

        fn response(key: &str, version: &str, bytes: usize, resumed: bool) -> Value {
            json!({
                "bucket": "vault.acme",
                "key": key,
                "version": version,
                "bytes": bytes.to_string(),
                "target": OUT,
                "resumed": resumed,
                "organization": "acme",
            })
        }

        fn progress(done: usize, total: usize) -> Value {
            json!({ "bytes_done": done.to_string(), "bytes_total": total.to_string() })
        }

        fn state_text(bucket: &str, key: &str, version: &str, fingerprint: &str) -> String {
            json!({
                "format": "x/s3-download/v1",
                "bucket": bucket,
                "key": key,
                "version": version,
                "fingerprint": fingerprint,
            })
            .to_string()
        }

        // The whole download.

        #[scenario]
        async fn a_download_writes_the_object_to_the_target_and_answers_with_what_it_wrote() {
            let setup = Setup::new();
            let bytes = plain(10_000, 1);
            setup.put("reports/q3.txt", 2, &bytes).await;
            let (call, _) = setup.call();

            let given = call.cp(request(&object("reports/q3.txt"), OUT)).await;

            assert_eq!(
                given.end.unwrap(),
                response("reports/q3.txt", "1", 10_000, false)
            );
            assert_eq!(given.items, vec![progress(10_000, 10_000)]);
            assert_eq!(setup.files().get(OUT), Some(bytes));
            assert_eq!(
                setup.files().stored(),
                vec![(OUT.to_owned(), 10_000)],
                "neither the part nor its state is left"
            );
        }

        #[scenario]
        async fn an_empty_object_is_downloaded_as_an_empty_file_with_one_item() {
            let setup = Setup::new();
            setup.put("empty", 2, &[]).await;
            let (call, _) = setup.call();

            let given = call.cp(request(&object("empty"), OUT)).await;

            assert_eq!(given.end.unwrap(), response("empty", "1", 0, false));
            assert_eq!(given.items, vec![progress(0, 0)]);
            assert_eq!(setup.files().get(OUT), Some(Vec::new()));
            assert_eq!(setup.files().stored(), vec![(OUT.to_owned(), 0)]);
        }

        #[scenario]
        async fn the_part_and_the_state_are_written_only_through_write_from_and_write() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(10_000, 2)).await;
            let (call, _) = setup.call();

            call.cp(request(&object("a"), OUT)).await.end.unwrap();

            // The modes of the part and of the state, 0600, are the port's to give (OB-3a): the
            // router reaches them through `write_from` and `write` and through nothing else, and
            // puts the part in place with `promote`.
            assert_eq!(
                *setup.calls.borrow(),
                vec![
                    FilesCall::Write(STATE.to_owned()),
                    FilesCall::WriteFrom(PART.to_owned(), 0),
                    FilesCall::Promote(PART.to_owned(), OUT.to_owned()),
                    FilesCall::Remove(STATE.to_owned()),
                ]
            );
        }

        #[scenario]
        async fn a_version_is_downloaded_with_its_number_and_without_it_the_current_one_is() {
            let setup = Setup::at_epoch(1);
            let first = plain(3_000, 3);
            let second = plain(4_000, 4);
            setup.put("doc.txt", 1, &first).await;
            assert!(setup.server.rotate(2).is_ok());
            setup.put("doc.txt", 2, &second).await;
            let (call, _) = setup.call();

            let old = call.cp(request(&format!("{VAULT}/doc.txt?v=1"), OUT)).await;
            assert_eq!(old.end.unwrap(), response("doc.txt", "1", 3_000, false));
            assert_eq!(setup.files().get(OUT), Some(first));

            let (call, _) = setup.call();
            let current = call.cp(request(&object("doc.txt"), OUT)).await;
            assert_eq!(current.end.unwrap(), response("doc.txt", "2", 4_000, false));
            assert_eq!(setup.files().get(OUT), Some(second));
        }

        #[scenario]
        async fn the_items_carry_the_bytes_done_and_the_total_one_for_each_mib_and_one_at_the_end()
        {
            let setup = Setup::new();
            let total = 2 * MIB + MIB / 2;
            setup.put("big.bin", 2, &plain(total, 5)).await;
            let (call, _) = setup.call();

            let given = call.cp(request(&object("big.bin"), OUT)).await;

            given.end.unwrap();
            assert_eq!(
                given.items,
                vec![
                    progress(MIB, total),
                    progress(2 * MIB, total),
                    progress(total, total)
                ]
            );
        }

        #[scenario]
        async fn a_whole_number_of_mib_gives_no_item_twice() {
            let setup = Setup::new();
            setup.put("two.bin", 2, &plain(2 * MIB, 6)).await;
            let (call, _) = setup.call();

            let given = call.cp(request(&object("two.bin"), OUT)).await;

            given.end.unwrap();
            assert_eq!(
                given.items,
                vec![progress(MIB, 2 * MIB), progress(2 * MIB, 2 * MIB)]
            );
        }

        // The part, its state and the resume.

        /// The state of a download of `big.bin` that a call cancelled after its first item left,
        /// and the bytes of the object.
        async fn cancelled_after_the_first_mib(setup: &Setup) -> Vec<u8> {
            let bytes = plain(2 * MIB + MIB / 2, 7);
            setup.put("big.bin", 2, &bytes).await;
            let (first, _) = setup.call();

            let given = first.run(request(&object("big.bin"), OUT), Some(1)).await;

            assert_eq!(given.items, vec![progress(MIB, bytes.len())]);
            assert_eq!(given.end.unwrap_err().code, "cancelled");

            bytes
        }

        #[scenario]
        async fn a_cancelled_download_leaves_the_part_and_the_state_behind() {
            let setup = Setup::new();
            let bytes = cancelled_after_the_first_mib(&setup).await;

            assert_eq!(setup.files().get(PART), Some(bytes[..MIB].to_vec()));
            assert_eq!(setup.files().get(OUT), None);
            let state: Value = serde_json::from_slice(&setup.files().get(STATE).unwrap()).unwrap();
            assert_eq!(state["format"], json!("x/s3-download/v1"));
            assert_eq!(state["bucket"], json!("vault.acme"));
            assert_eq!(state["key"], json!("big.bin"));
            assert_eq!(state["version"], json!("1"));
            let fingerprint = state["fingerprint"].as_str().unwrap();
            assert_eq!(fingerprint.len(), 128, "{fingerprint}");
            assert!(fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert_eq!(
                state.as_object().unwrap().len(),
                5,
                "the state has these five fields and no other"
            );
        }

        #[scenario]
        async fn the_next_call_resumes_from_the_part_and_the_whole_file_is_verified() {
            let setup = Setup::new();
            let bytes = cancelled_after_the_first_mib(&setup).await;
            let before = setup.calls.borrow().len();
            let (second, _) = setup.call();

            let given = second.cp(request(&object("big.bin"), OUT)).await;

            assert_eq!(
                given.end.unwrap(),
                response("big.bin", "1", bytes.len(), true)
            );
            // The first item is at 2 MiB: the call went on from the 1 MiB of the part.
            assert_eq!(
                given.items,
                vec![
                    progress(2 * MIB, bytes.len()),
                    progress(bytes.len(), bytes.len())
                ]
            );
            assert_eq!(setup.files().get(OUT), Some(bytes));
            assert_eq!(
                setup.files().stored(),
                vec![(OUT.to_owned(), 2 * MIB as u64 + (MIB / 2) as u64)]
            );
            assert_eq!(
                setup.calls_since(before)[0],
                FilesCall::WriteFrom(PART.to_owned(), MIB as u64),
                "the state was no new one: the first change is the part's tail"
            );
        }

        #[scenario]
        async fn a_resumed_download_whose_part_is_damaged_fails_its_verification_and_cuts_the_part()
        {
            let setup = Setup::new();
            let bytes = cancelled_after_the_first_mib(&setup).await;
            let mut damaged = setup.files().get(PART).unwrap();
            damaged[5] ^= 0xff;
            setup.files().put(PART, damaged);
            let (second, _) = setup.call();

            let given = second.cp(request(&object("big.bin"), OUT)).await;

            let error = given.end.unwrap_err();
            assert_eq!(error.code, "xs3_download_mismatch", "{}", error.message);
            assert_eq!(setup.files().get(OUT), None, "nothing is promoted");
            assert_eq!(
                setup.files().get(PART),
                Some(Vec::new()),
                "the part is cut to zero"
            );

            // The next call starts from zero and finishes.
            let (third, _) = setup.call();
            let given = third.cp(request(&object("big.bin"), OUT)).await;
            assert_eq!(
                given.end.unwrap(),
                response("big.bin", "1", bytes.len(), false)
            );
            assert_eq!(setup.files().get(OUT), Some(bytes));
        }

        #[scenario]
        async fn a_new_version_of_the_object_cuts_the_part_and_the_download_starts_over() {
            let setup = Setup::new();
            let old = cancelled_after_the_first_mib(&setup).await;
            let new = plain(old.len(), 8);
            setup.put("big.bin", 2, &new).await;
            let before = setup.calls.borrow().len();
            let (second, _) = setup.call();

            let given = second.cp(request(&object("big.bin"), OUT)).await;

            assert_eq!(
                given.end.unwrap(),
                response("big.bin", "2", new.len(), false)
            );
            assert_eq!(
                given.items,
                vec![
                    progress(MIB, new.len()),
                    progress(2 * MIB, new.len()),
                    progress(new.len(), new.len())
                ]
            );
            assert_eq!(setup.files().get(OUT), Some(new));
            let calls = setup.calls_since(before);
            assert_eq!(
                calls[..2],
                [
                    FilesCall::WriteFrom(PART.to_owned(), 0),
                    FilesCall::Write(STATE.to_owned())
                ],
                "the part is cut, and the state of the new version is written: {calls:?}"
            );
        }

        #[scenario]
        async fn a_state_that_does_not_parse_or_names_another_bucket_key_or_version_is_not_trusted()
        {
            let zeros = "0".repeat(128);
            let ones = "1".repeat(128);
            let cases = [
                ("a state that is no JSON", "not json".to_owned(), "big.bin"),
                (
                    "a state of another format",
                    state_text("vault.acme", "big.bin", "1", &zeros)
                        .replace("x/s3-download/v1", "x/s3-download/v0"),
                    "big.bin",
                ),
                (
                    "a state with a field more",
                    state_text("vault.acme", "big.bin", "1", &zeros).replace('}', ",\"extra\":1}"),
                    "big.bin",
                ),
                (
                    "a state of another bucket",
                    state_text("docs.acme", "big.bin", "1", &zeros),
                    "big.bin",
                ),
                (
                    "a state of another key",
                    state_text("vault.acme", "other.bin", "1", &zeros),
                    "big.bin",
                ),
                (
                    "a state of another version than `?v=` names",
                    state_text("vault.acme", "big.bin", "2", &zeros),
                    "big.bin?v=1",
                ),
                (
                    "a state with a fingerprint that is no hex",
                    state_text("vault.acme", "big.bin", "1", &"x".repeat(128)),
                    "big.bin",
                ),
                (
                    "a state with the fingerprint of no version",
                    state_text("vault.acme", "big.bin", "1", &ones),
                    "big.bin",
                ),
            ];

            for (what, state, name) in cases {
                let setup = Setup::new();
                let bytes = plain(MIB + 5_000, 9);
                setup.put("big.bin", 2, &bytes).await;
                setup.files().put(PART, vec![9; 5_000]);
                setup.files().put(STATE, state.into_bytes());
                let (call, _) = setup.call();

                let given = call.cp(request(&object(name), OUT)).await;

                assert_eq!(
                    given.end.unwrap(),
                    response("big.bin", "1", bytes.len(), false),
                    "{what}"
                );
                assert_eq!(setup.files().get(OUT), Some(bytes), "{what}");
                assert_eq!(setup.files().stored().len(), 1, "{what}");
            }
        }

        #[scenario]
        async fn a_part_without_a_state_is_cut_and_the_download_starts_over() {
            let setup = Setup::new();
            let bytes = plain(30_000, 10);
            setup.put("a", 2, &bytes).await;
            setup.files().put(PART, vec![9; 5_000]);
            let (call, _) = setup.call();

            let given = call.cp(request(&object("a"), OUT)).await;

            assert_eq!(given.end.unwrap(), response("a", "1", bytes.len(), false));
            assert_eq!(setup.files().get(OUT), Some(bytes));
            assert_eq!(
                setup.calls.borrow()[0],
                FilesCall::WriteFrom(PART.to_owned(), 0),
                "the part is cut before the state is written"
            );
        }

        #[scenario]
        async fn the_state_is_removed_after_the_part_is_promoted() {
            let setup = Setup::new();
            let bytes = cancelled_after_the_first_mib(&setup).await;
            assert!(setup.files().get(STATE).is_some());
            let (second, _) = setup.call();

            second
                .cp(request(&object("big.bin"), OUT))
                .await
                .end
                .unwrap();

            assert_eq!(setup.files().get(STATE), None);
            assert_eq!(setup.files().get(PART), None);
            assert_eq!(setup.files().get(OUT), Some(bytes));
        }

        // The target.

        #[scenario]
        async fn no_overwrite_refuses_a_target_that_exists_before_anything_is_asked() {
            let setup = Setup::new();
            let bytes = plain(1_000, 11);
            setup.put("a", 2, &bytes).await;
            setup.files().put(OUT, b"mine".to_vec());
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();
            let mut refused = request(&object("a"), OUT);
            refused["no_overwrite"] = json!(true);

            let given = call.cp(refused).await;

            let error = given.end.unwrap_err();
            assert_eq!(error.code, "target_exists", "{}", error.message);
            assert!(error.message.contains(OUT), "{}", error.message);
            assert!(given.items.is_empty());
            assert_eq!(setup.files().get(OUT), Some(b"mine".to_vec()));
            assert_eq!(sent.get(), 0, "the channel was not asked");
            assert_eq!(setup.chain_calls(), chain, "the chain was not asked");
            assert!(setup.calls.borrow().is_empty());

            // Without the flag the target is replaced.
            let (call, _) = setup.call();
            let given = call.cp(request(&object("a"), OUT)).await;
            given.end.unwrap();
            assert_eq!(setup.files().get(OUT), Some(bytes));
        }

        #[scenario]
        async fn a_target_that_is_a_directory_is_file_not_regular_before_anything_is_asked() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(1_000, 12)).await;
            setup.files().make_directory(OUT);
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();

            let given = call.cp(request(&object("a"), OUT)).await;

            assert_eq!(given.end.unwrap_err().code, "file_not_regular");
            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
            assert!(setup.calls.borrow().is_empty());
        }

        // What is refused before the chain or the channel is asked.

        #[scenario]
        async fn exactly_one_side_is_xs3_and_a_dash_and_an_upload_are_named_refusals() {
            let setup = Setup::new();
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();
            let vault = object("a");

            for (source, target, code) in [
                ("a.txt", "b.txt", "cp_sides_invalid"),
                (vault.as_str(), vault.as_str(), "cp_sides_invalid"),
                ("-", "b.txt", "cp_stdio_not_available"),
                (vault.as_str(), "-", "cp_stdio_not_available"),
                ("a.txt", vault.as_str(), "cp_upload_not_available"),
                ("-", vault.as_str(), "cp_stdio_not_available"),
            ] {
                let given = call.cp(request(source, target)).await;
                let error = given.end.unwrap_err();
                assert_eq!(error.code, code, "{source} {target}: {}", error.message);
                assert!(given.items.is_empty());

                let planned = call.plan(request(source, target)).await.unwrap_err();
                assert_eq!(planned.code, code, "the plan of {source} {target}");
            }

            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
            assert!(setup.calls.borrow().is_empty());
        }

        #[scenario]
        async fn a_uri_that_is_no_object_is_refused_before_anything_is_asked() {
            let setup = Setup::new();
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();

            for source in [
                VAULT,
                "xs3://vault.acme/a?v=0",
                "xs3://vault.acme/a b",
                "xs3://vault.acme/../a",
            ] {
                let error = call.cp(request(source, OUT)).await.end.unwrap_err();
                assert_eq!(
                    error.code, "object_uri_invalid",
                    "{source}: {}",
                    error.message
                );
            }

            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
        }

        #[scenario]
        async fn a_recovered_stream_entry_is_refused_before_anything_is_asked() {
            let setup = Setup::new();
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();

            let given = call
                .cp(request(&object(".xs3-recovered/7/streams/events/12"), OUT))
                .await;

            let error = given.end.unwrap_err();
            assert_eq!(error.code, "recovered_stream_entry", "{}", error.message);
            assert!(given.items.is_empty());
            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
            assert!(setup.calls.borrow().is_empty());
        }

        #[scenario]
        async fn a_recovered_copy_of_an_object_is_downloaded_as_any_object_is() {
            let setup = Setup::new();
            let bytes = plain(20_000, 13);
            setup.put("docs/a.txt", 2, &bytes).await;
            // The server of the scenario keeps the copy at `.xs3-recovered/7/objects/docs/a.txt`,
            // which the channel says by moving each request there to `docs/a.txt`.
            let (call, _) = setup.call_through(Mode::Recovered);
            let copy = ".xs3-recovered/7/objects/docs/a.txt";

            let given = call.cp(request(&object(copy), OUT)).await;

            assert_eq!(given.end.unwrap(), response(copy, "1", bytes.len(), false));
            assert_eq!(setup.files().get(OUT), Some(bytes));
        }

        #[scenario]
        async fn a_bucket_of_custody_platform_and_an_unknown_one_are_refused_before_the_channel() {
            let setup = Setup::new();
            let (call, sent) = setup.call();

            let platform = call
                .cp(request("xs3://docs.acme/a", OUT))
                .await
                .end
                .unwrap_err();
            assert_eq!(platform.code, "bucket_custody_platform");
            let unknown = call
                .cp(request("xs3://nothing.acme/a", OUT))
                .await
                .end
                .unwrap_err();
            assert_eq!(unknown.code, "bucket_not_found");

            assert_eq!(sent.get(), 0);
            assert!(setup.calls.borrow().is_empty());
        }

        #[scenario]
        async fn a_host_without_files_refuses_with_port_unavailable_before_anything_is_asked() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(1_000, 14)).await;
            let mut simple = setup.simple();
            simple.files = Rc::new(UnavailableFiles::new("browser"));
            let (channel, sent) = Channel::new(&setup.server, Mode::Pass);
            let call = cp_on(simple, channel);
            let chain = setup.chain_calls();

            let error = call.cp(request(&object("a"), OUT)).await.end.unwrap_err();
            assert_eq!(error.code, "port_unavailable");
            let planned = call.plan(request(&object("a"), OUT)).await.unwrap_err();
            assert_eq!(planned.code, "port_unavailable");

            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
        }

        // The shipped binary.

        #[scenario]
        async fn the_shipped_channel_gives_tunnel_not_available_and_nothing_is_written() {
            let world = ExampleWorld::new();
            let flow = super::super::flow_on(&world);
            let mut items = Vec::new();

            let error = flow
                .call_stream(
                    super::super::call(
                        "s3.stream.cp",
                        request(&object("a"), OUT),
                        Some(ExampleWorld::KEY),
                    ),
                    &mut |item| items.push(item),
                )
                .await
                .unwrap_err();

            assert_eq!(error.code, TUNNEL_NOT_AVAILABLE.code);
            assert_eq!(error.error_type, ErrorKind::Unavailable);
            assert!(items.is_empty());
            assert_eq!(world.files.stored(), Vec::new(), "no part, no state");
            assert!(world.network.calls().iter().all(|call| !call.changing));
        }

        // The keys.

        #[scenario]
        async fn a_key_the_call_does_not_hold_reopens_the_keys_once_and_then_is_xs3_key_missing() {
            let setup = Setup::new();
            // The object is of an epoch the chain does not have yet: its key is nobody's here.
            assert!(setup.server.rotate(3).is_ok());
            setup.put("a", 3, &plain(1_000, 15)).await;
            let openings = Rc::new(Cell::new(0));
            let mut simple = setup.simple();
            simple.signer = Rc::new(CountingSigner {
                inner: setup.world.signer.clone(),
                openings: openings.clone(),
            });
            let (channel, _) = Channel::new(&setup.server, Mode::Pass);
            let call = cp_on(simple, channel);

            let given = call.cp(request(&object("a"), OUT)).await;

            let error = given.end.unwrap_err();
            assert_eq!(error.code, "xs3_key_missing", "{}", error.message);
            assert!(error.message.contains('3'), "{}", error.message);
            assert_eq!(openings.get(), 2, "opened, then once more");
            assert_eq!(setup.server.state().requests(Action::HeadObject), 2);
            assert_eq!(setup.files().stored(), Vec::new());
        }

        // The failures of the server.

        #[scenario]
        async fn not_leader_chain_stale_and_replica_not_serving_are_named_and_not_tried_again() {
            let plain_code = |code: ServerCode| Refusal::Plain(PlainCode::new(code).unwrap());
            for (refusal, code) in [
                (Refusal::NotLeader { term: 9 }, XS3_NOT_LEADER.code),
                (
                    Refusal::ChainStale {
                        retry_after_secs: 4,
                    },
                    XS3_UNAVAILABLE.code,
                ),
                (
                    plain_code(ServerCode::ReplicaNotServing),
                    XS3_UNAVAILABLE.code,
                ),
            ] {
                let setup = Setup::new();
                setup.put("a", 2, &plain(1_000, 16)).await;
                setup.server.faults().refuse(
                    Action::HeadObject,
                    1,
                    ServerError {
                        refusal,
                        message: "said".to_owned(),
                    },
                );
                let (call, _) = setup.call();

                let given = call.cp(request(&object("a"), OUT)).await;

                assert_eq!(given.end.unwrap_err().code, code);
                assert_eq!(setup.server.state().requests(Action::HeadObject), 1);
                assert_eq!(setup.files().stored(), Vec::new());
            }
        }

        #[scenario]
        async fn a_key_or_a_version_that_is_not_there_is_xs3_not_found() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(1_000, 17)).await;
            let (call, _) = setup.call();

            let missing = call.cp(request(&object("missing"), OUT)).await;
            assert_eq!(missing.end.unwrap_err().code, XS3_NOT_FOUND.code);

            let versions = call.cp(request(&format!("{VAULT}/a?v=9"), OUT)).await;
            assert_eq!(versions.end.unwrap_err().code, XS3_NOT_FOUND.code);
            assert_eq!(setup.files().stored(), Vec::new());
        }

        // A link planted at the target, or where its part or its state go, never redirects what
        // the download writes (the files port replaces a link and refuses one as a part).

        const GOAL: &str = "goal.txt";

        #[scenario]
        async fn a_target_that_is_a_link_is_replaced_by_a_file_and_its_goal_keeps_its_bytes() {
            let setup = Setup::new();
            let bytes = plain(5_000, 20);
            setup.put("a", 2, &bytes).await;
            setup.files().put(GOAL, b"the goal".to_vec());
            setup.files().make_link(OUT, GOAL);
            let (call, _) = setup.call();

            let given = call.cp(request(&object("a"), OUT)).await;

            given.end.unwrap();
            assert_eq!(
                setup.files().get(OUT),
                Some(bytes),
                "a file, no link, holds it"
            );
            assert_eq!(setup.files().get(GOAL), Some(b"the goal".to_vec()));
            assert_eq!(
                setup.files().stat(OUT).await.unwrap().kind,
                x_ports::files::FileKind::File
            );
        }

        #[scenario]
        async fn a_part_that_is_a_link_is_file_not_regular_and_its_goal_is_not_written() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(5_000, 21)).await;
            setup.files().put(GOAL, b"the goal".to_vec());
            setup.files().make_link(PART, GOAL);
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();

            let given = call.cp(request(&object("a"), OUT)).await;

            assert_eq!(given.end.unwrap_err().code, "file_not_regular");
            assert_eq!(setup.files().get(GOAL), Some(b"the goal".to_vec()));
            assert_eq!(setup.files().get(OUT), None);
            assert_eq!(sent.get(), 0);
            assert_eq!(setup.chain_calls(), chain);
            assert!(setup.calls.borrow().is_empty());
        }

        #[scenario]
        async fn a_state_that_is_a_link_is_replaced_by_the_state_and_its_goal_is_not_written() {
            let setup = Setup::new();
            let bytes = plain(2 * MIB + MIB / 2, 22);
            setup.put("big.bin", 2, &bytes).await;
            setup.files().put(GOAL, b"the goal".to_vec());
            setup.files().make_link(STATE, GOAL);
            let (call, _) = setup.call();

            // Cancelled after the first MiB, so that the state is still there.
            let given = call.run(request(&object("big.bin"), OUT), Some(1)).await;

            assert_eq!(given.end.unwrap_err().code, "cancelled");
            assert_eq!(setup.files().get(GOAL), Some(b"the goal".to_vec()));
            let state: Value = serde_json::from_slice(&setup.files().get(STATE).unwrap()).unwrap();
            assert_eq!(state["format"], json!("x/s3-download/v1"));
            assert_eq!(
                setup.files().stat(STATE).await.unwrap().kind,
                x_ports::files::FileKind::File
            );
        }

        #[scenario]
        async fn no_overwrite_refuses_a_target_that_is_a_link_and_writes_nothing() {
            let setup = Setup::new();
            setup.put("a", 2, &plain(5_000, 23)).await;
            setup.files().put(GOAL, b"the goal".to_vec());
            setup.files().make_link(OUT, GOAL);
            let (call, sent) = setup.call();
            let mut refused = request(&object("a"), OUT);
            refused["no_overwrite"] = json!(true);

            let given = call.cp(refused).await;

            assert_eq!(given.end.unwrap_err().code, "target_exists");
            assert_eq!(sent.get(), 0);
            assert!(setup.calls.borrow().is_empty());
            assert_eq!(setup.files().get(GOAL), Some(b"the goal".to_vec()));
            assert_eq!(
                setup.files().stat(OUT).await.unwrap().kind,
                x_ports::files::FileKind::Other,
                "the link is still there"
            );
        }

        // The plan.

        #[scenario]
        async fn the_plan_says_what_the_download_will_do_and_asks_neither_the_chain_nor_the_channel()
         {
            let setup = Setup::new();
            setup.put("a/b.txt", 2, &plain(1_000, 18)).await;
            let (call, sent) = setup.call();
            let chain = setup.chain_calls();

            let fresh = call.plan(request(&object("a/b.txt"), OUT)).await.unwrap();
            assert_eq!(fresh["plan"]["consent"], json!("not_required"));
            assert!(
                fresh["plan"]["steps"].as_array().unwrap().len() >= 2,
                "{fresh}"
            );
            assert_eq!(fresh["bucket"], json!("vault.acme"));
            assert_eq!(fresh["key"], json!("a/b.txt"));
            assert_eq!(fresh["version"], json!(null));
            assert_eq!(fresh["target"], json!(OUT));
            assert_eq!(fresh["replaces"], json!(false));
            assert_eq!(fresh["resume_from"], json!(null));
            assert_eq!(fresh["cuts"], json!(null));

            let versioned = call
                .plan(request(&format!("{VAULT}/a/b.txt?v=3"), OUT))
                .await
                .unwrap();
            assert_eq!(versioned["version"], json!("3"));

            setup.files().put(OUT, b"mine".to_vec());
            let replacing = call.plan(request(&object("a/b.txt"), OUT)).await.unwrap();
            assert_eq!(replacing["replaces"], json!(true));
            let mut refused = request(&object("a/b.txt"), OUT);
            refused["no_overwrite"] = json!(true);
            assert_eq!(call.plan(refused).await.unwrap_err().code, "target_exists");

            setup.files().put(PART, vec![9; 5_000]);
            let cutting = call.plan(request(&object("a/b.txt"), OUT)).await.unwrap();
            assert_eq!(cutting["resume_from"], json!(null));
            assert_eq!(cutting["cuts"], json!("5000"));

            assert_eq!(sent.get(), 0, "the channel was not asked");
            assert_eq!(setup.chain_calls(), chain, "the chain was not asked");
            assert!(setup.calls.borrow().is_empty(), "nothing was changed");
        }

        #[scenario]
        async fn the_plan_of_a_download_with_a_part_and_its_state_says_where_it_resumes() {
            let setup = Setup::new();
            cancelled_after_the_first_mib(&setup).await;
            let (call, sent) = setup.call();
            let before = sent.get();

            let planned = call.plan(request(&object("big.bin"), OUT)).await.unwrap();

            assert_eq!(planned["resume_from"], json!(MIB.to_string()));
            assert_eq!(planned["cuts"], json!(null));
            assert_eq!(sent.get(), before);

            // The state of another key: the plan says the part is cut, as the stream does.
            let state = state_text("vault.acme", "other", "1", &"0".repeat(128));
            setup.files().put(STATE, state.into_bytes());
            let planned = call.plan(request(&object("big.bin"), OUT)).await.unwrap();
            assert_eq!(planned["resume_from"], json!(null));
            assert_eq!(planned["cuts"], json!(MIB.to_string()));
        }
    }
}

// A repeat of `mb` that has both top-ups and the close of a paused deployment runs the top-ups
// first and the closes right after them (`pipeline.rs`: `top_up` before `close_paused`), and what
// the new deployments and the reserves take is counted less the refund of the closes. These pin
// that order: a swap of the two steps, which `mb`'s review calls the mutant M4, fails each of them.

/// The world of a repeat with a paused place that is the primary (the first deployment) and a
/// backup that a longer `--prepay` tops up; the least deposit is 500 000 `uact`, so both
/// escrows are below a period of 90 days.
async fn world_of_top_ups_and_a_paused_close() -> ExampleWorld {
    let world = ExampleWorld::without_buckets();
    world.market.set_min_deposit(500_000);
    make(&world, json!({}), "alice").await.unwrap();
    let held = world.market.deployments()[0].clone();
    provider_closes_the_lease_of(&world, held.dseq);
    hosting_with_funds_to_spare(&world);

    world
}

/// What each transaction of an answer did, in order, as its message says: `top_up`, `close`,
/// `deploy`, `lease`, `declare` and `update`.
fn kinds_with_top_ups(world: &ExampleWorld, made: &Value) -> Vec<&'static str> {
    use prost::Name;

    let kinds: [(&str, String); 6] = [
        (
            "top_up",
            aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit::type_url(),
        ),
        (
            "close",
            aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment::type_url(),
        ),
        (
            "deploy",
            aura_chain_sdk::aura::deployment::v1beta4::MsgCreateDeployment::type_url(),
        ),
        (
            "lease",
            aura_chain_sdk::aura::market::v1beta5::MsgCreateLease::type_url(),
        ),
        (
            "declare",
            aura_chain_sdk::aura::xs3::v1::MsgDeclareReplica::type_url(),
        ),
        (
            "update",
            aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket::type_url(),
        ),
    ];

    made["replica_transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|transaction| transaction["height"].as_u64())
        .map(|height| {
            let bytes = world.node.included_tx_bytes(height);
            let carries = |url: &String| {
                bytes
                    .windows(url.len())
                    .any(|window| window == url.as_bytes())
            };

            kinds
                .iter()
                .find(|(_, url)| carries(url))
                .map(|(kind, _)| *kind)
                .unwrap_or("unknown")
        })
        .collect()
}

/// The gas the plan shows for each transaction of `what`, in order.
fn bounds_of(planned: &Value, what: &str) -> Vec<u64> {
    planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|each| each["what"] == json!(what))
        .map(gas_of)
        .collect()
}

#[scenario]
async fn a_repeat_sends_the_top_ups_before_the_close_of_a_paused_deployment_and_counts_its_refund_after_them()
 {
    let world = world_of_top_ups_and_a_paused_close().await;
    let own_refund = escrow_of_place(&world, 0);
    let longer = json!({"prepay": "90d"});
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();

    // The plan lists the top-ups before the close, and counts the refund once.
    let kinds: Vec<&str> = planned["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["what"].as_str().unwrap())
        .collect();
    let first_close = kinds.iter().position(|what| *what == "close_deployment");
    let last_top_up = kinds.iter().rposition(|what| *what == "deposit_escrows");
    assert!(
        matches!((last_top_up, first_close), (Some(top_up), Some(close)) if top_up < close),
        "the top-ups come before the close: {kinds:?}"
    );
    let top_ups: u128 = planned["top_ups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| amount_of(&each["top_up"]))
        .sum();
    assert!(top_ups > 0, "{planned}");
    let needed = |planned: &Value| -> u128 {
        planned["funding"]["act_needed"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    };
    // The new deployment's deposit and the ceiling of its reserve, less what the close gives
    // back, and the top-ups: the refund is counted once.
    let deployment = &planned["primary"]["deployment"];
    assert_eq!(
        needed(&planned),
        amount_of(&deployment["deposit"]) + amount_of(&deployment["reserve_ceiling"]) + top_ups
            - own_refund,
        "{planned}"
    );

    // An account that holds exactly that needs no swap, and the transactions are, as the node
    // took them in its blocks, the top-ups, then the close, then the rest.
    let hosting = account_of_hosting();
    world.node.set_account(
        &hosting,
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 100_000_000),
                ("uact".to_owned(), needed(&planned)),
            ],
        ),
    );
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();
    assert_eq!(planned["funding"]["swap"], json!(null), "{planned}");
    let known: Vec<u64> = world
        .market
        .deployments()
        .iter()
        .map(|held| held.dseq)
        .collect();
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);

    let made = make(&world, request, "alice").await.unwrap();

    assert_eq!(made["failure"], json!(null), "{made}");
    assert_eq!(made["swap"], json!(null), "{made}");
    let kinds = kinds_with_top_ups(&world, &made);
    let top_up_count = kinds.iter().take_while(|kind| **kind == "top_up").count();
    assert!(top_up_count >= 1, "{kinds:?}");
    assert_eq!(
        kinds[top_up_count..],
        ["close", "deploy", "lease", "declare", "update"],
        "the close comes right after the top-ups: {kinds:?}"
    );
    let heights: Vec<u64> = made["replica_transactions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|transaction| transaction["height"].as_u64().unwrap())
        .collect();
    assert!(
        heights.windows(2).all(|pair| pair[0] < pair[1]),
        "each in a block of its own, in the order they were sent: {heights:?}"
    );
    // The account paid the top-ups, the escrow of the new deployment and its reserve, and got the
    // refund of the close: the refund is counted once, after the top-ups and before the deployment.
    let made_after = world
        .market
        .deployments()
        .into_iter()
        .find(|held| !known.contains(&held.dseq))
        .expect("the command made a deployment");
    let reserve =
        lease_price_of(&world, made_after.dseq) * u128::from(default_params().grace_reserve_blocks);
    assert_eq!(
        akt_or_act_of(&world, &hosting, "uact"),
        needed(&planned) + own_refund - top_ups - made_after.escrow() - reserve,
        "{made}"
    );
}

#[scenario]
async fn a_top_up_over_its_bound_stops_the_repeat_before_the_close_of_the_paused_deployment() {
    let world = world_of_top_ups_and_a_paused_close().await;
    let longer = json!({"prepay": "90d"});
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();
    let top_ups = bounds_of(&planned, "deposit_escrows");
    world.node.script_simulated_gas(vec![top_ups[0] + 1]);
    let before = broadcast(&world);
    let open = world.market.deployments().len();
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);

    let made = make(&world, request, "alice").await.unwrap();

    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("deposit"),
        "{made}"
    );
    assert_eq!(made["topped_up"], json!([]), "{made}");
    assert_eq!(broadcast(&world), before, "no close was sent before it");
    assert_eq!(made["replica_transactions"], json!([]), "{made}");
    assert_eq!(world.market.deployments().len(), open);
    assert!(
        world.market.deployments()[0].open,
        "the paused deployment is not closed yet"
    );
}

#[scenario]
async fn a_close_over_its_bound_stops_the_repeat_after_the_top_ups_and_before_the_new_deployment() {
    let world = world_of_top_ups_and_a_paused_close().await;
    let longer = json!({"prepay": "90d"});
    let planned = plan(&world, longer.clone(), "alice").await.unwrap();
    let top_ups = bounds_of(&planned, "deposit_escrows");
    let close = bounds_of(&planned, "close_deployment")[0];
    let mut script = top_ups.clone();
    script.push(close + 1);
    world.node.script_simulated_gas(script);
    let before = broadcast(&world);
    let open = world.market.deployments().len();
    let mut request = longer;
    request["plan_digest"] = digest_of(&planned);

    let made = make(&world, request, "alice").await.unwrap();

    assert_eq!(
        made["failure"]["code"],
        json!("replicas_gas_over_expected"),
        "{made}"
    );
    assert!(
        made["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("closing the paused deployment of a place"),
        "{made}"
    );
    assert_eq!(
        made["topped_up"].as_array().unwrap().len(),
        planned["top_ups"].as_array().unwrap().len(),
        "every top-up landed before the close was tried: {made}"
    );
    assert_eq!(
        broadcast(&world) - before,
        top_ups.len(),
        "only the top-ups were sent"
    );
    assert_eq!(
        kinds_with_top_ups(&world, &made),
        vec!["top_up"; top_ups.len()]
    );
    assert_eq!(world.market.deployments().len(), open, "no new deployment");
    assert!(world.market.deployments()[0].open);
}
