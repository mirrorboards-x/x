//! R-21: the framework and the routers take no randomness of the system (decision X-8): no
//! dependency of theirs, of any kind, is a crate of `SYSTEM_RANDOMNESS_CRATES`, or `rand_core`
//! with a feature that reads the system's randomness, asked by the dependency or by a feature of
//! the crate (`rand_core/getrandom`); and the normal build of each of them, with every feature
//! on, reaches none of them through the members of x either, as R-24 walks the Flutter host's,
//! nor builds `rand_core` with such a feature that a member asked for.

use crate::cargo_graph::{Dependency, Package, every_feature};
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
                    asks_system_features(package, dependency).then(|| {
                        format!(
                            "`{}`, {}, takes `{name}` with the system's randomness ({})",
                            package.name,
                            layer.name(),
                            system_features_named()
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

    for layer in CLIPPY_LAYERS {
        for package in context.members_of(*layer) {
            findings.extend(reached_through_members(context, package, layer.name())?);
        }
    }

    Ok(findings)
}

/// What the normal build of `package` with every feature reaches of the system's randomness
/// through the members of x: a crate of the list below the package's own dependencies, and
/// `rand_core` with a system feature that a member's request turned on for the build.
fn reached_through_members(
    context: &Context,
    package: &Package,
    layer: &str,
) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for built in context
        .workspace
        .normal_build(package, &every_feature(package))
    {
        let problem = if SYSTEM_RANDOMNESS_CRATES.contains(&built.name.as_str()) {
            // A direct dependency is the finding of the pass above.
            (built.chain.len() > 2).then(|| {
                format!(
                    "`{}`, {layer}, reaches `{}`, the system's randomness, through the members \
                     of x ({})",
                    package.name,
                    built.name,
                    built.chain.join(" → ")
                )
            })
        } else if built.name == RANDOMNESS_CORE {
            let requirements: Vec<&str> = built.requirements.iter().map(String::as_str).collect();
            let asked: Vec<&str> = built
                .features
                .iter()
                .map(String::as_str)
                .filter(|feature| reads_system(feature, &requirements))
                .collect();
            let is_taken_with_them_by_the_package = built.chain.len() == 2
                && package.dependencies.iter().any(|dependency| {
                    dependency.name == RANDOMNESS_CORE && asks_system_features(package, dependency)
                });

            (!asked.is_empty() && !is_taken_with_them_by_the_package).then(|| {
                format!(
                    "`{}`, {layer}, builds `{RANDOMNESS_CORE}` with the system's randomness \
                     (`{}`), asked in its build ({})",
                    package.name,
                    asked.join("`, `"),
                    built.chain.join(" → ")
                )
            })
        } else {
            None
        };

        if let Some(problem) = problem {
            findings.push(dependency_finding(
                context,
                RULE,
                package,
                &built.first_key,
                problem,
            )?);
        }
    }

    Ok(findings)
}

/// Whether the feature `feature` of `rand_core`, in a version `requirements` name, reads the
/// system's randomness.
fn reads_system(feature: &str, requirements: &[&str]) -> bool {
    RANDOMNESS_CORE_SYSTEM_FEATURES
        .iter()
        .any(|(system, version)| {
            *system == feature
                && (version.is_empty()
                    || requirements.iter().any(|requirement| {
                        requirement
                            .trim_start_matches(['^', '=', '~', '>', '<', ' '])
                            .starts_with(version)
                    }))
        })
}

/// The features that read the system's randomness, as a finding names them.
fn system_features_named() -> String {
    RANDOMNESS_CORE_SYSTEM_FEATURES
        .iter()
        .map(|(feature, version)| {
            if version.is_empty() {
                format!("`{feature}`")
            } else {
                format!("`{feature}` of {version}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether `package` asks the system's features of its dependency `rand_core`, through the
/// dependency or through a feature of its own.
fn asks_system_features(package: &Package, dependency: &Dependency) -> bool {
    let key = dependency.key();
    let requirements = [dependency.requirement.as_str()];
    let asked_by_the_crate = package.features.values().flatten().any(|entry| {
        entry.split_once('/').is_some_and(|(of, feature)| {
            of.trim_end_matches('?') == key && reads_system(feature, &requirements)
        })
    });
    let asked_by_the_dependency = dependency
        .features
        .iter()
        .any(|feature| reads_system(feature, &requirements));

    asked_by_the_crate || asked_by_the_dependency
}
