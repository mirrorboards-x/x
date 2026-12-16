//! The command line of `x` on the world of the examples: exit codes (T-6), the error in
//! `-o json` (T-5), `key_required` (T-7), `network_required` (T-9), consent, the question for a
//! missing field and its cancel, help, the program's own commands without the configuration and
//! the formats of a main list.

mod common;

use serde_json::{Value, json};
use x_core::Cancellation;
use x_host_terminal::command_line::CommandLine;
use x_host_terminal::contract::{
    FieldValue, HostContract, KeyNeed, Operation, OperationKind, RequestField, ResponseShape,
};
use x_host_terminal::show::ExitStatus;
use x_ports_substitute::ExampleWorld;

use common::{
    CancellingPerson, ScriptedPerson, host_configured_by, host_on, run, run_host, run_on,
};

/// The address of bob, a key of the world that controls no identity.
const BOB: &str = "aura1lm34hgxcg0pmxhvghyg65axhhqj4u3kxqczcd4";

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error}: {text:?}"))
}

#[test]
fn a_command_written_wrongly_ends_with_2() {
    for arguments in [
        vec![],
        vec!["nothing"],
        vec!["identity", "show", "acme", "--no-such-flag"],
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
fn a_missing_word_without_a_person_is_the_error_field_missing() {
    let printed = run(&["identity", "show", "--network", "localnet", "-o", "json"]);

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert_eq!(printed.standard_error, "");
    assert_eq!(
        json_of(&printed.standard_output),
        json!({"error": {
            "error_type": "bad_request",
            "code": "field_missing",
            "message": "`x identity show` needs the field name: give it as <NAME>",
            "effects": [],
        }})
    );
}

#[test]
fn a_missing_flag_without_a_person_names_the_flag() {
    let printed = run(&["identity", "list", "--network", "localnet"]);

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert_eq!(
        printed.standard_output,
        "error: `x identity list` needs the field control_key: give it as --control-key \
         <CONTROL_KEY>\ncode: field_missing\nkind: bad_request\n"
    );
}

#[test]
fn a_key_label_written_wrongly_is_the_error_key_label_invalid() {
    let printed = run(&[
        "identity",
        "create",
        "beta-team",
        "--key",
        "Bob!",
        "--network",
        "localnet",
        "--yes",
        "-o",
        "json",
    ]);

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    let error = json_of(&printed.standard_output);
    assert_eq!(error["error"]["code"], "key_label_invalid");
    assert_eq!(error["error"]["error_type"], "bad_request");
    let message = error["error"]["message"].as_str().unwrap();
    assert!(
        message.starts_with("--key: \"Bob!\" is no key label"),
        "{message}"
    );
}

#[test]
fn ctrl_c_at_the_question_for_a_field_is_the_error_cancelled() {
    let (person, cancellation) = CancellingPerson::new();

    let printed = run_host(
        &host_on(&ExampleWorld::new()),
        &["identity", "show", "--network", "localnet", "-o", "json"],
        Some(person.clone()),
        cancellation,
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert_eq!(
        json_of(&printed.standard_output)["error"]["code"],
        "cancelled"
    );
    assert_eq!(person.questions.borrow().len(), 1);
}

#[test]
fn ctrl_c_at_the_consent_question_is_the_error_cancelled_and_changes_nothing() {
    let world = ExampleWorld::new();
    let (person, cancellation) = CancellingPerson::new();

    let printed = run_host(
        &host_on(&world),
        &[
            "identity",
            "create",
            "beta-team",
            "--key",
            "bob",
            "--network",
            "localnet",
        ],
        Some(person.clone()),
        cancellation,
    );

    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert!(
        printed.standard_output.contains("code: cancelled\n"),
        "{printed:?}"
    );
    assert!(
        printed
            .standard_error
            .contains("1. create the identity `beta-team`")
    );
    assert_eq!(person.questions.borrow().as_slice(), ["Go ahead? [y/N] "]);
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[test]
fn a_message_names_the_command_and_not_the_operation() {
    let printed = run(&["chain", "status", "-o", "json"]);

    let message = json_of(&printed.standard_output)["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        message.starts_with("`x chain status` reaches a network"),
        "{message}"
    );
    assert!(!message.contains("chain.query.status"), "{message}");
}

#[test]
fn help_shows_a_required_word_and_a_required_flag_as_required() {
    let word = run(&["identity", "show", "-h"]);
    let flag = run(&["identity", "list", "-h"]);

    assert_eq!(word.status, ExitStatus::Response);
    assert!(
        word.standard_output
            .contains("Usage: x identity show [OPTIONS] <NAME>"),
        "{}",
        word.standard_output
    );
    assert!(
        flag.standard_output
            .contains("Usage: x identity list [OPTIONS] --control-key <CONTROL_KEY>"),
        "{}",
        flag.standard_output
    );
    assert!(
        flag.standard_output.contains("[required]"),
        "{}",
        flag.standard_output
    );
}

#[test]
fn a_boolean_word_is_refused_when_the_command_line_is_built() {
    let operation = Operation {
        id: "demo.query.show".to_owned(),
        namespace: "demo".to_owned(),
        groups: Vec::new(),
        kind: OperationKind::Query,
        name: "show".to_owned(),
        summary: "Show".to_owned(),
        description: String::new(),
        key: KeyNeed::None,
        reaches_a_network: false,
        fields: vec![RequestField {
            name: "active".to_owned(),
            description: String::new(),
            value: FieldValue::Boolean,
            required: true,
            is_word: true,
        }],
        response: ResponseShape::default(),
        plan: None,
        examples: Vec::new(),
    };
    let contract = HostContract {
        routers: Vec::new(),
        operations: vec![operation],
    };

    let refused = CommandLine::from_contract(contract).err().unwrap();

    assert!(refused.0.contains("`demo.query.show`"), "{refused:?}");
    assert!(refused.0.contains("`active`"), "{refused:?}");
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
    assert_eq!(response["id"], json!("4"));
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
fn help_version_and_completion_read_no_configuration() {
    let world = ExampleWorld::new();
    let host = host_configured_by(
        &world,
        Box::new(|| Err("networks.toml is broken".to_owned().into())),
    );

    for arguments in [
        vec!["--help"],
        vec!["identity", "show", "--help"],
        vec!["version"],
        vec!["completion", "zsh"],
    ] {
        let printed = run_host(&host, &arguments, None, Cancellation::new());

        assert_eq!(
            printed.status,
            ExitStatus::Response,
            "x {arguments:?}: {printed:?}"
        );
        assert_eq!(printed.standard_error, "", "x {arguments:?}");
    }

    let networks = run_host(&host, &["network", "list"], None, Cancellation::new());
    let call = run_host(&host, &["key", "list"], None, Cancellation::new());
    for printed in [networks, call] {
        assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
        assert_eq!(printed.standard_error, "x: networks.toml is broken\n");
    }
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

    assert_eq!(names.standard_output, "alice\nbob\nhosting\nrelease\n");
    assert_eq!(
        csv.standard_output.lines().next(),
        Some("label,public_key,address,signs_for,delegation")
    );
    assert_eq!(csv.standard_output.lines().count(), 5);
}

#[test]
fn an_empty_main_list_in_csv_is_its_header() {
    let printed = run(&[
        "identity",
        "list",
        "--control-key",
        BOB,
        "--network",
        "localnet",
        "-o",
        "csv",
    ]);

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert_eq!(
        printed.standard_output,
        "id,name,status,control_key,active_key,pending_active_key,pending_control_key,deposit\n"
    );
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
                "x identity create beta-team --active-key bob --active-key-funds 1000000 --key <LABEL> --network <NAME>"
            ),
        "{}",
        long.standard_output
    );
}

#[test]
fn a_flag_given_twice_is_a_list_and_a_flag_of_a_list_is_never_required_to_be_given() {
    // The primary and two backups, each a provider of the world's keys.
    let printed = run(&[
        "s3",
        "mb",
        "xs3://logs.acme",
        "--quota",
        "1GiB",
        "--max-price",
        "10uact",
        "--custody",
        "platform",
        "--require-tee",
        "true",
        "--primary",
        BOB,
        "--backup",
        &format!("{BOB}:sync"),
        "--backup",
        "aura16vspmhcncw8gqnm7kl9xxve6fezwkpc30g509m:sync",
        "--yes",
        "--network",
        "localnet",
        "--key",
        "alice",
        "-o",
        "json",
    ]);

    // Both backups reached the router as one list: the first is the primary's provider.
    assert_eq!(printed.status, ExitStatus::Error, "{printed:?}");
    assert_eq!(
        json_of(&printed.standard_output)["error"]["code"],
        json!("provider_repeated"),
        "{printed:?}"
    );

    let help = run(&["s3", "mb", "--help"]);
    assert_eq!(help.status, ExitStatus::Response, "{help:?}");
    assert!(
        help.standard_output.contains("--backup <BACKUP>"),
        "{help:?}"
    );
    assert!(help.standard_output.contains("--require-tee <REQUIRE_TEE>"));
    // The quota has no default and is required; the list flag is not, though it may be given
    // many times.
    let entry_of = |flag: &str| {
        help.standard_output
            .lines()
            .skip_while(|line| !line.trim_start().starts_with(flag))
            .take_while(|line| !line.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        entry_of("--quota <QUOTA>").contains("[required]"),
        "{help:?}"
    );
    assert!(entry_of("--backup <BACKUP>").contains("XS-75"), "{help:?}");
    assert!(
        !entry_of("--backup <BACKUP>").contains("[required]"),
        "{help:?}"
    );
}

#[test]
fn a_response_that_says_the_command_is_unfinished_ends_with_3_or_1_by_what_completes_it() {
    let repeat = json!({"unfinished": {"completed_by": "repeating_the_command"}});
    let nothing = json!({"unfinished": {"completed_by": "nothing"}});
    let done = json!({"unfinished": null});
    let waiting = json!({"waiting": {"until": "later"}});

    assert_eq!(ExitStatus::of_response(&repeat).code(), 3);
    assert_eq!(ExitStatus::of_response(&nothing).code(), 1);
    assert_eq!(ExitStatus::of_response(&done).code(), 0);
    assert_eq!(ExitStatus::of_response(&waiting).code(), 3);
}

const MB: [&str; 10] = [
    "s3",
    "mb",
    "xs3://logs.acme",
    "--quota",
    "1GiB",
    "--max-price",
    "10uact",
    "--yes",
    "--network",
    "localnet",
];

#[test]
fn mb_ends_with_0_when_the_bucket_its_replicas_and_its_primary_are_made() {
    let printed = run(&[&MB[..], &["--key", "alice", "-o", "json"]].concat());

    assert_eq!(printed.status, ExitStatus::Response, "{printed:?}");
    assert_eq!(printed.status.code(), 0);
    let response = json_of(&printed.standard_output);
    assert_eq!(response["bucket"]["address"], json!("logs.acme"));
    assert_eq!(response["unfinished"], json!(null), "{response}");
    assert_eq!(response["replicas"][0]["primary"], json!(true));
}

#[test]
fn mb_of_an_owner_bucket_ends_with_1_while_its_first_epoch_key_is_missing() {
    // The bucket, its replicas and its primary are made; the first rotation from the vault is a
    // later step, so nothing completes the command yet.
    let printed = run(&[
        &MB[..],
        &["--custody", "owner", "--key", "alice", "-o", "json"],
    ]
    .concat());

    assert_eq!(printed.status, ExitStatus::Unfinished, "{printed:?}");
    assert_eq!(printed.status.code(), 1);
    let response = json_of(&printed.standard_output);
    assert_eq!(response["unfinished"]["code"], json!("bucket_key_missing"));
    assert_eq!(response["replicas"][0]["primary"], json!(true));
}

#[test]
fn mb_ends_with_3_after_it_made_the_bucket_when_a_replica_does_not_vote() {
    // The server of the default backup's provider never confirms its replica, and
    // repeating the command completes it (X-16, X-48).
    let world = ExampleWorld::new();
    world.xs3.script_confirmation(
        &x_ports_substitute::signer::substitute_public_key("provider-c").address(),
        None,
    );

    let printed = run_on(
        &world,
        &[&MB[..], &["--key", "alice", "-o", "json"]].concat(),
        None,
    );

    // A response, not an error: the bucket exists. The status says the repeat of the command
    // completes the work (3), where nothing completes it (1).
    assert_eq!(printed.status, ExitStatus::Waiting, "{printed:?}");
    assert_eq!(printed.status.code(), 3);
    let response = json_of(&printed.standard_output);
    assert_eq!(response["bucket"]["address"], json!("logs.acme"));
    assert_eq!(response["unfinished"]["code"], json!("replicas_not_voting"));
}
