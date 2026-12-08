//! R-11: a router keeps no state and no `unsafe` code (decision X-8): no `static`, `static mut`,
//! `thread_local!` or `unsafe` in its sources, the bodies of macro calls included (e.g. a
//! `lazy_static! { static ref … }`); and every crate of the framework, the routers and the port
//! implementations forbids `unsafe_code`, by the workspace's lint or by `#![forbid(unsafe_code)]`
//! in each of its roots.

use std::path::Path;

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::Layer;
use crate::report::{Finding, ToolError};
use crate::repository::{crate_rust_files, read_text, rust_files_under};
use crate::rust_source::{line_of, parse_rust_file, token_keywords};

const RULE: u16 = 11;

const UNSAFE_CODE: &str = "unsafe_code";

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for router in context.crates_of(Layer::Routers)? {
        for path in crate_rust_files(&router)? {
            let file = parse_rust_file(&path)?;
            let mut state = State::default();
            state.visit_file(&file.syntax);

            for (line, what) in state.found {
                findings.push(Finding::new(
                    RULE,
                    context.display(&path),
                    Some(line),
                    format!("a router has {what}"),
                ));
            }
        }
    }

    let workspace_forbids = workspace_forbids_unsafe_code(context.root())?;
    for layer in [Layer::Framework, Layer::Routers, Layer::Ports] {
        for crate_directory in context.crates_of(layer)? {
            if workspace_forbids && takes_workspace_lints(&crate_directory)? {
                continue;
            }

            for root in crate_roots(&crate_directory)? {
                let file = parse_rust_file(&root)?;
                if !forbids_unsafe_code(&file.syntax) {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&root),
                        None,
                        "the crate does not forbid `unsafe_code`".to_owned(),
                    ));
                }
            }
        }
    }

    Ok(findings)
}

/// `[workspace.lints.rust] unsafe_code = "forbid"` in the root's manifest.
fn workspace_forbids_unsafe_code(root: &Path) -> Result<bool, ToolError> {
    let manifest = parse_manifest(&root.join("Cargo.toml"))?;
    let level = manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("lints"))
        .and_then(|lints| lints.get("rust"))
        .and_then(|rust| rust.get(UNSAFE_CODE));

    let is_forbid = match level {
        Some(toml::Value::String(level)) => level == "forbid",
        Some(toml::Value::Table(table)) => {
            table.get("level").and_then(toml::Value::as_str) == Some("forbid")
        }
        _ => false,
    };

    Ok(is_forbid)
}

/// `[lints] workspace = true` in a crate's manifest.
fn takes_workspace_lints(crate_directory: &Path) -> Result<bool, ToolError> {
    let manifest = parse_manifest(&crate_directory.join("Cargo.toml"))?;

    Ok(manifest
        .get("lints")
        .and_then(|lints| lints.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true))
}

pub fn parse_manifest(path: &Path) -> Result<toml::Table, ToolError> {
    read_text(path)?
        .parse()
        .map_err(|error| ToolError(format!("cannot parse {}: {error}", path.display())))
}

/// The roots of a crate's targets in `src/`: `lib.rs`, `main.rs` and every `bin/*.rs`.
fn crate_roots(crate_directory: &Path) -> Result<Vec<std::path::PathBuf>, ToolError> {
    let sources = crate_directory.join("src");
    let mut roots: Vec<_> = ["lib.rs", "main.rs"]
        .iter()
        .map(|name| sources.join(name))
        .filter(|path| path.is_file())
        .collect();
    roots.extend(rust_files_under(&sources.join("bin"))?);

    Ok(roots)
}

/// `#![forbid(unsafe_code)]` among the file's inner attributes.
fn forbids_unsafe_code(file: &syn::File) -> bool {
    file.attrs.iter().any(|attribute| {
        let syn::Meta::List(list) = &attribute.meta else {
            return false;
        };

        list.path.is_ident("forbid")
            && list
                .tokens
                .to_string()
                .split(',')
                .any(|lint| lint.trim() == UNSAFE_CODE)
    })
}

/// The state and `unsafe` code of a file.
#[derive(Default)]
struct State {
    found: Vec<(usize, &'static str)>,
}

impl<'ast> Visit<'ast> for State {
    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        let what = match item.mutability {
            syn::StaticMutability::Mut(_) => "a `static mut`",
            _ => "a `static`",
        };
        self.found.push((line_of(item.static_token.span), what));

        visit::visit_item_static(self, item);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if let Some(name) = invocation.path.segments.last()
            && name.ident == "thread_local"
        {
            self.found
                .push((line_of(name.ident.span()), "a `thread_local!`"));
        }

        for (line, keyword) in token_keywords(&invocation.tokens, &["static", "unsafe"]) {
            let what = if keyword == "static" {
                "a `static` inside a macro call"
            } else {
                "`unsafe` inside a macro call"
            };
            self.found.push((line, what));
        }

        visit::visit_macro(self, invocation);
    }

    fn visit_expr_unsafe(&mut self, block: &'ast syn::ExprUnsafe) {
        self.found
            .push((line_of(block.unsafe_token.span), "an `unsafe` block"));

        visit::visit_expr_unsafe(self, block);
    }

    fn visit_signature(&mut self, signature: &'ast syn::Signature) {
        if let Some(token) = signature.unsafety {
            self.found.push((line_of(token.span), "an `unsafe fn`"));
        }

        visit::visit_signature(self, signature);
    }

    fn visit_item_impl(&mut self, implementation: &'ast syn::ItemImpl) {
        if let Some(token) = implementation.unsafety {
            self.found.push((line_of(token.span), "an `unsafe impl`"));
        }

        visit::visit_item_impl(self, implementation);
    }

    fn visit_item_trait(&mut self, declared: &'ast syn::ItemTrait) {
        if let Some(token) = declared.unsafety {
            self.found.push((line_of(token.span), "an `unsafe trait`"));
        }

        visit::visit_item_trait(self, declared);
    }

    fn visit_item_foreign_mod(&mut self, block: &'ast syn::ItemForeignMod) {
        self.found
            .push((line_of(block.abi.extern_token.span), "an `extern` block"));

        visit::visit_item_foreign_mod(self, block);
    }
}
