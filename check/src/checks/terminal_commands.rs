//! R-19: the terminal has no command besides those of the contracts and the program's own
//! (decision X-17). The terminal builds its commands with clap's `Command::new`: a command whose
//! word the code computes comes from the contracts, and a command whose word the code writes (a
//! string or a constant) must be one of `PROGRAM_COMMANDS`, at its place in the tree.

use std::collections::BTreeMap;

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{Layer, PROGRAM_COMMANDS, TERMINAL};
use crate::report::{Finding, ToolError};
use crate::repository::rust_files_under;
use crate::rust_source::{Aliases, line_of, parse_rust_files, string_constants};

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
    Computed,
    /// A constant this tool cannot read.
    Unknown(String),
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
            Some(syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(literal),
                ..
            })) => Word::Written(literal.value()),
            Some(syn::Expr::Path(path)) if path.path.segments.len() == 1 => {
                let name = path.path.segments[0].ident.to_string();
                let is_constant = name
                    .chars()
                    .all(|c| c.is_uppercase() || c == '_' || c.is_ascii_digit());
                match self.constants.get(&name) {
                    Some(value) => Word::Written(value.clone()),
                    None if is_constant => Word::Unknown(name),
                    None => Word::Computed,
                }
            }
            _ => Word::Computed,
        };

        Some(word)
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
            Some(Word::Computed) | None => {}
        }

        visit::visit_expr_call(self, call);
    }
}
