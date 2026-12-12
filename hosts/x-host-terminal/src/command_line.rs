//! The command line of `x`, built from the contracts at run time (decision X-17): the words of
//! a command follow the route tree without the operation's kind, `_` becomes `-`, a field marked
//! as a word is a positional argument and every other field a flag named after it. The
//! framework's flags are the same in every command; the program's own commands are a closed
//! list ([`crate::program_commands`]).
//!
//! Help shows a required field as required: `<NAME>` for a word, a flag marked `[required]`.
//! Parsing does not insist on them: a required field not given is a [`Call::missing`] field,
//! which the person is asked for, or which refuses the call when nobody is there to ask. So the
//! command line has two parsers of the same commands: the one of help, usage and completion,
//! which marks the required fields, and the one that takes a call without them.

use std::ffi::OsString;

use clap::error::ErrorKind as ClapErrorKind;
use clap::{Arg, ArgAction, ArgMatches, Command};
use clap_complete::Shell;
use serde_json::{Map, Number, Value};

use crate::contract::{FieldValue, HostContract, KeyNeed, Operation, OperationKind, RequestField};
use crate::program_commands::{
    COMPLETION_SENTENCE, COMPLETION_WORD, NETWORK_LIST_SENTENCE, NETWORK_SENTENCE, NETWORK_WORD,
    VERSION_SENTENCE, VERSION_WORD,
};
use crate::show::OutputFormat;

/// The framework's flags (x-spec, "Terminal").
pub const NETWORK_FLAG: &str = "network";
pub const KEY_FLAG: &str = "key";
pub const OUTPUT_FLAG: &str = "output";
pub const PREVIEW_FLAG: &str = "preview";
pub const YES_FLAG: &str = "yes";

/// The sentence of `x` itself.
pub const PROGRAM_SENTENCE: &str = "x: the tool of Aura for people and agents";

/// A command written wrongly, with what clap or the terminal says about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

/// What a command line asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    /// Help to print on standard output.
    Help(String),
    Version,
    Completion(Shell),
    NetworkList(OutputFormat),
    Call(Call),
}

/// A call of an operation, as the command line gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// The operation the command names, e.g. `identity.command.create`.
    pub operation_id: String,
    /// The fields given, in field order.
    pub request: Map<String, Value>,
    /// The required fields not given, which the person is asked for or which refuse the call.
    pub missing: Vec<RequestField>,
    pub network: Option<String>,
    pub key: Option<String>,
    pub output: OutputFormat,
    /// `--preview`: only the plan.
    pub preview: bool,
    /// `--yes`: consent given in advance.
    pub yes: bool,
}

/// The command line of the host's contract.
pub struct CommandLine {
    /// Help, usage, completion and every refusal: the required fields marked required.
    parser: Command,
    /// The same commands without a required field, for a call that misses one.
    parser_without_required_fields: Command,
    contract: HostContract,
}

/// Whether a parser marks the required fields as required.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequiredFields {
    Marked,
    Missable,
}

/// A node of the tree of words.
struct Node {
    word: String,
    about: String,
    children: Vec<Node>,
    operation: Option<usize>,
}

impl Node {
    fn child(&mut self, word: &str, about: &str) -> &mut Node {
        let index = match self.children.iter().position(|child| child.word == word) {
            Some(index) => index,
            None => {
                self.children.push(Node {
                    word: word.to_owned(),
                    about: about.to_owned(),
                    children: Vec::new(),
                    operation: None,
                });
                self.children.len() - 1
            }
        };

        &mut self.children[index]
    }
}

impl CommandLine {
    /// The command line of `contract`, or the first operation it cannot represent.
    pub fn from_contract(contract: HostContract) -> Result<Self, UsageError> {
        for operation in &contract.operations {
            let boolean_word = operation
                .fields
                .iter()
                .find(|field| field.is_word && field.value == FieldValue::Boolean);
            if let Some(field) = boolean_word {
                return Err(UsageError(format!(
                    "operation `{}`: the field `{}` is a yes or no marked as a word; a yes or no \
                     is a flag, so take `#[word]` off it",
                    operation.id, field.name
                )));
            }
        }

        let mut root = Node {
            word: "x".to_owned(),
            about: PROGRAM_SENTENCE.to_owned(),
            children: Vec::new(),
            operation: None,
        };

        for (index, operation) in contract.operations.iter().enumerate() {
            let is_a_plan_of_a_command = operation.kind == OperationKind::Query
                && contract.operations.iter().any(|other| {
                    other
                        .plan
                        .as_ref()
                        .is_some_and(|plan| plan.operation_id == operation.id)
                });
            if is_a_plan_of_a_command {
                continue;
            }

            let router = contract
                .routers
                .iter()
                .find(|router| router.namespace == operation.namespace)
                .map(|router| router.description.as_str())
                .unwrap_or_default();
            let words = operation.command_words();
            let mut node = &mut root;
            for (position, word) in words.iter().enumerate() {
                let about = if position == 0 { router } else { "" };
                node = node.child(word, about);
            }
            node.operation = Some(index);
        }

        let mut parser = program_command(&root, &contract, RequiredFields::Marked);
        parser.build();
        let mut parser_without_required_fields =
            program_command(&root, &contract, RequiredFields::Missable);
        parser_without_required_fields.build();

        Ok(Self {
            parser,
            parser_without_required_fields,
            contract,
        })
    }

    pub fn contract(&self) -> &HostContract {
        &self.contract
    }

    pub fn parser(&self) -> &Command {
        &self.parser
    }

    /// The command line `arguments`, the program's name first.
    pub fn parse(&self, arguments: Vec<OsString>) -> Result<Parsed, UsageError> {
        let matches = match self.parser.clone().try_get_matches_from(arguments.clone()) {
            Ok(matches) => matches,
            Err(error) if error.kind() == ClapErrorKind::DisplayHelp => {
                return Ok(Parsed::Help(error.render().to_string()));
            }
            // Only required fields are missing: the call takes them from the person, or ends
            // with `field_missing`.
            Err(error) if error.kind() == ClapErrorKind::MissingRequiredArgument => self
                .parser_without_required_fields
                .clone()
                .try_get_matches_from(arguments)
                .map_err(|error| UsageError(error.render().to_string()))?,
            Err(error) => return Err(UsageError(error.render().to_string())),
        };

        self.parsed_of(&matches)
    }

    fn parsed_of(&self, matches: &ArgMatches) -> Result<Parsed, UsageError> {
        let Some((word, sub)) = matches.subcommand() else {
            return Err(UsageError(self.parser.clone().render_help().to_string()));
        };

        match word {
            VERSION_WORD => return Ok(Parsed::Version),
            COMPLETION_WORD => {
                let shell = *sub
                    .get_one::<Shell>("shell")
                    .expect("the shell is required");
                return Ok(Parsed::Completion(shell));
            }
            NETWORK_WORD => {
                let (_, list) = sub.subcommand().expect("network has a required subcommand");
                return Ok(Parsed::NetworkList(output_of(list)));
            }
            _ => {}
        }

        let mut words = vec![word.to_owned()];
        let mut leaf = sub;
        while let Some((word, next)) = leaf.subcommand() {
            words.push(word.to_owned());
            leaf = next;
        }

        let operation = self
            .contract
            .operations
            .iter()
            .find(|operation| {
                operation.command_words() == words
                    && !self.contract.operations.iter().any(|other| {
                        other
                            .plan
                            .as_ref()
                            .is_some_and(|plan| plan.operation_id == operation.id)
                    })
            })
            .ok_or_else(|| UsageError(format!("`x {}` names no operation\n", words.join(" "))))?;

        call_of(operation, leaf)
    }
}

/// The whole command line: the commands of the operations and the program's own.
fn program_command(root: &Node, contract: &HostContract, required: RequiredFields) -> Command {
    command_of(root, contract, required)
        .subcommand(Command::new(VERSION_WORD).about(VERSION_SENTENCE))
        .subcommand(
            Command::new(COMPLETION_WORD)
                .about(COMPLETION_SENTENCE)
                .arg(
                    Arg::new("shell")
                        .value_name("SHELL")
                        .required(true)
                        .value_parser(clap::value_parser!(Shell)),
                ),
        )
        .subcommand(
            Command::new(NETWORK_WORD)
                .about(NETWORK_SENTENCE)
                .subcommand_required(true)
                .subcommand(
                    Command::new("list")
                        .about(NETWORK_LIST_SENTENCE)
                        .arg(output_flag(&OutputFormat::ALL)),
                ),
        )
}

fn command_of(node: &Node, contract: &HostContract, required: RequiredFields) -> Command {
    let mut command = Command::new(node.word.clone())
        .about(node.about.clone())
        .disable_help_subcommand(true)
        .disable_version_flag(true);

    if let Some(index) = node.operation {
        command = operation_command(command, &contract.operations[index], required);
    }
    if !node.children.is_empty() {
        command = command.subcommand_required(node.operation.is_none());
        for child in &node.children {
            command = command.subcommand(command_of(child, contract, required));
        }
    }

    command
}

fn operation_command(command: Command, operation: &Operation, required: RequiredFields) -> Command {
    let mut long_about = operation.summary.clone();
    if !operation.description.is_empty() {
        long_about.push_str("\n\n");
        long_about.push_str(&operation.description);
    }

    let mut command = command
        .about(operation.summary.clone())
        .long_about(long_about)
        .after_long_help(examples_help(operation));

    for field in &operation.fields {
        // A yes or no is a flag that is given or not, so it is never missing.
        let can_be_missing = field.required && field.value != FieldValue::Boolean;
        let mut help = field.description.clone();
        if can_be_missing && !field.is_word {
            help.push_str(" [required]");
        }

        let mut argument = Arg::new(field.name.clone())
            .help(help)
            .required(can_be_missing && required == RequiredFields::Marked);
        argument = match (field.is_word, field.value) {
            (true, _) => argument.value_name(field.value_name()),
            (false, FieldValue::Boolean) => argument.long(field.flag()).action(ArgAction::SetTrue),
            (false, FieldValue::TextList) => argument
                .long(field.flag())
                .value_name(field.value_name())
                .action(ArgAction::Append),
            (false, _) => argument.long(field.flag()).value_name(field.value_name()),
        };
        command = command.arg(argument);
    }

    if operation.reaches_a_network {
        command = command.arg(
            Arg::new(NETWORK_FLAG)
                .long(NETWORK_FLAG)
                .value_name("NAME")
                .help("The network to act on, by its name (x network list)"),
        );
    }
    if operation.key != KeyNeed::None {
        command = command.arg(
            Arg::new(KEY_FLAG)
                .long(KEY_FLAG)
                .value_name("LABEL")
                .help("The key to act with, by its label (x key list)"),
        );
    }
    command = command.arg(output_flag(&OutputFormat::of_shape(&operation.response)));
    if operation.plan.is_some() {
        command = command.arg(
            Arg::new(PREVIEW_FLAG)
                .long(PREVIEW_FLAG)
                .action(ArgAction::SetTrue)
                .help("Show the plan only; change nothing"),
        );
    }
    if operation
        .plan
        .as_ref()
        .is_some_and(|plan| plan.needs_consent)
    {
        command = command.arg(
            Arg::new(YES_FLAG)
                .long(YES_FLAG)
                .action(ArgAction::SetTrue)
                .conflicts_with(PREVIEW_FLAG)
                .help("Consent to the plan in advance, without seeing it"),
        );
    }

    command
}

fn output_flag(formats: &[OutputFormat]) -> Arg {
    let names: Vec<&'static str> = formats.iter().map(|format| format.name()).collect();

    Arg::new(OUTPUT_FLAG)
        .short('o')
        .long(OUTPUT_FLAG)
        .value_name("FORMAT")
        .value_parser(clap::builder::PossibleValuesParser::new(names))
        .help("The format of the result")
}

fn output_of(matches: &ArgMatches) -> OutputFormat {
    matches
        .get_one::<String>(OUTPUT_FLAG)
        .and_then(|name| OutputFormat::from_name(name))
        .unwrap_or_default()
}

fn call_of(operation: &Operation, matches: &ArgMatches) -> Result<Parsed, UsageError> {
    let mut request = Map::new();
    let mut missing = Vec::new();

    for field in &operation.fields {
        let value = match field.value {
            FieldValue::Boolean => {
                let given = matches.get_flag(&field.name);
                (given || field.required).then_some(Value::Bool(given))
            }
            FieldValue::TextList => matches
                .get_many::<String>(&field.name)
                .map(|texts| Value::Array(texts.map(|text| Value::String(text.clone())).collect())),
            FieldValue::Text | FieldValue::Integer => matches
                .get_one::<String>(&field.name)
                .map(|text| value_of_text(field, text))
                .transpose()?,
        };

        match value {
            Some(value) => {
                request.insert(field.name.clone(), value);
            }
            None if field.required => missing.push(field.clone()),
            None => {}
        }
    }

    let flag = |name: &str| {
        matches
            .try_get_one::<bool>(name)
            .ok()
            .flatten()
            .copied()
            .unwrap_or(false)
    };
    let text = |name: &str| matches.try_get_one::<String>(name).ok().flatten().cloned();

    Ok(Parsed::Call(Call {
        operation_id: operation.id.clone(),
        request,
        missing,
        network: text(NETWORK_FLAG),
        key: text(KEY_FLAG),
        output: output_of(matches),
        preview: flag(PREVIEW_FLAG),
        yes: flag(YES_FLAG),
    }))
}

/// The value of `field` typed as `text`.
pub fn value_of_text(field: &RequestField, text: &str) -> Result<Value, UsageError> {
    match field.value {
        FieldValue::Text => Ok(Value::String(text.to_owned())),
        FieldValue::TextList => Ok(Value::Array(vec![Value::String(text.to_owned())])),
        FieldValue::Integer => text
            .parse::<i64>()
            .map(|number| Value::Number(Number::from(number)))
            .map_err(|_| {
                UsageError(format!(
                    "{} takes a whole number, not {text:?}\n",
                    field.value_name()
                ))
            }),
        FieldValue::Boolean => match text {
            "yes" | "true" => Ok(Value::Bool(true)),
            "no" | "false" => Ok(Value::Bool(false)),
            _ => Err(UsageError(format!(
                "{} takes yes or no, not {text:?}\n",
                field.value_name()
            ))),
        },
    }
}

/// The arguments that give an example's request: its words, then its flags.
pub fn example_arguments(operation: &Operation, request: &Map<String, Value>) -> Vec<String> {
    let mut arguments = operation.command_words();

    for field in &operation.fields {
        let Some(value) = request.get(&field.name).filter(|value| !value.is_null()) else {
            continue;
        };
        if let (false, FieldValue::TextList, Value::Array(texts)) =
            (field.is_word, field.value, value)
        {
            for text in texts.iter().filter_map(Value::as_str) {
                arguments.push(format!("--{}", field.flag()));
                arguments.push(text.to_owned());
            }
            continue;
        }
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };

        match (field.is_word, field.value) {
            (true, _) => arguments.push(text),
            (false, FieldValue::Boolean) if value == &Value::Bool(true) => {
                arguments.push(format!("--{}", field.flag()));
            }
            (false, FieldValue::Boolean) => {}
            (false, _) => {
                arguments.push(format!("--{}", field.flag()));
                arguments.push(text);
            }
        }
    }

    arguments
}

/// The examples of `--help`, written as commands.
fn examples_help(operation: &Operation) -> String {
    if operation.examples.is_empty() {
        return String::new();
    }

    let mut help = "Examples:\n".to_owned();
    for example in &operation.examples {
        let mut arguments = example_arguments(operation, &example.request);
        if operation.key != KeyNeed::None {
            arguments.extend(["--key".to_owned(), "<LABEL>".to_owned()]);
        }
        if operation.reaches_a_network {
            arguments.extend(["--network".to_owned(), "<NAME>".to_owned()]);
        }
        let quoted: Vec<String> = arguments.iter().map(|argument| quoted(argument)).collect();
        help.push_str(&format!("  x {}\n", quoted.join(" ")));
    }

    help
}

fn quoted(argument: &str) -> String {
    let is_plain = !argument.is_empty()
        && argument
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_:./<>@".contains(character));

    if is_plain {
        argument.to_owned()
    } else {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }
}
