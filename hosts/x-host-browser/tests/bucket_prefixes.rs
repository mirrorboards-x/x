//! The prefixes of a bucket's configuration are decided by the vectors of `xs3-format`,
//! `names-v4.json`, its section `bucket_prefixes` (FORMAT.md section 30), read here by their path in the xs3 checkout
//! (the closure of x pins it, decision R-22). The test lies in a host for the reason
//! `reference_vectors` does: a router has the tests `contract` and `scenarios` only (R-4).
//! Natively and as WASM: `bin/test-scenarios.sh hosts/x-host-browser bucket_prefixes`.
//!
//! - every case whose prefixes are text is run through the check of the router `s3` before
//!   signing, in the field the case names, and is accepted or refused as `settings_invalid` with
//!   the field named in the message; a case with a prefix whose bytes are no UTF-8 cannot reach
//!   the check and is only checked against the file's verdict, `invalid`;
//! - a repeated prefix is refused in every field, byte for byte, with no normalisation, and an
//!   overlap of two different prefixes is no refusal (lead, 2026-12-15).

use serde_json::Value;
use x_router_s3::settings::{Invalid, Settings};
use x_scenario::scenario;

/// `vectors/names-v4.json` of `xs3-format`.
const VECTORS: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-xs3/xs3/framework/xs3-format/vectors/names-v4.json"
));

/// The file as loose JSON: the tests read only the parts they assert.
fn vectors() -> Value {
    serde_json::from_str(VECTORS).expect("the vectors are JSON")
}

/// The section of the file for the prefixes of a bucket; the file's other section is no concern
/// of this test.
fn section(vectors: &Value) -> &Value {
    &vectors["bucket_prefixes"]
}

/// The settings with only one field set, as a case says, and every other field empty.
fn settings_of(field: &str, prefixes: &[String], days: &[u32]) -> Settings {
    let mut settings = Settings {
        noncurrent_versions: 0,
        noncurrent_days: 0,
        min_copies: 1,
        append_only_prefixes: vec![],
        expiry: vec![],
        notification_prefixes: vec![],
    };
    match field {
        "append_only_prefixes" => settings.append_only_prefixes = prefixes.to_vec(),
        "expiry" => {
            settings.expiry = prefixes.iter().cloned().zip(days.iter().copied()).collect();
        }
        "notification_prefixes" => settings.notification_prefixes = prefixes.to_vec(),
        other => panic!("the vectors name the field {other}"),
    }

    settings
}

fn refusal_of(field: &str, prefixes: &[String], days: &[u32]) -> Option<String> {
    match settings_of(field, prefixes, days).validate() {
        Ok(()) => None,
        Err(Invalid::Settings(reason)) => Some(reason),
        Err(other) => panic!("{field} {prefixes:?}: refused as {other:?}, not as settings"),
    }
}

/// The prefixes of a case as text, or `None` when a prefix is given as hex (`prefixes_hex`) whose
/// bytes are no UTF-8: the settings hold `String`s, so such a list cannot reach the check, and
/// the vectors must call it invalid (FORMAT.md section 30).
fn strings(case: &Value) -> Option<Vec<String>> {
    if let Some(hex_list) = case.get("prefixes_hex") {
        assert!(case.get("prefixes").is_none(), "one of the two: {case}");
        return hex_list
            .as_array()
            .unwrap_or_else(|| panic!("prefixes_hex of {case}"))
            .iter()
            .map(|prefix| {
                let bytes = hex::decode(prefix.as_str().expect("a prefix is hex text"))
                    .unwrap_or_else(|_| panic!("lower-case hex in {case}"));
                String::from_utf8(bytes).ok()
            })
            .collect();
    }

    Some(
        case["prefixes"]
            .as_array()
            .unwrap_or_else(|| panic!("prefixes of {case}"))
            .iter()
            .map(|prefix| prefix.as_str().expect("a prefix is text").to_owned())
            .collect(),
    )
}

/// The `days` of a case, one for each prefix of an `expiry` case; the other fields have none.
fn days_of(case: &Value) -> Vec<u32> {
    let days: Vec<u32> = case["days"]
        .as_array()
        .map(|days| {
            days.iter()
                .map(|day| u32::try_from(day.as_u64().expect("days are numbers")).expect("days"))
                .collect()
        })
        .unwrap_or_default();
    if case["field"] == "expiry" {
        let count = case
            .get("prefixes")
            .or_else(|| case.get("prefixes_hex"))
            .and_then(Value::as_array)
            .map(Vec::len);
        assert_eq!(Some(days.len()), count, "a day for each rule: {case}");
    }

    days
}

/// A day for each prefix, for the cases that do not come from the file.
fn ones(prefixes: &[String]) -> Vec<u32> {
    vec![1; prefixes.len()]
}

#[scenario]
async fn the_vectors_are_the_ones_this_check_was_written_against() {
    let vectors = vectors();

    assert_eq!(vectors["format"], "xs3-format names v4");
    assert_eq!(
        section(&vectors)["cases"].as_array().map(Vec::len),
        Some(244)
    );
}

#[scenario]
async fn every_case_of_the_vectors_is_accepted_or_refused_as_the_file_says() {
    let vectors = vectors();
    let cases = section(&vectors)["cases"]
        .as_array()
        .expect("the vectors have cases");

    for case in cases {
        let field = case["field"].as_str().expect("a case has a field");
        let verdict = case["verdict"].as_str().expect("a case has a verdict");
        let days = days_of(case);
        let Some(prefixes) = strings(case) else {
            assert_eq!(verdict, "invalid", "bytes that are no UTF-8: {case}");
            continue;
        };
        let refusal = refusal_of(field, &prefixes, &days);
        match verdict {
            "ok" => assert_eq!(refusal, None, "{case}"),
            "invalid" => {
                let reason = refusal.unwrap_or_else(|| panic!("accepted: {case}"));
                assert!(
                    reason.contains(field),
                    "the reason names the field {field}: {reason} for {case}"
                );
            }
            other => panic!("the verdict {other} of {case}"),
        }
    }
}

#[scenario]
async fn a_repeated_prefix_is_refused_in_every_field_and_an_overlap_is_not() {
    for field in ["append_only_prefixes", "expiry", "notification_prefixes"] {
        let twice = ["a/".to_owned(), "b/".to_owned(), "a/".to_owned()];
        let reason = refusal_of(field, &twice, &ones(&twice))
            .unwrap_or_else(|| panic!("{field}: accepted twice"));
        assert!(reason.contains(field), "{reason}");
        assert!(
            reason.contains("a/"),
            "the reason names the prefix: {reason}"
        );
        assert!(
            reason.contains("is repeated"),
            "the reason names the rule broken: {reason}"
        );

        // Identical bytes only: a decomposed and a composed form are two prefixes.
        let forms = ["\u{e9}/".to_owned(), "e\u{301}/".to_owned()];
        assert_eq!(
            refusal_of(field, &forms, &ones(&forms)),
            None,
            "{field}: no normalisation"
        );

        // Overlapping prefixes are allowed.
        let overlap = ["a/".to_owned(), "a/b/".to_owned()];
        assert_eq!(
            refusal_of(field, &overlap, &ones(&overlap)),
            None,
            "{field}: overlap"
        );
    }
}

#[scenario]
async fn the_reason_of_a_refusal_names_the_field_the_rule_and_its_bound() {
    let many: Vec<String> = (0..17).map(|index| format!("p{index}/")).collect();
    let long = format!("{}/", "n".repeat(1013));
    let at_most = format!("{}/", "n".repeat(1012));
    for (field, list, expected) in [
        (
            "append_only_prefixes",
            many.clone(),
            "17 prefixes, at most 16",
        ),
        ("expiry", many.clone(), "17 prefixes, at most 16"),
        ("notification_prefixes", many, "17 prefixes, at most 16"),
        (
            "notification_prefixes",
            vec![long.clone()],
            "must have 1 to 1013 bytes, end with /, have no . or .. segment and have no control character",
        ),
        (
            "append_only_prefixes",
            vec!["a/../".to_owned()],
            "must have 1 to 1024 bytes, end with /, have no . or .. segment and have no control character",
        ),
        (
            "notification_prefixes",
            vec!["a\u{0}b/".to_owned()],
            "must have 1 to 1013 bytes, end with /, have no . or .. segment and have no control character",
        ),
        (
            "expiry",
            vec!["a\u{7f}/".to_owned()],
            "must have 1 to 1024 bytes, end with /, have no . or .. segment and have no control character",
        ),
        (
            "expiry",
            vec!["docs".to_owned()],
            "must have 1 to 1024 bytes, end with /, have no . or .. segment and have no control character",
        ),
    ] {
        let reason = refusal_of(field, &list, &ones(&list))
            .unwrap_or_else(|| panic!("{field}: accepted {expected}"));
        assert!(reason.starts_with(&format!("{field}: ")), "{reason}");
        assert!(reason.contains(expected), "{field}: {reason}");
    }
    let last = vec![at_most];
    assert_eq!(
        refusal_of("notification_prefixes", &last, &ones(&last)),
        None
    );
}
