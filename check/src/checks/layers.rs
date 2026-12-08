//! R-2: dependencies go one way between the layers (decision X-5).

use crate::checks::dependency_finding;
use crate::context::Context;
use crate::report::{Finding, ToolError};

const RULE: u16 = 2;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for (layer, package) in context.members() {
        for dependency in &package.dependencies {
            let Some(path) = dependency.path.as_deref() else {
                continue;
            };
            let Some(other_layer) = context.repository.layer_of(path) else {
                continue;
            };
            if layer.may_depend_on(other_layer) {
                continue;
            }

            let problem = format!(
                "`{}`, {}, takes `{}`, {}, as a {} dependency",
                package.name,
                layer.name(),
                dependency.name,
                other_layer.name(),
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

    Ok(findings)
}
