//! R-18: the chain's types come only from aura-chain-sdk (decisions X-9 and X-22): no crate of x
//! takes a generator of protobuf types, a gRPC client or another Cosmos SDK, and the repository
//! holds no `.proto` file. What aura-chain-sdk itself builds with is its own.

use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::CHAIN_TYPE_CRATES;
use crate::report::{Finding, ToolError};
use crate::repository::files_under;

const RULE: u16 = 18;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for (_, package) in context.members() {
        for dependency in &package.dependencies {
            if !CHAIN_TYPE_CRATES.contains(&dependency.name.as_str()) {
                continue;
            }

            let problem = format!(
                "`{}` takes `{}` as a {} dependency",
                package.name,
                dependency.name,
                dependency.kind.name()
            );
            findings.push(dependency_finding(
                context,
                RULE,
                package,
                &dependency.name,
                problem,
            )?);
        }
    }

    for file in files_under(context.root(), ".proto")? {
        findings.push(Finding::new(
            RULE,
            context.display(&file),
            None,
            "the repository holds a `.proto` file".to_owned(),
        ));
    }

    Ok(findings)
}
