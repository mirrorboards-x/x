//! R-19: the terminal has no command besides those of the contracts and the program's own
//! (decision X-17). The terminal builds its commands with clap's `Command::new`, also inside a
//! macro call: a command whose word the code writes (a string, a constant, or either turned into
//! a `String`) must be one of `PROGRAM_COMMANDS`, at its place in the tree, and a command whose
//! word this tool cannot read is refused. The one place that builds the commands of the
//! contracts from their words is an exception of the list, by the expression it uses.

use std::collections::BTreeMap;

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{Layer, PROGRAM_COMMANDS, TERMINAL};
use crate::report::{Finding, ToolError};
use crate::repository::rust_files_under;
use crate::rust_source::{
    Aliases, line_of, macro_expressions, parse_rust_files, string_constants, token_paths,
};

const RULE: u16 = 19;

/// What clap's command is called by.
const COMMAND_CONSTRUCTORS: &[&str] = &["clap::Command::new", "clap::builder::Command::new"];
/// The method that puts one command under another.
const SUBCOMMAND: &str = "subcommand";

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let terminal = context
        .repository
        .layer_directory(Layer::Hosts)
        .join(TERMINAL);
    let files = parse_rust_files(&rust_files_under(&terminal.join("src"))?)?;
    let constants = string_constants(&files);

    let mut findings = Vec::new();
    for file in &files {
        let mut commands = Commands {
            aliases: Aliases::of(&file.syntax),
            constants: &constants,
            parents: Vec::new(),
            found: Vec::new(),
        };
        commands.visit_file(&file.syntax);

        findings.extend(commands.found.into_iter().map(|(line, problem)| {
            Finding::new(RULE, context.display(&file.path), Some(line), problem)
        }));
    }

    Ok(findings)
}

/// The command a `subcommand` call puts others under.
#[derive(Clone)]
enum Parent {
    /// A command whose word the code computes: the program or a command of the contracts.
    Computed,
    /// A command whose word the code writes.
    Word(String),
}

struct Commands<'constants> {
    aliases: Aliases,
    constants: &'constants BTreeMap<String, String>,
    parents: Vec<Parent>,
    found: Vec<(usize, String)>,
}

/// The word a command is built with, as the code writes it.
enum Word {
    Written(String),
    /// An expression this tool cannot read, as its tokens.
    Computed(String),
    /// A constant this tool cannot read.
    Unknown(String),
}

/// The methods that turn a written word into a `String` and keep it.
const KEEPING_CONVERSIONS: &[&str] = &["to_owned", "to_string", "into"];
/// The functions that do the same.
const KEEPING_FUNCTIONS: &[&str] = &["String::from", "std::string::String::from"];

/// An expression as its tokens, written compactly: `node.word.clone()`.
fn written(expression: &syn::Expr) -> String {
    quote::ToTokens::to_token_stream(expression)
        .to_string()
        .replace(" . ", ".")
        .replace(" (", "(")
        .replace("( ", "(")
        .replace(" )", ")")
        .replace(" [", "[")
        .replace("[ ", "[")
        .replace(" ]", "]")
        .replace(" ::", "::")
        .replace(":: ", "::")
}

impl Commands<'_> {
    /// The word of `Command::new(…)`, when the expression is one.
    fn command_word(&self, expression: &syn::Expr) -> Option<Word> {
        let syn::Expr::Call(call) = expression else {
            return None;
        };
        let syn::Expr::Path(function) = call.func.as_ref() else {
            return None;
        };
        let resolved = self.aliases.resolve(&function.path).join("::");
        if !COMMAND_CONSTRUCTORS.contains(&resolved.as_str()) {
            return None;
        }

        let word = match call.args.first() {
            Some(argument) => self.word_of(argument),
            None => Word::Computed(String::new()),
        };

        Some(word)
    }

    /// The word an expression writes: a string, a constant, or either through a conversion
    /// that keeps it (`"debug".to_owned()`, `String::from(WORD)`, `&"debug"`).
    fn word_of(&self, expression: &syn::Expr) -> Word {
        match expression {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(literal),
                ..
            }) => Word::Written(literal.value()),
            syn::Expr::Path(path) if path.path.segments.len() == 1 => {
                let name = path.path.segments[0].ident.to_string();
                let is_constant = name
                    .chars()
                    .all(|c| c.is_uppercase() || c == '_' || c.is_ascii_digit());
                match self.constants.get(&name) {
                    Some(value) => Word::Written(value.clone()),
                    None if is_constant => Word::Unknown(name),
                    None => Word::Computed(written(expression)),
                }
            }
            syn::Expr::MethodCall(call)
                if call.args.is_empty()
                    && KEEPING_CONVERSIONS.contains(&call.method.to_string().as_str()) =>
            {
                match self.word_of(&call.receiver) {
                    Word::Computed(_) => Word::Computed(written(expression)),
                    word => word,
                }
            }
            syn::Expr::Call(call) if call.args.len() == 1 => {
                let is_keeping = matches!(call.func.as_ref(), syn::Expr::Path(function)
                    if KEEPING_FUNCTIONS
                        .contains(&self.aliases.resolve(&function.path).join("::").as_str()));
                match (is_keeping, call.args.first()) {
                    (true, Some(argument)) => match self.word_of(argument) {
                        Word::Computed(_) => Word::Computed(written(expression)),
                        word => word,
                    },
                    _ => Word::Computed(written(expression)),
                }
            }
            syn::Expr::Reference(reference) => self.word_of(&reference.expr),
            syn::Expr::Paren(inner) => self.word_of(&inner.expr),
            syn::Expr::Group(inner) => self.word_of(&inner.expr),
            _ => Word::Computed(written(expression)),
        }
    }

    /// The command at the start of a chain of builder calls.
    fn parent_of(&self, mut expression: &syn::Expr) -> Parent {
        while let syn::Expr::MethodCall(call) = expression {
            expression = &call.receiver;
        }

        match self.command_word(expression) {
            Some(Word::Written(word)) => Parent::Word(word),
            _ => Parent::Computed,
        }
    }
}

impl<'ast> Visit<'ast> for Commands<'_> {
    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        match macro_expressions(invocation) {
            Some(expressions) => {
                for expression in &expressions {
                    self.visit_expr(expression);
                }
            }
            None => {
                let builds_a_command = token_paths(&invocation.tokens).into_iter().find(|path| {
                    let resolved = self
                        .aliases
                        .resolve_segments(&path.segments, path.leading_colon)
                        .join("::");
                    COMMAND_CONSTRUCTORS.contains(&resolved.as_str())
                });
                if let Some(path) = builds_a_command {
                    self.found.push((
                        path.line,
                        "the terminal builds a command inside a macro call this tool cannot read"
                            .to_owned(),
                    ));
                }
            }
        }

        visit::visit_macro(self, invocation);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method != SUBCOMMAND {
            visit::visit_expr_method_call(self, call);
            return;
        }

        self.visit_expr(&call.receiver);
        self.parents.push(self.parent_of(&call.receiver));
        for argument in &call.args {
            self.visit_expr(argument);
        }
        self.parents.pop();
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        let expression = syn::Expr::Call(call.clone());
        let line = match call.func.as_ref() {
            syn::Expr::Path(path) => path
                .path
                .segments
                .first()
                .map(|segment| line_of(segment.ident.span()))
                .unwrap_or_default(),
            _ => 0,
        };

        match self.command_word(&expression) {
            Some(Word::Written(word)) => {
                let is_allowed = match self.parents.last() {
                    None | Some(Parent::Computed) => {
                        PROGRAM_COMMANDS.iter().any(|command| command[0] == word)
                    }
                    Some(Parent::Word(parent)) => PROGRAM_COMMANDS.iter().any(|command| {
                        command.len() == 2 && command[0] == *parent && command[1] == word
                    }),
                };
                if !is_allowed {
                    self.found.push((
                        line,
                        format!("the terminal has the command `{word}`, which is neither from a contract nor one of the program's"),
                    ));
                }
            }
            Some(Word::Unknown(name)) => self.found.push((
                line,
                format!("the terminal builds a command with the constant `{name}`, which this tool cannot read as a string"),
            )),
            Some(Word::Computed(expression)) => self.found.push((
                line,
                format!("the terminal builds a command with a word this tool cannot read: `{expression}`"),
            )),
            None => {}
        }

        visit::visit_expr_call(self, call);
    }
}
