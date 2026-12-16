//! R-3: a router depends only on the framework's x-core and x-ports, Korea, aura-chain-sdk and
//! the short list of crates without surroundings; its tests also on the call flow, the
//! substitute ports and the scenarios (decisions X-5 and X-8). The router of a module takes also
//! the crates its module gives, and no other crate of x does, of any dependency kind (`s3`:
//! `xs3-format`, `xs3-client`); the module's test crates (`s3`: `xs3-client-front`,
//! `xs3-server-front`, `xs3-server-memory`) only as development dependencies of that router. The
//! test router of the framework depends as a router does.

use crate::cargo_graph::DependencyKind;
use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::{
    FIXTURE_ROUTER_CRATE, Layer, ROUTER_BUILD_DEPENDENCIES, ROUTER_DEPENDENCIES,
    ROUTER_MODULE_DEPENDENCIES, ROUTER_MODULE_TEST_DEPENDENCIES, ROUTER_TEST_DEPENDENCIES,
    module_dependencies, module_test_dependencies, router_crate,
};
use crate::report::{Finding, ToolError};

const RULE: u16 = 3;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let routers = context.members_of(Layer::Routers);
    let test_router = context
        .members_of(Layer::Framework)
        .into_iter()
        .filter(|package| package.name == FIXTURE_ROUTER_CRATE);

    for package in routers.into_iter().chain(test_router) {
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            let is_module_crate = module_dependencies(&package.name).contains(&name);
            let is_module_test_crate = module_test_dependencies(&package.name).contains(&name);
            let is_allowed = match dependency.kind {
                DependencyKind::Normal => ROUTER_DEPENDENCIES.contains(&name) || is_module_crate,
                DependencyKind::Build => ROUTER_BUILD_DEPENDENCIES.contains(&name),
                DependencyKind::Development => {
                    ROUTER_DEPENDENCIES.contains(&name)
                        || ROUTER_TEST_DEPENDENCIES.contains(&name)
                        || is_module_crate
                        || is_module_test_crate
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

    // The module's crates belong to its router alone: no other member, whatever its layer, takes
    // them. The routers and the test router are judged above.
    for (layer, package) in context.members() {
        if layer == Layer::Routers || package.name == FIXTURE_ROUTER_CRATE {
            continue;
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            let Some((scope, _)) = ROUTER_MODULE_DEPENDENCIES
                .iter()
                .chain(ROUTER_MODULE_TEST_DEPENDENCIES)
                .find(|(_, crates)| crates.contains(&name))
            else {
                continue;
            };

            let problem = format!(
                "`{}`, {}, takes `{name}` as a {} dependency, which only the router `{}` takes",
                package.name,
                layer.name(),
                dependency.kind.name(),
                router_crate(scope)
            );
            findings.push(dependency_finding(context, RULE, package, name, problem)?);
        }
    }

    Ok(findings)
}
