//! R-17: only the call flow builds a call context, and a host reaches the operations only through
//! the flow (decision X-14).
//!
//! - No crate but x-flow builds `CallContext` or `CallContextOptions`, by a call of
//!   `CallContext::new` or a struct literal: not in the sources of the framework, and nowhere in a
//!   router, a port implementation or a host, tests included. The framework's own tests may
//!   build one to test a port alone.
//! - A host names nothing of Korea's registry (`KOREA_REGISTRY`) and no route or `handler` of a
//!   router.
//!
//! Both read the bodies of macro calls too: a context built inside `vec![…]` or the registry
//! named inside `assert!(…)` is found like any other.

use std::path::PathBuf;

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{CALL_CONTEXT_TYPES, CALL_FLOW, KOREA_REGISTRY, Layer};
use crate::report::{Finding, ToolError};
use crate::repository::{crate_rust_files, file_name, rust_files_under};
use crate::rust_source::{
    Aliases, line_of, macro_expressions, parse_rust_file, token_paths, used_paths,
};

const RULE: u16 = 17;

/// The module of a router that holds its operations.
const ROUTES: &str = "routes";
/// The function of an operation.
const HANDLER: &str = "handler";
/// A router crate as a path's first segment.
const ROUTER_CRATE_IN_PATHS: &str = "x_router_";

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for path in context_builders_to_read(context)? {
        let file = parse_rust_file(&path)?;
        let mut builds = Builds {
            aliases: Aliases::of(&file.syntax),
            lines: Vec::new(),
        };
        builds.visit_file(&file.syntax);

        for (line, what) in builds.lines {
            findings.push(Finding::new(
                RULE,
                context.display(&path),
                Some(line),
                format!("builds a call context ({what}) outside `{CALL_FLOW}`"),
            ));
        }
    }

    for host in context.crates_of(Layer::Hosts)? {
        for path in crate_rust_files(&host)? {
            let file = parse_rust_file(&path)?;
            for used in used_paths(&file.syntax) {
                let joined = used.joined();
                let names_the_registry = KOREA_REGISTRY.iter().any(|registry| {
                    joined == *registry || joined.starts_with(&format!("{registry}::"))
                }) || joined == "korea_core::neutral::*";
                let names_an_operation = used
                    .segments
                    .first()
                    .is_some_and(|first| first.starts_with(ROUTER_CRATE_IN_PATHS))
                    && used
                        .segments
                        .iter()
                        .any(|segment| segment == ROUTES || segment == HANDLER);

                if names_the_registry || names_an_operation {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(used.line),
                        format!("the host reaches an operation past the call flow: `{joined}`"),
                    ));
                }
            }
        }
    }

    Ok(findings)
}

/// The files where no call context may be built.
fn context_builders_to_read(context: &Context) -> Result<Vec<PathBuf>, ToolError> {
    let mut files = Vec::new();

    for framework_crate in context.crates_of(Layer::Framework)? {
        if file_name(&framework_crate) != CALL_FLOW {
            files.extend(rust_files_under(&framework_crate.join("src"))?);
        }
    }
    for layer in [Layer::Routers, Layer::Ports, Layer::Hosts] {
        for crate_directory in context.crates_of(layer)? {
            files.extend(crate_rust_files(&crate_directory)?);
        }
    }

    Ok(files)
}

/// The places a file builds a call context.
struct Builds {
    aliases: Aliases,
    lines: Vec<(usize, String)>,
}

impl Builds {
    fn names_a_context_type(&self, path: &syn::Path, skip_last: bool) -> Option<String> {
        let resolved = self.aliases.resolve(path);
        let mut segments = resolved.iter().rev();
        if skip_last {
            segments.next();
        }

        let type_name = segments.next()?;
        CALL_CONTEXT_TYPES
            .contains(&type_name.as_str())
            .then(|| type_name.clone())
    }
}

impl<'ast> Visit<'ast> for Builds {
    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        match macro_expressions(invocation) {
            Some(expressions) => {
                for expression in &expressions {
                    self.visit_expr(expression);
                }
            }
            // A body that is no expression: a context type's `new` in it is a build.
            None => {
                for path in token_paths(&invocation.tokens) {
                    let resolved = self
                        .aliases
                        .resolve_segments(&path.segments, path.leading_colon);
                    let mut from_the_end = resolved.iter().rev();
                    let is_new = from_the_end.next().is_some_and(|last| last == "new");
                    if let Some(type_name) = from_the_end.next()
                        && is_new
                        && CALL_CONTEXT_TYPES.contains(&type_name.as_str())
                    {
                        self.lines.push((path.line, format!("`{type_name}::new`")));
                    }
                }
            }
        }

        visit::visit_macro(self, invocation);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(function) = call.func.as_ref() {
            let is_new = function
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "new");
            if is_new && let Some(type_name) = self.names_a_context_type(&function.path, true) {
                let line = line_of(function.path.segments[0].ident.span());
                self.lines.push((line, format!("`{type_name}::new`")));
            }
        }

        visit::visit_expr_call(self, call);
    }

    fn visit_expr_struct(&mut self, literal: &'ast syn::ExprStruct) {
        if let Some(type_name) = self.names_a_context_type(&literal.path, false) {
            let line = line_of(literal.path.segments[0].ident.span());
            self.lines.push((line, format!("a `{type_name}` literal")));
        }

        visit::visit_expr_struct(self, literal);
    }
}
