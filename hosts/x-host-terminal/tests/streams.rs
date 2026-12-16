//! The streams through the terminal (decision X-33, test T-26), on the test router
//! `x-fixture-router` mounted beside the terminal's routers and the world of the examples.
//!
//! Standard output gets one line for each item as it comes, then the answer or the error as the
//! last thing: the one exception to X-15's "exactly one thing". `-o json` writes one compact
//! object on each line, an error as `{"error": {…}}`; every other format writes an item as one
//! line of its fields, and `-o name` and `-o csv` apply to the answer only.

mod common;

use std::rc::Rc;

use serde_json::{Value, json};
use x_core::{Cancellation, ErrorCode, ErrorKind};
use x_host_terminal::show::ExitStatus;
use x_host_terminal::terminal::Person;
use x_ports_substitute::ExampleWorld;

use common::{
    ScriptedPerson, host_configured_by, host_with_streams, run_cancelled_after_lines, run_host,
    with_the_test_router,
};

fn run_streams(world: &ExampleWorld, arguments: &[&str]) -> common::Run {
    run_host(
        &host_with_streams(world),
        arguments,
        None,
        Cancellation::new(),
    )
}

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

#[test]
fn each_item_is_a_line_and_the_answer_is_the_last_one() {
    let printed = run_streams(&ExampleWorld::new(), &["fixture", "count", "3"]);

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert_eq!(
        lines(&printed.standard_output),
        ["number: 1", "number: 2", "number: 3", "count: 3"]
    );
    assert_eq!(printed.standard_error, "");
}

#[test]
fn in_json_each_line_is_one_compact_object() {
    let printed = run_streams(
        &ExampleWorld::new(),
        &["fixture", "count", "3", "-o", "json"],
    );

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert_eq!(
        lines(&printed.standard_output),
        [
            "{\"number\":1}",
            "{\"number\":2}",
            "{\"number\":3}",
            "{\"count\":3}"
        ]
    );
}

#[test]
fn an_error_after_items_is_the_last_line_and_the_items_stay() {
    let printed = run_streams(
        &ExampleWorld::new(),
        &["fixture", "count", "5", "--fail-at", "3", "-o", "json"],
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    let output = lines(&printed.standard_output);
    assert_eq!(&output[..2], ["{\"number\":1}", "{\"number\":2}"]);
    assert_eq!(output.len(), 3);
    let error: Value = serde_json::from_str(output[2]).unwrap();
    assert_eq!(error["error"]["code"], "count_stopped");
    assert_eq!(error["error"]["error_type"], "conflict");
}

#[test]
fn in_text_an_error_after_items_follows_them() {
    let printed = run_streams(
        &ExampleWorld::new(),
        &["fixture", "count", "5", "--fail-at", "2"],
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert!(
        printed
            .standard_output
            .starts_with("number: 1\nerror: the count stopped at 2\ncode: count_stopped\n"),
        "{printed:?}"
    );
}

#[test]
fn a_stream_refused_before_its_first_item_prints_only_the_error() {
    let printed = run_streams(
        &ExampleWorld::new(),
        &["fixture", "count", "5000", "-o", "json"],
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    let output = lines(&printed.standard_output);
    assert_eq!(output.len(), 1, "{printed:?}");
    assert!(output[0].contains("count_too_long"), "{printed:?}");
}

#[test]
fn name_and_csv_are_not_formats_of_a_stream_whose_answer_has_no_main_list() {
    for format in ["name", "csv"] {
        let printed = run_streams(
            &ExampleWorld::new(),
            &["fixture", "count", "3", "-o", format],
        );

        assert_eq!(printed.status, ExitStatus::Usage, "{format}: {printed:?}");
        assert_eq!(printed.standard_output, "");
    }
}

#[test]
fn name_and_csv_apply_to_the_answer_only_and_no_item_is_printed() {
    let names = run_streams(
        &ExampleWorld::new(),
        &["fixture", "labels", "3", "-o", "name"],
    );
    let csv = run_streams(
        &ExampleWorld::new(),
        &["fixture", "labels", "3", "-o", "csv"],
    );
    let text = run_streams(&ExampleWorld::new(), &["fixture", "labels", "3"]);

    assert_eq!(names.status, ExitStatus::Response, "{names:?}");
    assert_eq!(names.standard_output, "n1\nn2\nn3\n");
    assert_eq!(csv.status, ExitStatus::Response, "{csv:?}");
    assert_eq!(csv.standard_output, "number,name\n1,n1\n2,n2\n3,n3\n");
    // The text shows both: the items, one line each, then the answer.
    assert!(
        text.standard_output
            .starts_with("number: 1\nnumber: 2\nnumber: 3\n"),
        "{text:?}"
    );
}

#[test]
fn an_error_in_name_or_csv_is_still_the_last_thing_written() {
    let printed = run_streams(
        &ExampleWorld::new(),
        &["fixture", "labels", "500", "-o", "name"],
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert!(
        printed.standard_output.contains("labels_too_long"),
        "{printed:?}"
    );
}

#[test]
fn ctrl_c_in_the_middle_of_a_stream_ends_it_with_cancelled_and_keeps_the_lines() {
    let (status, written) = run_cancelled_after_lines(
        &host_with_streams(&ExampleWorld::new()),
        &["fixture", "tail", "5", "-o", "json"],
        3,
    );

    assert_eq!(status, ExitStatus::Error);
    let output = lines(&written);
    assert_eq!(
        &output[..3],
        ["{\"number\":5}", "{\"number\":6}", "{\"number\":7}"]
    );
    assert_eq!(output.len(), 4, "{written}");
    assert!(output[3].contains("\"cancelled\""), "{written}");
}

#[test]
fn a_stream_that_changes_asks_for_consent_and_writes_after_a_yes() {
    let world = ExampleWorld::new();
    let person = ScriptedPerson::answering(&["y"]);

    let printed = common::run_host(
        &host_with_streams(&world),
        &["fixture", "record", "notes.txt", "--count", "2"],
        Some(person.clone() as Rc<dyn Person>),
        Cancellation::new(),
    );

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert_eq!(
        lines(&printed.standard_output),
        ["number: 1", "number: 2", "written: 2"]
    );
    assert!(
        printed
            .standard_error
            .contains("2. write `notes.txt` with 1")
    );
    assert_eq!(person.questions.borrow().as_slice(), ["Go ahead? [y/N] "]);
    assert_eq!(world.files.get("notes.txt"), Some(b"2\n".to_vec()));
}

#[test]
fn a_stream_that_changes_writes_nothing_after_a_no_or_with_no_person() {
    let world = ExampleWorld::new();
    let no = ScriptedPerson::answering(&["n"]);

    let refused = run_host(
        &host_with_streams(&world),
        &[
            "fixture",
            "record",
            "notes.txt",
            "--count",
            "2",
            "-o",
            "json",
        ],
        Some(no as Rc<dyn Person>),
        Cancellation::new(),
    );
    let nobody = run_streams(
        &world,
        &[
            "fixture",
            "record",
            "notes.txt",
            "--count",
            "2",
            "-o",
            "json",
        ],
    );

    assert_eq!(refused.status, ExitStatus::Error);
    assert!(refused.standard_output.contains("consent_refused"));
    assert_eq!(nobody.status, ExitStatus::Error);
    assert!(nobody.standard_output.contains("consent_required"));
    assert_eq!(world.files.get("notes.txt"), None);
}

#[test]
fn the_preview_of_a_stream_that_changes_shows_its_plan_and_writes_nothing() {
    let world = ExampleWorld::new();

    let printed = run_streams(
        &world,
        &[
            "fixture",
            "record",
            "notes.txt",
            "--count",
            "2",
            "--preview",
            "-o",
            "json",
        ],
    );

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    let plan: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(
        plan["plan"]["steps"],
        json!([
            "`notes.txt` does not exist yet",
            "write `notes.txt` with 1",
            "write `notes.txt` with 2"
        ])
    );
    assert_eq!(world.files.get("notes.txt"), None);
}

#[test]
fn the_plan_query_of_a_stream_is_no_command_of_its_own() {
    let printed = run_streams(&ExampleWorld::new(), &["fixture", "record", "--help"]);

    assert!(printed.standard_output.contains("--preview"), "{printed:?}");
    assert!(printed.standard_output.contains("--yes"), "{printed:?}");
}

/// A refusal of the host's configuration, as the terminal's program gives for two sources of one
/// delegated key.
const REFUSED: ErrorCode = ErrorCode {
    code: "delegated_key_source_ambiguous",
    kind: ErrorKind::BadRequest,
    description: "Two sources of one delegated key.",
};

#[test]
fn a_refusal_of_the_configuration_ends_a_stream_in_one_compact_line_in_json() {
    let world = ExampleWorld::new();
    let host = x_host_terminal::program::TerminalHost {
        routers: with_the_test_router,
        ..host_configured_by(
            &world,
            Box::new(|| {
                Err(x_host_terminal::program::ConfigurationError::Refused(
                    REFUSED.failure("both are set".to_owned()),
                ))
            }),
        )
    };

    let printed = run_host(
        &host,
        &["fixture", "count", "3", "-o", "json"],
        None,
        Cancellation::new(),
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    let output = lines(&printed.standard_output);
    assert_eq!(output.len(), 1, "{printed:?}");
    let error: Value = serde_json::from_str(output[0]).unwrap();
    assert_eq!(error["error"]["code"], "delegated_key_source_ambiguous");
    assert_eq!(printed.standard_error, "");
}
