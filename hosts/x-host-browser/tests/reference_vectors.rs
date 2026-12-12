//! The router `s3` reads and writes the text of a bucket and an object as the vectors of
//! `xs3-format` say, `references-v1.json`: FORMAT.md §29, read here by its path in the xs3
//! checkout (the closure of x pins it, decision R-22). The test lies in a host, not in the router,
//! for the reason `format_vectors` does: a router compiles no `include_str!` (R-11) and has the
//! tests `contract` and `scenarios` only (R-4). Natively and as WASM:
//! `bin/test-scenarios.sh hosts/x-host-browser reference_vectors`.
//!
//! - `bucket_target` of `xs3://` and an address or a ref gives the target the vector says, and
//!   every refusal has the reason of the vector: the reason is in the message, and the code is
//!   the one of x for it;
//! - `object_uri` encodes the key as a person typed it (C36) and writes the URI the vector has,
//!   and `parse_object_uri` reads it back to its fields;
//! - the refusals of a URI come in the order of the format, and each URI of a chain of `repairs`
//!   is refused for the next fault, the last one is read (C35).

use serde_json::Value;
use x_core::Failure;
use x_router_s3::reference::{bucket_target, object_uri, parse_object_uri};
use x_scenario::scenario;

/// `vectors/references-v1.json` of `xs3-format`.
const VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-xs3/xs3/framework/xs3-format/vectors/references-v1.json"
));

/// The file as loose JSON: the tests read only the parts they assert.
fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("the vectors are JSON")
}

fn cases(part: &str) -> Vec<Value> {
    vectors()[part]
        .as_array()
        .unwrap_or_else(|| panic!("the vectors have {part}"))
        .clone()
}

fn text<'a>(case: &'a Value, field: &str) -> &'a str {
    case[field]
        .as_str()
        .unwrap_or_else(|| panic!("{field} of {case}"))
}

/// The code x gives each reason of the format: of a bucket argument, or of the URI of an object,
/// where a scheme that is wrong is a fault of the object's URI.
fn code_of(reason: &str, object: bool) -> &'static str {
    match reason {
        "bad-scheme" if object => "object_uri_invalid",
        "bad-scheme" | "bucket-uri-has-key" => "bucket_uri_invalid",
        "empty-target" | "bad-name" | "bad-organization" => "bucket_address_invalid",
        "address-too-long" => "bucket_address_too_long",
        "bad-ref" => "bucket_ref_invalid",
        _ => "object_uri_invalid",
    }
}

/// Whether `failure` is the refusal for `reason`: its message names it, except the refusal of a
/// long address, which prints the text of XS-5 and has its own code.
fn is_refusal_for(failure: &Failure, reason: &str, object: bool) -> bool {
    let code_is_right = failure.code == code_of(reason, object);
    let says_so = reason == "address-too-long" || failure.message.contains(&format!("({reason})"));

    code_is_right && says_so
}

#[scenario]
async fn a_bucket_uri_of_the_vectors_is_read_and_the_bare_target_is_refused() {
    let bucket_uris = cases("bucket_uri");
    assert!(bucket_uris.len() >= 8);

    for case in &bucket_uris {
        let uri = text(case, "uri");
        let read = bucket_target(uri);

        match case["expect"].as_str() {
            None => {
                let target = read.unwrap_or_else(|failure| panic!("{uri}: {failure:?}"));
                assert_eq!(target.to_string(), text(case, "target"), "{uri}");
            }
            Some(reason) => {
                let failure = read.unwrap_err();
                assert!(
                    is_refusal_for(&failure, reason, false),
                    "{uri}: {failure:?}"
                );
            }
        }
    }

    // The bare target of every positive case is the XS-39 refusal with the hint.
    for case in bucket_uris.iter().filter(|case| case["expect"].is_null()) {
        let bare = text(case, "target");
        let failure = bucket_target(bare).unwrap_err();

        assert_eq!(failure.code, "bucket_uri_invalid", "{bare}");
        assert!(
            failure.message.contains(&format!("`xs3://{bare}`")),
            "{failure:?}"
        );
    }
}

#[scenario]
async fn the_addresses_and_refs_of_the_vectors_are_read_and_refused_by_reason() {
    for case in cases("address_positive") {
        let address = text(&case, "address");
        let target = bucket_target(&format!("xs3://{address}")).unwrap();

        assert_eq!(target.to_string(), address);
    }
    for case in cases("ref_positive") {
        let reference = text(&case, "ref");
        let target = bucket_target(&format!("xs3://{reference}")).unwrap();

        assert_eq!(target.to_string(), reference);
    }
    // An address with no dot is read as a ref by the target (C34): the vectors give those for the
    // address parser alone.
    for case in cases("address_negative")
        .iter()
        .filter(|case| text(case, "address").contains('.'))
    {
        let address = text(case, "address");
        let reason = text(case, "expect");
        let failure = bucket_target(&format!("xs3://{address}")).unwrap_err();

        assert!(
            is_refusal_for(&failure, reason, false),
            "{address}: {failure:?}"
        );
        if reason == "address-too-long" {
            let characters = case["characters"].as_u64().unwrap();
            let room = case["room"].as_u64().unwrap();
            assert!(
                failure
                    .message
                    .contains(&format!("has {characters} characters")),
                "{failure:?}"
            );
            assert!(
                failure
                    .message
                    .contains(&format!("leaves {room} characters")),
                "{failure:?}"
            );
        }
    }
    // A ref with a dot is an address to the target, and the vectors give it for the ref parser.
    for case in cases("ref_negative")
        .iter()
        .filter(|case| !text(case, "ref").contains('.'))
    {
        let reference = text(case, "ref");
        let reason = text(case, "expect");
        let failure = bucket_target(&format!("xs3://{reference}")).unwrap_err();

        assert!(
            is_refusal_for(&failure, reason, false),
            "{reference}: {failure:?}"
        );
    }
}

#[scenario]
async fn the_uri_of_a_version_is_written_from_the_typed_key_and_read_back() {
    let positives = cases("uri_positive");
    assert!(positives.len() >= 40);

    for case in &positives {
        let uri = text(case, "uri");
        // `key_text` of a long key is abbreviated in the file; its bytes are in `key`.
        let key = String::from_utf8(hex::decode(text(case, "key")).unwrap()).unwrap();
        let key_text = key.as_str();
        let version = case["version"].as_u64();

        let read = parse_object_uri(uri).unwrap_or_else(|failure| panic!("{uri}: {failure:?}"));
        assert_eq!(read.key(), key_text, "{uri}");
        assert_eq!(read.version(), version, "{uri}");
        assert_eq!(read.bucket().to_string(), text(case, "target"), "{uri}");

        // The key as a person types it is encoded before it is parsed (C36).
        let bucket = bucket_target(&format!("xs3://{}", text(case, "target"))).unwrap();
        let written = object_uri(bucket, key_text, version).unwrap();
        if case["canonical"] == Value::Bool(true) {
            assert_eq!(written.to_string(), uri);
        }
        assert_eq!(written.to_string(), read.to_string());
    }

    for case in cases("forms") {
        let key_text = text(&case, "key_text");
        let version = case["version"].as_u64();
        for (target, uri) in [("ref", "durable_uri"), ("address", "address_uri")] {
            let bucket = bucket_target(&format!("xs3://{}", text(&case, target))).unwrap();

            assert_eq!(
                object_uri(bucket, key_text, version).unwrap().to_string(),
                text(&case, uri)
            );
        }
    }
}

#[scenario]
async fn a_key_typed_with_a_space_or_a_non_ascii_letter_is_written_in_the_one_form() {
    let bucket = || bucket_target("xs3://docs.acme").unwrap();

    assert_eq!(
        object_uri(bucket(), "a b", Some(1)).unwrap().to_string(),
        "xs3://docs.acme/a%20b?v=1"
    );
    assert_eq!(
        object_uri(bucket(), "zażółć/q?#%.pdf", None)
            .unwrap()
            .to_string(),
        "xs3://docs.acme/za%C5%BC%C3%B3%C5%82%C4%87/q%3F%23%25.pdf"
    );
    assert_eq!(
        object_uri(bucket(), "", None).unwrap_err().code,
        "object_uri_invalid"
    );
}

#[scenario]
async fn a_uri_the_vectors_refuse_is_refused_for_its_first_failing_step() {
    let negatives = cases("uri_negative");
    assert!(negatives.len() >= 60);

    for case in &negatives {
        let uri = text(case, "uri");
        let reason = text(case, "expect");
        let failure = parse_object_uri(uri).unwrap_err();

        assert!(is_refusal_for(&failure, reason, true), "{uri}: {failure:?}");
    }
}

#[scenario]
async fn the_repairs_of_a_uri_with_several_faults_show_each_fault_in_its_order() {
    let ordered = cases("order_negative");
    assert!(ordered.len() >= 10);

    for case in &ordered {
        let uri = text(case, "uri");
        let faults: Vec<&str> = case["faults"]
            .as_array()
            .unwrap()
            .iter()
            .map(|fault| fault.as_str().unwrap())
            .collect();
        let repairs: Vec<&str> = case["repairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|repair| repair.as_str().unwrap())
            .collect();
        assert_eq!(repairs.len(), faults.len(), "{uri}");
        assert_eq!(text(case, "expect"), faults[0], "{uri}");

        // The URI is refused for its first fault, each repair for the next, and the last is read.
        let first = parse_object_uri(uri).unwrap_err();
        assert!(is_refusal_for(&first, faults[0], true), "{uri}: {first:?}");
        for (index, repair) in repairs.iter().enumerate() {
            match faults.get(index + 1) {
                Some(next) => {
                    let failure = parse_object_uri(repair).unwrap_err();
                    assert!(
                        is_refusal_for(&failure, next, true),
                        "{repair}: {failure:?}"
                    );
                }
                None => {
                    parse_object_uri(repair)
                        .unwrap_or_else(|failure| panic!("{repair}: {failure:?}"));
                }
            }
        }
    }
}
