//! The command line of `x` on the world of the examples: exit codes (T-6), the error in
//! `-o json` (T-5), `key_required` (T-7), `network_required` (T-9), consent, the question for a
//! missing field, the program's own commands and the formats of a main list.

mod common;

use serde_json::{Value, json};
use x_host_terminal::show::ExitStatus;
use x_ports_substitute::ExampleWorld;

use common::{ScriptedPerson, run, run_on};

#[test]
fn a_command_written_wrongly_ends_with_2() {
    for arguments in [
        vec![],
        vec!["nothing"],
        vec!["identity", "show"],
        vec![
            "identity",
            "show",
            "acme",
            "--network",
            "localnet",
            "-o",
            "csv",
        ],
        vec!["key", "list", "--network", "localnet"],
        vec!["identity", "create", "beta-team", "--preview", "--yes"],
    ] {
        let printed = run(&arguments);

        assert_eq!(
            printed.status,
            ExitStatus::Usage,
            "x {arguments:?}: {printed:?}"
        );
        assert_eq!(printed.standard_output, "", "x {arguments:?}");
        assert!(!printed.standard_error.is_empty(), "x {arguments:?}");
    }
}

#[test]
fn a_missing_word_names_itself_without_a_person() {
    let printed = run(&["identity", "show", "--network", "localnet"]);

    assert_eq!(printed.status, ExitStatus::Usage);
    assert_eq!(
        printed.standard_error,
        "the field name is missing: give it as <NAME>\n"
    );
}

#[test]
fn a_missing_word_is_asked_of_the_person() {
    let person = ScriptedPerson::answering(&["acme"]);

    let printed = run_on(
        &ExampleWorld::new(),
        &["identity", "show", "--network", "localnet", "-o", "json"],
        Some(person.clone()),
    );

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    let response: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(response["identity"]["name"], json!("acme"));
    assert_eq!(person.questions.borrow().len(), 1);
}

#[test]
fn an_error_is_one_object_on_standard_output_and_ends_with_1() {
    let printed = run(&[
        "identity",
        "show",
        "nobody",
        "--network",
        "localnet",
        "-o",
        "json",
    ]);

    assert_eq!(printed.status, ExitStatus::Error);
    let error: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(
        error,
        json!({"error": {
            "error_type": "not_found",
            "code": "identity_not_found",
            "message": "no identity is named nobody",
            "effects": [],
        }})
    );
}

#[test]
fn a_command_without_a_key_is_key_required() {
    let printed = run(&[
        "identity",
        "create",
        "beta-team",
        "--network",
        "localnet",
        "--yes",
        "-o",
        "json",
    ]);

    assert_eq!(printed.status, ExitStatus::Error);
    let error: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(error["error"]["code"], json!("key_required"));
}

#[test]
fn an_operation_that_reaches_a_network_without_one_is_network_required() {
    let printed = run(&["chain", "status", "-o", "json"]);

    assert_eq!(printed.status, ExitStatus::Error);
    let error: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(error["error"]["code"], json!("network_required"));
}

#[test]
fn a_command_that_needs_consent_without_a_person_or_yes_is_consent_required() {
    let printed = run(&[
        "identity",
        "create",
        "beta-team",
        "--key",
        "bob",
        "--network",
        "localnet",
    ]);

    assert_eq!(printed.status, ExitStatus::Error);
    assert!(
        printed.standard_output.starts_with("error: "),
        "{printed:?}"
    );
    assert!(
        printed.standard_output.contains("code: consent_required"),
        "{printed:?}"
    );
}

#[test]
fn a_person_sees_the_plan_on_standard_error_and_consents() {
    let person = ScriptedPerson::answering(&["y"]);

    let printed = run_on(
        &ExampleWorld::new(),
        &[
            "identity",
            "create",
            "beta-team",
            "--key",
            "bob",
            "--network",
            "localnet",
            "-o",
            "json",
        ],
        Some(person.clone()),
    );

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert!(
        printed.standard_error.starts_with("acting as bob"),
        "{printed:?}"
    );
    assert!(
        printed
            .standard_error
            .contains("1. create the identity `beta-team`"),
        "{printed:?}"
    );
    let response: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(response["id"], json!("2"));
    assert_eq!(person.questions.borrow().as_slice(), ["Go ahead? [y/N] "]);
}

#[test]
fn a_person_who_refuses_changes_nothing() {
    let world = ExampleWorld::new();
    let person = ScriptedPerson::answering(&["n"]);

    let printed = run_on(
        &world,
        &[
            "identity",
            "create",
            "beta-team",
            "--key",
            "bob",
            "--network",
            "localnet",
            "-o",
            "json",
        ],
        Some(person),
    );

    assert_eq!(printed.status, ExitStatus::Error);
    let error: Value = serde_json::from_str(&printed.standard_output).unwrap();
    assert_eq!(error["error"]["code"], json!("consent_refused"));
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[test]
fn the_program_commands_answer_without_a_network() {
    let version = run(&["version"]);
    let networks = run(&["network", "list", "-o", "name"]);
    let completion = run(&["completion", "zsh"]);

    assert_eq!(version.status, ExitStatus::Response);
    assert!(version.standard_output.starts_with("x 0.1.0"));
    assert_eq!(networks.standard_output, "localnet\n");
    assert!(completion.standard_output.contains("identity"));
}

#[test]
fn a_main_list_has_its_names_and_its_csv() {
    let names = run(&["key", "list", "-o", "name"]);
    let csv = run(&["key", "list", "-o", "csv"]);

    assert_eq!(names.standard_output, "alice\nbob\n");
    assert_eq!(
        csv.standard_output.lines().next(),
        Some("label,public_key,address")
    );
    assert_eq!(csv.standard_output.lines().count(), 3);
}

#[test]
fn the_long_help_shows_the_examples_as_commands() {
    let short = run(&["identity", "create", "-h"]);
    let long = run(&["identity", "create", "--help"]);

    assert_eq!(long.status, ExitStatus::Response);
    assert!(!short.standard_output.contains("Examples:"));
    assert!(
        long.standard_output
            .contains(
                "x identity create beta-team --active-key aura1lm34hgxcg0pmxhvghyg65axhhqj4u3kxqczcd4 --key <LABEL> --network <NAME>"
            ),
        "{}",
        long.standard_output
    );
}
