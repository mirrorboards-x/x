//! R-3: a router depends only on the framework's x-core and x-ports, Korea, aura-chain-sdk and
//! the short list of crates without surroundings; its tests also on the call flow, the
//! substitute ports and the scenarios (decisions X-5 and X-8).

use crate::cargo_graph::DependencyKind;
use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::{
    Layer, ROUTER_BUILD_DEPENDENCIES, ROUTER_DEPENDENCIES, ROUTER_TEST_DEPENDENCIES,
};
use crate::report::{Finding, ToolError};

const RULE: u16 = 3;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for package in context.members_of(Layer::Routers) {
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            let is_allowed = match dependency.kind {
                DependencyKind::Normal => ROUTER_DEPENDENCIES.contains(&name),
                DependencyKind::Build => ROUTER_BUILD_DEPENDENCIES.contains(&name),
                DependencyKind::Development => {
                    ROUTER_DEPENDENCIES.contains(&name) || ROUTER_TEST_DEPENDENCIES.contains(&name)
                }
            };
            if is_allowed {
                continue;
            }

            let problem = format!(
                "the router `{}` takes `{name}` as a {} dependency, which is not on the router's \
                 list",
                package.name,
                dependency.kind.name()
            );
            findings.push(dependency_finding(context, RULE, package, name, problem)?);
        }
    }

    Ok(findings)
}
