//! One run of `x` on a host that is already built: help, a wrongly written command, a program
//! command or a call, with everything it says on the given [`Terminal`]. The program's `main`
//! gives it the process's terminal and arguments; a test gives buffers, a scripted person,
//! substitute ports and the arguments it wants.
//!
//! The configuration (the networks of `networks.toml`, the data directory and the signer on it)
//! is read only by a command that needs it: a call and `x network list`. Help, `x version` and
//! `x completion` work without it, also when it is broken.

use std::ffi::OsString;
use std::rc::Rc;
use std::sync::Arc;

use korea_core::neutral::CallError;
use serde_json::Value;
use x_core::failures::KEY_LABEL_INVALID;
use x_core::{Cancellation, Failure, KeyLabel, Network};
use x_flow::{CallFlow, CallOptions, Consent, ConsentAnswer, PersonAtHost, WhoActs};
use x_ports::clock::Clock;
use x_ports::connection::Connection;
use x_ports::files::Files;
use x_ports::network::Network as NetworkPort;
use x_ports::port_set::SimplePorts;
use x_ports::randomness::Randomness;
use x_ports::signer::{NoSigner, Signer};

use crate::command_line::{Call, CommandLine, Parsed, UsageError, value_of_text};
use crate::contract::{HostContract, Operation, OperationKind, ResponseShape};
use crate::failures::FIELD_MISSING;
use crate::program_commands::{completion_script, network_list, version_text};
use crate::show::{
    ExitStatus, OutputFormat, write_error, write_item, write_response, write_stream_answer,
    write_stream_error,
};
use crate::terminal::{Person, Terminal};

/// The host of a run: the ports that read no configuration, and the configuration, read only
/// when a command needs it.
pub struct TerminalHost {
    pub network: Rc<dyn NetworkPort>,
    pub clock: Arc<dyn Clock>,
    pub files: Rc<dyn Files>,
    pub connection: Rc<dyn Connection>,
    pub randomness: Arc<dyn Randomness>,
    /// Mounts the host's routers on a flow: [`crate::with_the_terminals_routers`] for the
    /// program, and for a test that mounts more, e.g. the test router of the streams.
    pub routers: fn(CallFlow) -> CallFlow,
    /// Reads the configuration and the data of the host: the networks it knows and the signer.
    pub configure: Box<dyn Fn() -> Result<Configuration, ConfigurationError>>,
}

/// Why the configuration gives no call anything.
pub enum ConfigurationError {
    /// The configuration or the data cannot be read: told on standard error, in a line of its own.
    Unreadable(String),
    /// The environment asks for something x refuses on every call, e.g. two sources of one
    /// delegated key (X-41): the failure is the answer of every call and of `network list`, in
    /// the format asked for, before the flow runs and anything is sent.
    Refused(Failure),
}

impl From<String> for ConfigurationError {
    fn from(problem: String) -> Self {
        Self::Unreadable(problem)
    }
}

/// What the configuration and the data of a host give a call.
pub struct Configuration {
    pub networks: Vec<Network>,
    pub signer: Rc<dyn Signer>,
}

impl TerminalHost {
    /// The routers on the ports that read no configuration, with no network and no key: what
    /// the command line is built from.
    pub fn flow_of_the_command_line(&self) -> CallFlow {
        let ports = SimplePorts {
            network: self.network.clone(),
            clock: self.clock.clone(),
            files: self.files.clone(),
            connection: self.connection.clone(),
            randomness: self.randomness.clone(),
            signer: Rc::new(NoSigner),
        };

        (self.routers)(CallFlow::new(ports, Vec::new())).with_checked_mounts()
    }

    /// The routers on the host's ports and its configuration, for a command that needs it.
    pub fn configured_flow(&self) -> Result<CallFlow, ConfigurationError> {
        let Configuration { networks, signer } = (self.configure)()?;
        let ports = SimplePorts {
            network: self.network.clone(),
            clock: self.clock.clone(),
            files: self.files.clone(),
            connection: self.connection.clone(),
            randomness: self.randomness.clone(),
            signer,
        };

        Ok((self.routers)(CallFlow::new(ports, networks)).with_checked_mounts())
    }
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
    let command_line = match command_line_of(&host.flow_of_the_command_line()) {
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
            let Some(flow) = configured_flow(host, terminal, format, false) else {
                return ExitStatus::Error;
            };
            let (response, shape) = network_list(flow.networks());
            show_response(terminal, &response, &shape, format)
        }
        Parsed::Call(call) => {
            let contract = command_line.contract();
            let output = call.output;
            let is_a_stream = runs_a_stream(contract, &call);
            let Some(flow) = configured_flow(host, terminal, output, is_a_stream) else {
                return ExitStatus::Error;
            };

            match run_call(&flow, contract, call, terminal, cancellation).await {
                Ok((response, shape)) if is_a_stream => {
                    show_stream_answer(terminal, &response, &shape, output)
                }
                Ok((response, shape)) => show_response(terminal, &response, &shape, output),
                Err(error) => {
                    let message = contract.with_commands_for_ids(&error.message);
                    let error = CallError { message, ..error };
                    if is_a_stream {
                        show_stream_error(terminal, &error, output)
                    } else {
                        show_error(terminal, &error, output)
                    }
                }
            }
        }
    }
}

/// Whether the call runs a stream and not its plan: a stream's items go to standard output as
/// they come, one line each.
fn runs_a_stream(contract: &HostContract, call: &Call) -> bool {
    contract
        .operation(&call.operation_id)
        .is_some_and(|operation| operation.kind == OperationKind::Stream)
        && !call.preview
}

/// The flow on the host's configuration, or `None` after the problem with it was told, or the
/// refusal of the configuration was shown as the answer in `format`: the last thing of a stream's
/// run when the call is one (`is_a_stream`, X-33), the one thing of any other.
fn configured_flow(
    host: &TerminalHost,
    terminal: &Terminal,
    format: OutputFormat,
    is_a_stream: bool,
) -> Option<CallFlow> {
    match host.configured_flow() {
        Ok(flow) => Some(flow),
        Err(ConfigurationError::Unreadable(problem)) => {
            terminal.tell(&format!("x: {problem}\n"));
            None
        }
        Err(ConfigurationError::Refused(failure)) => {
            let error = CallError::from(failure);
            if is_a_stream {
                show_stream_error(terminal, &error, format);
            } else {
                show_error(terminal, &error, format);
            }
            None
        }
    }
}

/// The call: the fields asked for or refused, the key and the consent, then the flow; the
/// response with the shape it is shown in, or the error.
async fn run_call(
    flow: &CallFlow,
    contract: &HostContract,
    mut call: Call,
    terminal: &Terminal,
    cancellation: Cancellation,
) -> Result<(Value, ResponseShape), CallError> {
    let operation = contract
        .operation(&call.operation_id)
        .expect("a parsed call names an operation of the contract");

    fill_missing_fields(&mut call, contract, terminal, &cancellation).await?;

    let key = call
        .key
        .as_deref()
        .map(KeyLabel::parse)
        .transpose()
        .map_err(|problem| KEY_LABEL_INVALID.failure(format!("--key: {problem}")))?;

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

    let is_a_stream = runs_a_stream(contract, &call);
    let output = call.output;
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

    let response = if is_a_stream {
        // The exception to X-15's one thing on standard output (decision X-33): each item is
        // written, and flushed, as it comes. A line that cannot be written ends the call: nobody
        // reads the stream any more.
        let cancellation = options.cancellation.clone();
        flow.call_stream(options, &mut |item| {
            let mut standard_output = terminal.standard_output.borrow_mut();
            if write_item(&mut *standard_output, &item, output).is_err() {
                cancellation.cancel();
            }
        })
        .await?
    } else {
        flow.call(options).await?
    };

    Ok((response, shape))
}

/// The consent of the person at the terminal: the plan on standard error, then a yes or no.
/// The flow waits for the answer until the call is cancelled (Ctrl-C).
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

        let answer = person.ask("Go ahead? [y/N] ");

        Box::pin(async move {
            match answer.await.as_deref().map(str::trim) {
                Some("y" | "yes") => ConsentAnswer::Given,
                Some(_) => ConsentAnswer::Refused,
                None => ConsentAnswer::NobodyToAsk,
            }
        })
    }))
}

/// Asks the person for each required field not given, again until the value fits the field, or
/// refuses the call with `field_missing` and the word or flag it misses when nobody is there to
/// ask (decision X-15). A cancelled call (Ctrl-C) ends the question with `cancelled`.
async fn fill_missing_fields(
    call: &mut Call,
    contract: &HostContract,
    terminal: &Terminal,
    cancellation: &Cancellation,
) -> Result<(), CallError> {
    let command = contract
        .command_of(&call.operation_id)
        .unwrap_or_else(|| call.operation_id.clone());

    for field in std::mem::take(&mut call.missing) {
        let place = if field.is_word {
            format!("<{}>", field.value_name())
        } else {
            format!("--{} <{}>", field.flag(), field.value_name())
        };
        let missing = || {
            CallError::from(FIELD_MISSING.failure(format!(
                "`{command}` needs the field {}: give it as {place}",
                field.name
            )))
        };

        let Some(person) = &terminal.person else {
            return Err(missing());
        };

        let value = loop {
            let question = person.ask(&format!("{} ({}): ", field.name, field.description));
            let answer = cancellation
                .until_cancelled(async { Ok(question.await) })
                .await?;
            let Some(text) = answer else {
                return Err(missing());
            };

            match value_of_text(&field, text.trim()) {
                Ok(value) => break value,
                Err(UsageError(problem)) => terminal.tell(&problem),
            }
        };

        call.request.insert(field.name.clone(), value);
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

/// The answer that ends a stream, the last thing on standard output.
fn show_stream_answer(
    terminal: &Terminal,
    response: &Value,
    shape: &ResponseShape,
    format: OutputFormat,
) -> ExitStatus {
    let mut output = terminal.standard_output.borrow_mut();
    let written =
        write_stream_answer(&mut *output, response, shape, format).and_then(|()| output.flush());

    match written {
        Ok(()) => ExitStatus::of_response(response),
        Err(error) => {
            drop(output);
            terminal.tell(&format!("x: the response cannot be written: {error}\n"));
            ExitStatus::Error
        }
    }
}

/// The error that ends a stream, the last thing on standard output.
fn show_stream_error(terminal: &Terminal, error: &CallError, format: OutputFormat) -> ExitStatus {
    let mut output = terminal.standard_output.borrow_mut();
    let _ = write_stream_error(&mut *output, error, format).and_then(|()| output.flush());

    ExitStatus::Error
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
