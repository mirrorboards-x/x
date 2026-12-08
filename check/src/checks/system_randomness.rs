//! R-21: the framework and the routers take no randomness of the system (decision X-8): no
//! dependency of theirs, of any kind, is a crate of `SYSTEM_RANDOMNESS_CRATES`, or `rand_core`
//! with a feature that reads the system's randomness, asked by the dependency or by a feature of
//! the crate (`rand_core/getrandom`).

use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::{
    CLIPPY_LAYERS, RANDOMNESS_CORE, RANDOMNESS_CORE_SYSTEM_FEATURES, SYSTEM_RANDOMNESS_CRATES,
};
use crate::report::{Finding, ToolError};

const RULE: u16 = 21;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for layer in CLIPPY_LAYERS {
        for package in context.members_of(*layer) {
            for dependency in &package.dependencies {
                let name = dependency.name.as_str();
                let key = dependency.key();

                let problem = if SYSTEM_RANDOMNESS_CRATES.contains(&name) {
                    Some(format!(
                        "`{}`, {}, takes `{name}`, the system's randomness, as a {} dependency",
                        package.name,
                        layer.name(),
                        dependency.kind.name()
                    ))
                } else if name == RANDOMNESS_CORE {
                    let asked_by_the_crate = package.features.values().flatten().any(|entry| {
                        entry.split_once('/').is_some_and(|(of, feature)| {
                            of.trim_end_matches('?') == key
                                && RANDOMNESS_CORE_SYSTEM_FEATURES.contains(&feature)
                        })
                    });
                    let asked_by_the_dependency = dependency
                        .features
                        .iter()
                        .any(|feature| RANDOMNESS_CORE_SYSTEM_FEATURES.contains(&feature.as_str()));

                    (asked_by_the_crate || asked_by_the_dependency).then(|| {
                        format!(
                            "`{}`, {}, takes `{name}` with the system's randomness (`{}`)",
                            package.name,
                            layer.name(),
                            RANDOMNESS_CORE_SYSTEM_FEATURES.join("` or `")
                        )
                    })
                } else {
                    None
                };

                if let Some(problem) = problem {
                    findings.push(dependency_finding(context, RULE, package, key, problem)?);
                }
            }
        }
    }

    Ok(findings)
}
