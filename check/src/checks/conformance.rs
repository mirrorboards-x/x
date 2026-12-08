//! R-13: every implementation of a simple port has a test that runs the port's conformance suite
//! on it (decisions X-6 and X-18). An implementation is an `impl` of a port trait of the list
//! in the sources of any crate of the framework, the port implementations or the hosts; its test
//! is a file in the same crate's `tests/` that names the implementing type and calls
//! `check_<port>`.

use std::collections::BTreeSet;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{Layer, port_of_trait};
use crate::report::{Finding, ToolError};
use crate::repository::rust_files_under;
use crate::rust_source::{parse_rust_file, trait_implementations};

const RULE: u16 = 13;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for layer in [Layer::Framework, Layer::Ports, Layer::Hosts] {
        for crate_directory in context.crates_of(layer)? {
            let mut tests = Vec::new();
            for path in rust_files_under(&crate_directory.join("tests"))? {
                let file = parse_rust_file(&path)?;
                let mut names = Names::default();
                names.visit_file(&file.syntax);
                tests.push(names);
            }

            let mut reported = BTreeSet::new();
            for path in rust_files_under(&crate_directory.join("src"))? {
                let file = parse_rust_file(&path)?;
                for implementation in trait_implementations(&file.syntax) {
                    let Some(port) = port_of_trait(&implementation.trait_name) else {
                        continue;
                    };

                    let is_tested = tests.iter().any(|names| {
                        names.idents.contains(&implementation.type_name)
                            && names.calls.contains(port.suite)
                    });
                    let is_new = reported.insert((implementation.type_name.clone(), port.suite));
                    if is_tested || !is_new {
                        continue;
                    }

                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(implementation.line),
                        format!(
                            "`{}` implements `{}`, and no test of the crate runs `{}` on it",
                            implementation.type_name, implementation.trait_name, port.suite
                        ),
                    ));
                }
            }
        }
    }

    Ok(findings)
}

/// The names a test file uses and the functions it calls.
#[derive(Default)]
struct Names {
    idents: BTreeSet<String>,
    calls: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for Names {
    fn visit_ident(&mut self, ident: &'ast proc_macro2::Ident) {
        self.idents.insert(ident.to_string());
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref()
            && let Some(last) = path.path.segments.last()
        {
            self.calls.insert(last.ident.to_string());
        }

        visit::visit_expr_call(self, call);
    }

    /// A macro's tokens are no syntax tree: a name is an ident, and a call an ident before
    /// parentheses, e.g. `assert!(check_clock(&SystemClock))`.
    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        self.read_tokens(invocation.tokens.clone());

        visit::visit_macro(self, invocation);
    }
}

impl Names {
    fn read_tokens(&mut self, tokens: TokenStream) {
        let mut previous_ident = None;

        for tree in tokens {
            match tree {
                TokenTree::Ident(ident) => {
                    self.idents.insert(ident.to_string());
                    previous_ident = Some(ident.to_string());
                    continue;
                }
                TokenTree::Group(group) => {
                    if let Some(name) = previous_ident.take()
                        && group.delimiter() == Delimiter::Parenthesis
                    {
                        self.calls.insert(name);
                    }
                    self.read_tokens(group.stream());
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
            previous_ident = None;
        }
    }
}
