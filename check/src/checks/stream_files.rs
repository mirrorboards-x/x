//! R-23: the file of a stream (`src/routes/<groups…>/_stream/<name>.rs`) has its four types,
//! `Request`, `Item`, `Response` and `Error`, and its ports by what it does (decisions X-33 and
//! X-7): a stream with a plan, that is, with a query of the same groups and name, changes and
//! takes the router's command ports, and one without a plan reads and takes its reading ports.
//! Korea's build and its handler types refuse the same things when the router is built; this
//! rule names them before the build, at the file.

use std::path::Path;

use crate::checks::router_list::router_ports;
use crate::context::Context;
use crate::lists::Layer;
use crate::report::{Finding, ToolError};
use crate::repository::{file_name, rust_files_under};
use crate::rust_source::{line_of, parse_rust_file, type_name};

const RULE: u16 = 23;

/// The four types of a stream's file.
const TYPES: &[&str] = &["Request", "Item", "Response", "Error"];

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for router in context.crates_of(Layer::Routers)? {
        let routes = router.join("src/routes");
        let (reading, command) = router_ports(&router)?;

        for file in rust_files_under(&routes)? {
            let Some(directory) = file.parent() else {
                continue;
            };
            if file_name(directory) != "_stream" {
                continue;
            }

            check_stream(
                context,
                &file,
                directory,
                (&reading, &command),
                &mut findings,
            )?;
        }
    }

    Ok(findings)
}

fn check_stream(
    context: &Context,
    file: &Path,
    directory: &Path,
    (reading, command): (&Option<String>, &Option<String>),
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    let source = parse_rust_file(file)?;
    let defined = defined_names(&source.syntax);

    for name in TYPES {
        if !defined.iter().any(|defined| defined == name) {
            findings.push(
                Finding::new(
                    RULE,
                    context.display(file),
                    None,
                    format!("the stream's file has no `{name}`"),
                )
                .with_fix(format!(
                    "declare `{name}` in the file, or re-export it from the plan's file"
                )),
            );
        }
    }

    let has_a_plan = directory
        .parent()
        .map(|groups| groups.join("_query").join(file_name(file)))
        .is_some_and(|plan| plan.is_file());
    let (needed, what) = if has_a_plan {
        (
            command,
            "command ports, because a query of the same name is its plan",
        )
    } else {
        (reading, "reading ports, because it has no plan")
    };

    let Some(handler) = source.syntax.items.iter().find_map(|item| match item {
        syn::Item::Fn(function) if function.sig.ident == "handler" => Some(function),
        _ => None,
    }) else {
        findings.push(Finding::new(
            RULE,
            context.display(file),
            None,
            "the stream's file has no `handler`".to_owned(),
        ));

        return Ok(());
    };

    let ports = handler
        .sig
        .inputs
        .iter()
        .nth(1)
        .and_then(|argument| match argument {
            syn::FnArg::Typed(typed) => type_name(&typed.ty),
            syn::FnArg::Receiver(_) => None,
        });
    if ports != *needed {
        findings.push(
            Finding::new(
                RULE,
                context.display(file),
                Some(line_of(handler.sig.ident.span())),
                format!(
                    "the stream's handler takes `{}` and the stream needs {what} (`{}`)",
                    ports.as_deref().unwrap_or("no ports"),
                    needed.as_deref().unwrap_or("none declared")
                ),
            )
            .with_fix(
                "take the router's command ports for a stream with a plan and its reading ports \
                 for one without",
            ),
        );
    }

    Ok(())
}

/// The names a file defines or imports at its top: structs, enums, aliases and the last names of
/// its `use` items, renames resolved.
fn defined_names(file: &syn::File) -> Vec<String> {
    let mut names = Vec::new();

    for item in &file.items {
        match item {
            syn::Item::Struct(declared) => names.push(declared.ident.to_string()),
            syn::Item::Enum(declared) => names.push(declared.ident.to_string()),
            syn::Item::Type(declared) => names.push(declared.ident.to_string()),
            syn::Item::Use(import) => names_of_use(&import.tree, &mut names),
            _ => {}
        }
    }

    names
}

fn names_of_use(tree: &syn::UseTree, names: &mut Vec<String>) {
    match tree {
        syn::UseTree::Path(path) => names_of_use(&path.tree, names),
        syn::UseTree::Name(name) => names.push(name.ident.to_string()),
        syn::UseTree::Rename(rename) => names.push(rename.rename.to_string()),
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                names_of_use(tree, names);
            }
        }
        syn::UseTree::Glob(_) => {}
    }
}
