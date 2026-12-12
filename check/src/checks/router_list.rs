//! R-10: the routers come from the closed list `ROUTERS` (decision X-1) and carry the names of
//! the rules: the crate `x-router-<scope>`, the router type `X<Scope>Router` with the namespace
//! `<scope>`, the ports `<Scope>PortsRead` and, for a router with commands, `<Scope>Ports`, and
//! the snapshot `contracts/<scope>.openapi.json` with its `.sha256`. A host takes and mounts only
//! routers of the list.

use std::collections::BTreeMap;
use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::{
    FIXTURE_ROUTER_TYPE, Layer, ROUTER_CRATE_PREFIX, ROUTERS, router_crate, router_type,
    scope_in_type,
};
use crate::report::{Finding, ToolError};
use crate::repository::{crate_rust_files, file_name, sorted_entries};
use crate::rust_source::{line_of, parse_rust_file, type_name};

const RULE: u16 = 10;

/// The method of the call flow that mounts a router: `flow.mount::<XChainRouter>()`.
const MOUNT: &str = "mount";

/// The snapshot files of a router's scope.
fn snapshots(scope: &str) -> [String; 2] {
    [
        format!("{scope}.openapi.json"),
        format!("{scope}.openapi.sha256"),
    ]
}

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let routers_directory = context.repository.layer_directory(Layer::Routers);
    let routers = context.crates_of(Layer::Routers)?;

    for router in &routers {
        let directory_name = file_name(router);
        let scope = directory_name
            .strip_prefix(ROUTER_CRATE_PREFIX)
            .filter(|scope| ROUTERS.contains(scope));

        let Some(scope) = scope else {
            findings.push(Finding::new(
                RULE,
                context.display(router),
                None,
                format!("`{directory_name}` is no router of the list"),
            ));
            continue;
        };

        check_names(context, router, scope, &mut findings)?;
    }

    for scope in ROUTERS {
        let crate_name = router_crate(scope);
        if !routers.iter().any(|router| file_name(router) == crate_name) {
            findings.push(
                Finding::new(
                    RULE,
                    context.display(&routers_directory.join(&crate_name)),
                    None,
                    format!("the router `{scope}` of the list has no crate"),
                )
                .with_fix(
                    "write the router, or take its scope out of ROUTERS in check/src/lists.rs",
                ),
            );
        }
    }

    check_snapshots(context, &mut findings)?;
    check_hosts(context, &mut findings)?;

    Ok(findings)
}

/// The package, the router's declaration and its ports carry the scope's names.
fn check_names(
    context: &Context,
    router: &Path,
    scope: &str,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    let crate_name = router_crate(scope);
    let manifest = router.join("Cargo.toml");
    let package = context
        .workspace
        .packages
        .iter()
        .find(|package| package.manifest_path == manifest);
    if let Some(package) = package
        && package.name != crate_name
    {
        findings.push(Finding::new(
            RULE,
            context.display(&manifest),
            None,
            format!("the package of `{crate_name}/` is named `{}`", package.name),
        ));
    }

    let library = router.join("src/lib.rs");
    if !library.is_file() {
        return Ok(());
    }
    let file = parse_rust_file(&library)?;
    let Some((fields, line)) = router_declaration(&file.syntax) else {
        return Ok(());
    };

    let expected_ports_read = format!("{}PortsRead", scope_in_type(scope));
    let expected_ports = format!("{}Ports", scope_in_type(scope));
    let expected = [
        ("router", Some(router_type(scope))),
        ("namespace", Some(format!("\"{scope}\""))),
        ("ports", Some(expected_ports_read.clone())),
        (
            "command_ports",
            fields
                .contains_key("command_ports")
                .then(|| expected_ports.clone()),
        ),
    ];

    for (field, wanted) in expected {
        let Some(wanted) = wanted else {
            continue;
        };
        let given = fields.get(field).map(String::as_str).unwrap_or_default();
        if given != wanted {
            findings.push(Finding::new(
                RULE,
                context.display(&library),
                Some(line),
                format!("the router `{scope}` gives `{field}` as `{given}`, not `{wanted}`"),
            ));
        }
    }

    let ports = router.join("src/ports.rs");
    if ports.is_file() {
        let declared = declared_structs(&parse_rust_file(&ports)?.syntax);
        let mut wanted = vec![expected_ports_read];
        if fields.contains_key("command_ports") {
            wanted.push(expected_ports);
        }

        for name in wanted {
            if !declared.contains(&name) {
                findings.push(Finding::new(
                    RULE,
                    context.display(&ports),
                    None,
                    format!("the router `{scope}` declares no `pub struct {name}`"),
                ));
            }
        }
    }

    Ok(())
}

/// The names of a router's reading ports and command ports as its declaration gives them
/// (`ports:` and `command_ports:`): the last name of each path.
pub fn router_ports(router: &Path) -> Result<(Option<String>, Option<String>), ToolError> {
    let library = router.join("src/lib.rs");
    if !library.is_file() {
        return Ok((None, None));
    }
    let file = parse_rust_file(&library)?;
    let fields = router_declaration(&file.syntax)
        .map(|(fields, _)| fields)
        .unwrap_or_default();

    Ok((
        fields.get("ports").cloned(),
        fields.get("command_ports").cloned(),
    ))
}

/// The fields of `neutral_router! { name: value, … }`, each value as the last name of a path or
/// a literal, and the macro's line.
fn router_declaration(file: &syn::File) -> Option<(BTreeMap<String, String>, usize)> {
    file.items.iter().find_map(|item| {
        let syn::Item::Macro(invocation) = item else {
            return None;
        };
        let name = invocation.mac.path.segments.last()?;
        if name.ident != "neutral_router" {
            return None;
        }

        Some((
            macro_fields(&invocation.mac.tokens),
            line_of(name.ident.span()),
        ))
    })
}

fn macro_fields(tokens: &TokenStream) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let mut index = 0;

    while index + 1 < trees.len() {
        let is_field = matches!(&trees[index], TokenTree::Ident(_))
            && matches!(&trees[index + 1], TokenTree::Punct(punct) if punct.as_char() == ':')
            && !matches!(trees.get(index + 2), Some(TokenTree::Punct(punct)) if punct.as_char() == ':');
        if !is_field {
            index += 1;
            continue;
        }

        let name = trees[index].to_string();
        let mut value = String::new();
        index += 2;
        while index < trees.len() {
            match &trees[index] {
                TokenTree::Punct(punct) if punct.as_char() == ',' => break,
                TokenTree::Ident(ident) => value = ident.to_string(),
                TokenTree::Literal(literal) => value = literal.to_string(),
                _ => {}
            }
            index += 1;
        }

        fields.insert(name, value);
        index += 1;
    }

    fields
}

fn declared_structs(file: &syn::File) -> Vec<String> {
    file.items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Struct(declared) if matches!(declared.vis, syn::Visibility::Public(_)) => {
                Some(declared.ident.to_string())
            }
            _ => None,
        })
        .collect()
}

/// `contracts/` holds the snapshot of every router of the list and nothing else.
fn check_snapshots(context: &Context, findings: &mut Vec<Finding>) -> Result<(), ToolError> {
    let contracts = context.root().join("contracts");
    let expected: Vec<String> = ROUTERS.iter().flat_map(|scope| snapshots(scope)).collect();

    let present: Vec<String> = if contracts.is_dir() {
        sorted_entries(&contracts)?
            .iter()
            .map(|entry| file_name(entry))
            .collect()
    } else {
        Vec::new()
    };

    for name in &present {
        if !expected.contains(name) {
            findings.push(Finding::new(
                RULE,
                context.display(&contracts.join(name)),
                None,
                "the snapshot belongs to no router of the list".to_owned(),
            ));
        }
    }
    for name in &expected {
        if !present.contains(name) {
            findings.push(Finding::new(
                RULE,
                context.display(&contracts.join(name)),
                None,
                "a router of the list has no snapshot".to_owned(),
            ).with_fix("write the snapshot with UPDATE_KOREA_CONTRACT_SNAPSHOT=1 cargo test -p x-router-<scope>"));
        }
    }

    Ok(())
}

/// A host takes only routers of the list and mounts only their types. The test router of the
/// framework (decision X-5, test T-26) is no router of the list: a host mounts it in its tests
/// only, and takes it as a development dependency only, which R-14 sees, the crate being a test
/// crate.
fn check_hosts(context: &Context, findings: &mut Vec<Finding>) -> Result<(), ToolError> {
    let listed_crates: Vec<String> = ROUTERS.iter().map(|scope| router_crate(scope)).collect();
    let listed_types: Vec<String> = ROUTERS.iter().map(|scope| router_type(scope)).collect();

    for host in context.members_of(Layer::Hosts) {
        for dependency in &host.dependencies {
            let is_a_router = dependency.name.starts_with(ROUTER_CRATE_PREFIX);
            if is_a_router && !listed_crates.contains(&dependency.name) {
                let problem = format!(
                    "the host `{}` takes `{}`, no router of the list",
                    host.name, dependency.name
                );
                findings.push(dependency_finding(
                    context,
                    RULE,
                    host,
                    &dependency.name,
                    problem,
                )?);
            }
        }
    }

    for host in context.crates_of(Layer::Hosts)? {
        for path in crate_rust_files(&host)? {
            let file = parse_rust_file(&path)?;
            let mut mounts = Mounts::default();
            mounts.visit_file(&file.syntax);

            let in_a_test = path
                .strip_prefix(&host)
                .is_ok_and(|inside| inside.starts_with("tests"));

            for (mounted, line) in mounts.found {
                let is_the_test_router = mounted == FIXTURE_ROUTER_TYPE && in_a_test;
                if !listed_types.contains(&mounted) && !is_the_test_router {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(line),
                        format!("the host mounts `{mounted}`, no router of the list"),
                    ));
                }
            }
        }
    }

    Ok(())
}

/// Every `.mount::<Type>()` of a file, by the type's name.
#[derive(Default)]
struct Mounts {
    found: Vec<(String, usize)>,
}

impl<'ast> Visit<'ast> for Mounts {
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        if call.method == MOUNT {
            for argument in call.turbofish.iter().flat_map(|turbofish| &turbofish.args) {
                if let syn::GenericArgument::Type(mounted) = argument
                    && let Some(name) = type_name(mounted)
                {
                    self.found.push((name, line_of(call.method.span())));
                }
            }
        }

        visit::visit_expr_method_call(self, call);
    }
}
