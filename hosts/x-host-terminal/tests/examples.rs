//! Every example of the contracts through the terminal (decision X-19, level 5; X-15, T-5): as
//! a command on the world of the examples, its standard output in `-o json` is the example's
//! response, in `text` the snapshot in `tests/snapshots/`, and standard error holds only the
//! line of who acts. A plan's example runs as its command with `--preview`, a command's with
//! `--yes`. `UPDATE_X_TERMINAL_SNAPSHOTS=1 cargo test` writes the text snapshots.

mod common;

use std::path::PathBuf;

use serde_json::Value;
use x_host_terminal::command_line::example_arguments;
use x_host_terminal::contract::{KeyNeed, Operation, OperationKind};
use x_host_terminal::program::command_line_of;
use x_host_terminal::show::ExitStatus;
use x_ports_substitute::ExampleWorld;

use common::{host_on, run};

const UPDATE_ENV: &str = "UPDATE_X_TERMINAL_SNAPSHOTS";

/// Every example as the arguments of its command, with what it must print.
struct ExampleRun {
    name: String,
    arguments: Vec<String>,
    response: Value,
    acts: bool,
}

fn example_runs() -> Vec<ExampleRun> {
    let host = host_on(&ExampleWorld::new());
    let command_line = command_line_of(&host.flow_of_the_command_line()).unwrap();
    let contract = command_line.contract();

    let mut runs = Vec::new();
    for operation in &contract.operations {
        let command_of_plan = contract.operations.iter().find(|command| {
            command
                .plan
                .as_ref()
                .is_some_and(|plan| plan.operation_id == operation.id)
        });
        let command: &Operation = command_of_plan.unwrap_or(operation);

        for example in &operation.examples {
            let mut arguments = example_arguments(command, &example.request);
            if command.reaches_a_network {
                arguments.extend(["--network".to_owned(), ExampleWorld::NETWORK.to_owned()]);
            }
            if command.key != KeyNeed::None {
                arguments.extend(["--key".to_owned(), ExampleWorld::KEY.to_owned()]);
            }
            if command_of_plan.is_some() {
                arguments.push("--preview".to_owned());
            } else if command.kind == OperationKind::Command {
                arguments.push("--yes".to_owned());
            }

            runs.push(ExampleRun {
                name: format!("{}.{}", operation.id, example.name),
                arguments,
                response: example.response.clone(),
                acts: command.key != KeyNeed::None,
            });
        }
    }

    runs
}

fn arguments_of(run: &ExampleRun, extra: &[&str]) -> Vec<String> {
    let mut arguments = run.arguments.clone();
    arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));

    arguments
}

fn check_standard_error(example: &ExampleRun, standard_error: &str) {
    if example.acts {
        assert_eq!(
            standard_error,
            "acting as alice (aura1dp3qa77cvdc6rzytlu96aftw7exzp0ekrzz07u) on localnet (aura-local-1)\n",
            "{}",
            example.name
        );
    } else {
        assert_eq!(standard_error, "", "{}", example.name);
    }
}

#[test]
fn every_example_prints_its_response_in_json() {
    let runs = example_runs();
    assert!(runs.len() >= 11, "the examples of every router are run");

    for example in &runs {
        let arguments = arguments_of(example, &["-o", "json"]);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

        let printed = run(&arguments);

        assert_eq!(
            printed.status,
            ExitStatus::Response,
            "{}: {printed:?}",
            example.name
        );
        let response: Value = serde_json::from_str(&printed.standard_output).unwrap();
        assert_eq!(response, example.response, "{}", example.name);
        check_standard_error(example, &printed.standard_error);
    }
}

#[test]
fn every_example_prints_its_text() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let updates = std::env::var_os(UPDATE_ENV).is_some();

    for example in &example_runs() {
        let arguments = arguments_of(example, &[]);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

        let printed = run(&arguments);

        assert_eq!(
            printed.status,
            ExitStatus::Response,
            "{}: {printed:?}",
            example.name
        );
        check_standard_error(example, &printed.standard_error);

        let path = directory.join(format!("{}.txt", example.name));
        if updates {
            std::fs::write(&path, &printed.standard_output).unwrap();
            continue;
        }
        let snapshot = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "cannot read {} ({error}); write it with {UPDATE_ENV}=1",
                path.display()
            )
        });
        assert_eq!(printed.standard_output, snapshot, "{}", example.name);
    }
}
