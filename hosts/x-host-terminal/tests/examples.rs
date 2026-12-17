//! Every example of the contracts through the terminal (decisions X-19 and X-33, level 5; X-15,
//! T-5, T-26): as a command on the world of the examples, its standard output in `-o json` is
//! the example's response, or for a stream its items, one line each, and then its end; in `text`
//! the snapshot in `tests/snapshots/`, and standard error holds only the line of who acts. A
//! plan's example runs as its command with `--preview`, a command's and a stream's that changes
//! and whose plan needs consent with `--yes` (`cp`'s plan needs none), and an example of a stream
//! without an end is cut with Ctrl-C after its last item. The routers are the terminal's and the
//! test router of the streams.
//! `UPDATE_X_TERMINAL_SNAPSHOTS=1 cargo test` writes the text snapshots.

mod common;

use std::path::PathBuf;

use serde_json::Value;
use x_core::Cancellation;
use x_flow::{ExampleCall, ExampleEnd, ExampleRun};
use x_host_terminal::command_line::example_arguments;
use x_host_terminal::contract::{KeyNeed, Operation, OperationKind};
use x_host_terminal::program::command_line_of;
use x_host_terminal::show::ExitStatus;
use x_ports_substitute::ExampleWorld;

use common::{host_with_streams, run_cancelled_after_lines, run_host};
use korea_core::neutral::CallError;
use korea_core::routing::Transport;

const UPDATE_ENV: &str = "UPDATE_X_TERMINAL_SNAPSHOTS";

/// Every example as the arguments of its command, with what it must print.
struct ExampleOfRun {
    name: String,
    arguments: Vec<String>,
    /// The example as the flow's runners compare it.
    example: ExampleCall,
    acts: bool,
}

fn example_runs() -> Vec<ExampleOfRun> {
    let host = host_with_streams(&ExampleWorld::new());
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
            } else if command.plan.as_ref().is_some_and(|plan| plan.needs_consent) {
                arguments.push("--yes".to_owned());
            }

            runs.push(ExampleOfRun {
                name: format!("{}.{}", operation.id, example.name),
                arguments,
                example: ExampleCall {
                    operation_id: operation.id.clone(),
                    name: example.name.clone(),
                    request: Value::Object(example.request.clone()),
                    reaches_a_network: operation.reaches_a_network,
                    takes_a_key: operation.key != KeyNeed::None,
                    kind: match operation.kind {
                        OperationKind::Query => Transport::Query,
                        OperationKind::Command => Transport::Command,
                        OperationKind::Stream => Transport::Stream,
                    },
                    items: example.items.clone(),
                    end: example.end.clone(),
                },
                acts: command.key != KeyNeed::None,
            });
        }
    }

    runs
}

fn arguments_of(run: &ExampleOfRun, extra: &[&str]) -> Vec<String> {
    let mut arguments = run.arguments.clone();
    arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));

    arguments
}

fn check_standard_error(example: &ExampleOfRun, standard_error: &str) {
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

/// What a run of a stream printed in `-o json` as the run the example is compared with: the
/// items are the lines before the last, the last is the answer or `{"error": …}`.
fn run_of_json_lines(output: &str) -> ExampleRun {
    let mut values: Vec<Value> = output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {line}")))
        .collect();
    let last = values.pop().expect("a stream prints its end last");
    let end = match last.get("error") {
        Some(error) => Err(serde_json::from_value::<CallError>(error.clone()).unwrap()),
        None => Ok(last),
    };

    ExampleRun::new(values, end)
}

/// The status of a run that gives the example's response: 0, or the status its state of waiting
/// or of unfinished work says.
fn status_of_response(example: &ExampleOfRun) -> ExitStatus {
    match &example.example.end {
        ExampleEnd::Response(response) => ExitStatus::of_response(response),
        _ => ExitStatus::Response,
    }
}

#[test]
fn every_example_prints_its_response_or_its_items_and_end_in_json() {
    let runs = example_runs();
    assert!(runs.len() >= 11, "the examples of every router are run");
    assert!(runs.iter().any(|run| !run.example.items.is_empty()));

    for example in &runs {
        let arguments = arguments_of(example, &["-o", "json"]);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let host = host_with_streams(&ExampleWorld::new());

        let run = if let Some(lines) = example.example.cancels_after() {
            let (status, written) = run_cancelled_after_lines(&host, &arguments, lines);
            assert_eq!(status, ExitStatus::Error, "{}", example.name);

            run_of_json_lines(&written)
        } else if example.example.kind == Transport::Stream {
            let printed = run_host(&host, &arguments, None, Cancellation::new());
            check_standard_error(example, &printed.standard_error);

            run_of_json_lines(&printed.standard_output)
        } else {
            let printed = run_host(&host, &arguments, None, Cancellation::new());
            assert_eq!(
                printed.status,
                status_of_response(example),
                "{}: {printed:?}",
                example.name
            );
            check_standard_error(example, &printed.standard_error);
            let response: Value = serde_json::from_str(&printed.standard_output).unwrap();

            ExampleRun::new(Vec::new(), Ok(response))
        };

        example.example.check(&run).unwrap();
    }
}

#[test]
fn every_example_prints_its_text() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let updates = std::env::var_os(UPDATE_ENV).is_some();

    // A stream without an end is cut by Ctrl-C, so its text ends with the error of the cut,
    // which the JSON test checks.
    for example in example_runs()
        .iter()
        .filter(|example| example.example.end != ExampleEnd::Continues)
    {
        let arguments = arguments_of(example, &[]);
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();

        let printed = run_host(
            &host_with_streams(&ExampleWorld::new()),
            &arguments,
            None,
            Cancellation::new(),
        );

        let expected_status = match example.example.end {
            ExampleEnd::Error(_) => ExitStatus::Error,
            _ => status_of_response(example),
        };
        assert_eq!(
            printed.status, expected_status,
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
