//! The checks of this tool, one module per rule. Each reads the repository through the
//! [`Context`](crate::context::Context) and gives its findings; none writes.

pub mod call_flow;
pub mod chain_types;
pub mod clippy_lists;
pub mod conformance;
pub mod examples;
pub mod flutter_vault;
pub mod layers;
pub mod layout;
pub mod port_interfaces;
pub mod release;
pub mod release_pins;
pub mod request_fields;
pub mod router_dependencies;
pub mod router_list;
pub mod router_state;
pub mod rule_list;
pub mod stream_files;
pub mod system_randomness;
pub mod terminal_commands;
pub mod test_list;

use crate::cargo_graph::{Dependency, DependencyKind, Package};
use crate::context::Context;
use crate::report::{Finding, ToolError};
use crate::repository::{manifest_line_of_dependency, manifest_line_of_dependency_in, read_text};

/// A finding at the line where `package`'s manifest declares `dependency` in its own table (its
/// kind and target), not at the first line that names the same crate.
pub fn declared_dependency_finding(
    context: &Context,
    rule: u16,
    package: &Package,
    dependency: &Dependency,
    problem: String,
) -> Result<Finding, ToolError> {
    let manifest = read_text(&package.manifest_path)?;
    let section = match dependency.kind {
        DependencyKind::Normal => "dependencies",
        DependencyKind::Development => "dev-dependencies",
        DependencyKind::Build => "build-dependencies",
    };
    let line = manifest_line_of_dependency_in(
        &manifest,
        dependency.key(),
        section,
        dependency.target.as_deref(),
    )
    .or_else(|| manifest_line_of_dependency(&manifest, dependency.key()));

    Ok(Finding::new(
        rule,
        context.display(&package.manifest_path),
        line,
        problem,
    ))
}

/// A finding at the line of a manifest that declares the dependency `name`.
pub fn dependency_finding(
    context: &Context,
    rule: u16,
    package: &Package,
    name: &str,
    problem: String,
) -> Result<Finding, ToolError> {
    let manifest = read_text(&package.manifest_path)?;

    Ok(Finding::new(
        rule,
        context.display(&package.manifest_path),
        manifest_line_of_dependency(&manifest, name),
        problem,
    ))
}
