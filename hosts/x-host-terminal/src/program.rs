//! One run of `x` on a host that is already built: help, a wrongly written command, a program
//! command or a call, with everything it says on the given [`Terminal`]. The program's `main`
//! gives it the process's terminal and arguments; a test gives buffers, a scripted person, a
//! flow on substitute ports and the arguments it wants.

use std::ffi::OsString;
use std::rc::Rc;

use korea_core::neutral::CallError;
use serde_json::Value;
use x_core::{Cancellation, KeyLabel};
use x_flow::{CallFlow, CallOptions, Consent, ConsentAnswer, PersonAtHost, WhoActs};

use crate::command_line::{Call, CommandLine, Parsed, UsageError, value_of_text};
use crate::contract::{HostContract, Operation, ResponseShape};
use crate::program_commands::{completion_script, network_list, version_text};
use crate::show::{ExitStatus, OutputFormat, write_error, write_response};
use crate::terminal::{Person, Terminal};

/// What a run needs of the host: the call flow with the routers mounted and the networks.
pub struct TerminalHost {
    pub flow: CallFlow,
}

/// The command line of what the flow mounts, from the contracts the flow reports.
pub fn command_line_of(flow: &CallFlow) -> Result<CommandLine, String> {
    let contracts = flow.contracts().map_err(|error| error.to_string())?;

    let documents = contracts
        .iter()
        .map(|contract| {
            serde_json::from_str::<Value>(&contract.json).map_err(|error| {
                format!("the contract of {} is no JSON: {error}", contract.namespace)
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let contract = HostContract::from_documents(&documents).map_err(|error| error.to_string())?;

    CommandLine::from_contract(contract).map_err(|UsageError(problem)| problem)
}

/// Runs the command line `arguments`, the program's name first, and says how the run ends.
pub async fn run_program(
    host: &TerminalHost,
    arguments: Vec<OsString>,
    terminal: &Terminal,
    cancellation: Cancellation,
) -> ExitStatus {
    let command_line = match command_line_of(&host.flow) {
        Ok(command_line) => command_line,
        Err(problem) => {
            terminal.tell(&format!(
                "x: the contracts of its routers are wrong: {problem}\n"
            ));
            return ExitStatus::Error;
        }
    };

    let parsed = match command_line.parse(arguments) {
        Ok(parsed) => parsed,
        Err(UsageError(message)) => {
            terminal.tell(&message);
            return ExitStatus::Usage;
        }
    };

    match parsed {
        Parsed::Help(help) => print(terminal, help.as_bytes()),
        Parsed::Version => print(terminal, version_text().as_bytes()),
        Parsed::Completion(shell) => {
            print(terminal, &completion_script(command_line.parser(), shell))
        }
        Parsed::NetworkList(format) => {
            let (response, shape) = network_list(host.flow.networks());
            show_response(terminal, &response, &shape, format)
        }
        Parsed::Call(call) => {
            run_call(host, command_line.contract(), call, terminal, cancellation).await
        }
    }
}

async fn run_call(
    host: &TerminalHost,
    contract: &HostContract,
    mut call: Call,
    terminal: &Terminal,
    cancellation: Cancellation,
) -> ExitStatus {
    let operation = contract
        .operation(&call.operation_id)
        .expect("a parsed call names an operation of the contract");

    if let Err(UsageError(message)) = fill_missing_fields(&mut call, terminal.person.as_deref()) {
        terminal.tell(&message);
        return ExitStatus::Usage;
    }

    let key = match call.key.as_deref().map(KeyLabel::parse).transpose() {
        Ok(key) => key,
        Err(problem) => {
            terminal.tell(&format!("--key: {problem}\n"));
            return ExitStatus::Usage;
        }
    };

    // A preview calls the plan, like any query, and shows it with the plan's shape.
    let (operation_id, shape) = match (&operation.plan, call.preview) {
        (Some(plan), true) => {
            let plan_shape = contract
                .operation(&plan.operation_id)
                .map(|plan| plan.response.clone())
                .unwrap_or_default();
            (plan.operation_id.clone(), plan_shape)
        }
        _ => (operation.id.clone(), operation.response.clone()),
    };

    let consent = match (&terminal.person, call.yes) {
        (_, true) => Consent::GivenInAdvance,
        (Some(person), false) => ask_the_person(terminal, person.clone(), contract, operation),
        (None, false) => Consent::NobodyToAsk,
    };
    let shows_who_acts = terminal.clone();
    let options = CallOptions {
        operation_id,
        request: Value::Object(call.request),
        network: call.network,
        key,
        cancellation,
        person: PersonAtHost {
            show_who_acts: Some(Box::new(move |who_acts: &WhoActs| {
                shows_who_acts.tell(&format!("{}\n", who_acts.line()));
            })),
            consent,
        },
    };

    match host.flow.call(options).await {
        Ok(response) => show_response(terminal, &response, &shape, call.output),
        Err(error) => show_error(terminal, &error, call.output),
    }
}

/// The consent of the person at the terminal: the plan on standard error, then a yes or no.
fn ask_the_person(
    terminal: &Terminal,
    person: Rc<dyn Person>,
    contract: &HostContract,
    operation: &Operation,
) -> Consent {
    let plan_shape = operation
        .plan
        .as_ref()
        .and_then(|plan| contract.operation(&plan.operation_id))
        .map(|plan| plan.response.clone())
        .unwrap_or_default();
    let terminal = terminal.clone();

    Consent::Ask(Box::new(move |question| {
        let mut plan = Vec::new();
        let _ = write_response(&mut plan, &question.plan, &plan_shape, OutputFormat::Text);
        terminal.tell(&String::from_utf8_lossy(&plan));

        let answer = match person.ask("Go ahead? [y/N] ").as_deref().map(str::trim) {
            Some("y" | "yes") => ConsentAnswer::Given,
            Some(_) => ConsentAnswer::Refused,
            None => ConsentAnswer::NobodyToAsk,
        };

        Box::pin(async move { answer })
    }))
}

/// Asks the person for each required field not given, or refuses the call with the flag or the
/// word it misses when nobody is there to ask (decision X-15).
fn fill_missing_fields(call: &mut Call, person: Option<&dyn Person>) -> Result<(), UsageError> {
    for field in std::mem::take(&mut call.missing) {
        let place = if field.is_word {
            format!("<{}>", field.value_name())
        } else {
            format!("--{} <{}>", field.flag(), field.value_name())
        };

        let Some(person) = person else {
            return Err(UsageError(format!(
                "the field {} is missing: give it as {place}\n",
                field.name
            )));
        };
        let Some(text) = person.ask(&format!("{} ({}): ", field.name, field.description)) else {
            return Err(UsageError(format!(
                "the field {} is missing: give it as {place}\n",
                field.name
            )));
        };

        call.request
            .insert(field.name.clone(), value_of_text(&field, text.trim())?);
    }

    Ok(())
}

fn show_response(
    terminal: &Terminal,
    response: &Value,
    shape: &ResponseShape,
    format: OutputFormat,
) -> ExitStatus {
    let mut output = terminal.standard_output.borrow_mut();
    let written =
        write_response(&mut *output, response, shape, format).and_then(|()| output.flush());

    match written {
        Ok(()) => ExitStatus::of_response(response),
        Err(error) => {
            drop(output);
            terminal.tell(&format!("x: the response cannot be written: {error}\n"));
            ExitStatus::Error
        }
    }
}

fn show_error(terminal: &Terminal, error: &CallError, format: OutputFormat) -> ExitStatus {
    let mut output = terminal.standard_output.borrow_mut();
    let _ = write_error(&mut *output, error, format).and_then(|()| output.flush());

    ExitStatus::Error
}

/// Help, the version or a completion script: on standard output, and nothing else.
fn print(terminal: &Terminal, text: &[u8]) -> ExitStatus {
    let mut output = terminal.standard_output.borrow_mut();

    match output.write_all(text).and_then(|()| output.flush()) {
        Ok(()) => ExitStatus::Response,
        Err(_) => ExitStatus::Error,
    }
}
