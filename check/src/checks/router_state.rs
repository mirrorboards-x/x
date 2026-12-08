//! R-11: a router keeps no state and no `unsafe` code (decision X-8): no `static`, `static mut`,
//! `thread_local!` or `unsafe` in its sources, the bodies of macro calls included (e.g. a
//! `lazy_static! { static ref … }`); and every crate of the framework, the routers and the port
//! implementations forbids `unsafe_code`, by the workspace's lint or by `#![forbid(unsafe_code)]`
//! in each of its roots.
//!
//! The check reads every file a router compiles, so a router compiles only the `.rs` files of
//! its fixed places (`src/`, `tests/`, `examples/`, `benches/` and `build.rs`): it has no
//! `include!`, `include_str!` or `include_bytes!`, no `#[path]` (also under `cfg_attr` and in
//! a macro's body) and no target or build script of its manifest at another path. A file pulled
//! in any of these ways would compile unread.

use std::path::Path;

use proc_macro2::TokenTree;
use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::Layer;
use crate::report::{Finding, ToolError};
use crate::repository::{crate_rust_files, read_text, rust_files_under};
use crate::rust_source::{line_of, parse_rust_file, token_keywords};

const RULE: u16 = 11;

const UNSAFE_CODE: &str = "unsafe_code";

/// The attribute that compiles a module from another path.
const PATH_ATTRIBUTE: &str = "path";

/// The tables of a manifest's targets, each of which may name its root's path.
const TARGET_TABLES: &[&str] = &["lib", "bin", "test", "example", "bench"];

/// The build script of a router, its only one.
const BUILD_SCRIPT: &str = "build.rs";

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

        let manifest_path = router.join("Cargo.toml");
        for what in paths_elsewhere(&parse_manifest(&manifest_path)?) {
            findings.push(Finding::new(
                RULE,
                context.display(&manifest_path),
                None,
                format!("a router compiles {what}"),
            ));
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

/// What a router's manifest compiles from a path of its own choosing: a target's root at
/// `path`, or a build script other than `build.rs`.
fn paths_elsewhere(manifest: &toml::Table) -> Vec<String> {
    let mut found = Vec::new();

    for table in TARGET_TABLES {
        let targets: Vec<&toml::Value> = match manifest.get(*table) {
            Some(toml::Value::Array(targets)) => targets.iter().collect(),
            Some(target) => vec![target],
            None => Vec::new(),
        };
        for target in targets {
            if let Some(path) = target.get("path").and_then(toml::Value::as_str) {
                found.push(format!("the `[{table}]` target at its own `path` {path:?}"));
            }
        }
    }

    let build = manifest
        .get("package")
        .and_then(|package| package.get("build"));
    match build {
        None => {}
        Some(toml::Value::String(script)) if script == BUILD_SCRIPT => {}
        Some(other) => found.push(format!(
            "the build script {other} instead of `{BUILD_SCRIPT}`"
        )),
    }

    found
}

/// Whether an attribute's path and its tokens compile a module from another path: `#[path =
/// …]`, or `path = …` in a `cfg_attr`.
fn names_another_path(name: &syn::Path, tokens: &proc_macro2::TokenStream) -> bool {
    name.is_ident(PATH_ATTRIBUTE) || (name.is_ident("cfg_attr") && sets_path(tokens.clone()))
}

/// Whether `tokens` hold `path` followed by `=`, at any depth.
fn sets_path(tokens: proc_macro2::TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();

    trees.iter().enumerate().any(|(index, tree)| match tree {
        TokenTree::Group(group) => sets_path(group.stream()),
        TokenTree::Ident(ident) => {
            ident == PATH_ATTRIBUTE
                && matches!(trees.get(index + 1), Some(TokenTree::Punct(punct)) if punct.as_char() == '=')
        }
        _ => false,
    })
}

/// The includes and attributes with another path in the tokens of a macro's body, e.g. a
/// `macro_rules!` that expands to `include!(…)` or `#[path = …] mod …;`, with their lines.
fn other_files_in_tokens(tokens: proc_macro2::TokenStream, found: &mut Vec<(usize, &'static str)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();

    for (index, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Group(group) => {
                let is_attribute = group.delimiter() == proc_macro2::Delimiter::Bracket
                    && matches!(index.checked_sub(1).and_then(|before| trees.get(before)), Some(TokenTree::Punct(punct)) if punct.as_char() == '#');
                let named = group.stream().into_iter().next();
                let is_path_attribute = matches!(&named, Some(TokenTree::Ident(ident)) if ident == PATH_ATTRIBUTE)
                    || (matches!(&named, Some(TokenTree::Ident(ident)) if ident == "cfg_attr")
                        && sets_path(group.stream()));
                if is_attribute && is_path_attribute {
                    found.push((line_of(group.span()), "a `#[path]` inside a macro call"));
                } else {
                    other_files_in_tokens(group.stream(), found);
                }
            }
            TokenTree::Ident(ident) => {
                let word = ident.to_string();
                let is_called = matches!(trees.get(index + 1), Some(TokenTree::Punct(punct)) if punct.as_char() == '!');
                if is_called && let Some(include) = include_named(&word) {
                    found.push((line_of(ident.span()), include));
                }
            }
            _ => {}
        }
    }
}

/// The finding of the include macro `word`, `None` for any other word.
fn include_named(word: &str) -> Option<&'static str> {
    match word {
        "include" => Some("an `include!`"),
        "include_str" => Some("an `include_str!`"),
        "include_bytes" => Some("an `include_bytes!`"),
        _ => None,
    }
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
        if let Some(name) = invocation.path.segments.last()
            && let Some(include) = include_named(&name.ident.to_string())
        {
            self.found.push((line_of(name.ident.span()), include));
        }
        other_files_in_tokens(invocation.tokens.clone(), &mut self.found);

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

    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        let tokens = match &attribute.meta {
            syn::Meta::Path(_) => proc_macro2::TokenStream::new(),
            syn::Meta::List(list) => list.tokens.clone(),
            syn::Meta::NameValue(_) => proc_macro2::TokenStream::new(),
        };
        if names_another_path(attribute.path(), &tokens) {
            self.found
                .push((line_of(attribute.pound_token.span), "a `#[path]`"));
        }

        visit::visit_attribute(self, attribute);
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
