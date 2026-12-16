//! R-21: the framework and the routers take no randomness of the system (decision X-8). No
//! normal or development dependency of theirs (a build dependency runs when the program is built,
//! not in it, and a proc-macro in the compiler) is a crate of `SYSTEM_RANDOMNESS_CRATES`, or
//! `rand_core` with a feature that reads the system's randomness, asked by the dependency or by a
//! feature of the crate (`rand_core/getrandom`). And the whole normal build of each of them, with
//! every feature on and for every target, as Cargo resolves it for that crate alone, holds none of
//! them either, whoever brings it in (a member of x, a crate of the mirror, a crate from a
//! registry), nor `rand_core` with such a feature, which includes `std` of the resolved 0.6.x.

use std::collections::{BTreeMap, BTreeSet};

use crate::cargo_graph::{Dependency, DependencyKind, Package, series_of};
use crate::checks::{declared_dependency_finding, dependency_finding};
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
            let (taken, versions_taken_with_them) = takes_directly(context, package, layer.name())?;
            findings.extend(taken);
            findings.extend(reaches_in_the_build(
                context,
                package,
                layer.name(),
                &versions_taken_with_them,
            )?);
        }
    }

    Ok(findings)
}

/// What `package` takes by a normal or development dependency of its own, with the versions of
/// `rand_core` it takes with the system's features: [`reaches_in_the_build`] leaves those out.
fn takes_directly(
    context: &Context,
    package: &Package,
    layer: &str,
) -> Result<(Vec<Finding>, BTreeSet<String>), ToolError> {
    let mut findings = Vec::new();
    let mut versions_taken_with_them = BTreeSet::new();
    // Only `rand_core` needs the version Cargo resolves a dependency to.
    let versions = if package
        .dependencies
        .iter()
        .any(|dependency| dependency.name == RANDOMNESS_CORE)
    {
        context.workspace.resolved_versions(package)?
    } else {
        BTreeMap::new()
    };

    for dependency in &package.dependencies {
        // A build script runs when the program is built, not in it (X-8).
        if dependency.kind == DependencyKind::Build {
            continue;
        }
        let name = dependency.name.as_str();

        let problem = if SYSTEM_RANDOMNESS_CRATES.contains(&name) {
            Some(format!(
                "`{}`, {layer}, takes `{name}`, the system's randomness, as a {} dependency",
                package.name,
                dependency.kind.name()
            ))
        } else if name == RANDOMNESS_CORE {
            // The version this dependency resolves to, by the name it has in the manifest, by its
            // kind and by its target.
            let version = versions.get(&(
                dependency.key().replace('-', "_"),
                dependency.kind,
                dependency.target.clone(),
            ));
            let series = version
                .map(|version| series_of(version))
                .unwrap_or_default();
            let is_asked = asks_system_features(package, dependency, &series);
            // Only a normal dependency is in the normal build, where the version is the same
            // `rand_core` that the build judges.
            if is_asked && dependency.kind == DependencyKind::Normal {
                versions_taken_with_them.extend(version.cloned());
            }
            is_asked.then(|| {
                format!(
                    "`{}`, {layer}, takes `{name}` with the system's randomness ({})",
                    package.name,
                    system_features_named()
                )
            })
        } else {
            None
        };

        if let Some(problem) = problem {
            findings.push(declared_dependency_finding(
                context, RULE, package, dependency, problem,
            )?);
        }
    }

    Ok((findings, versions_taken_with_them))
}

/// What the normal build of `package` with every feature holds of the system's randomness, past
/// its own dependencies, which [`takes_directly`] reports: a crate of the list, and `rand_core`
/// with a system feature that anything in the build turned on.
fn reaches_in_the_build(
    context: &Context,
    package: &Package,
    layer: &str,
    versions_taken_with_them: &BTreeSet<String>,
) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let mut builds = context.workspace.resolved_build(package)?;
    // The features of a `rand_core` are the build's, the same under every crate that takes it:
    // a version is judged once, by the shortest chain. Any other crate of the list is judged
    // under each crate that takes it.
    let mut shortest: BTreeMap<String, usize> = BTreeMap::new();
    for (index, resolved) in builds.iter().enumerate() {
        if resolved.name == RANDOMNESS_CORE {
            let at = shortest.entry(resolved.version.clone()).or_insert(index);
            if resolved.chain.len() < builds[*at].chain.len() {
                *at = index;
            }
        }
    }
    let mut index = 0;
    builds.retain(|resolved| {
        index += 1;
        resolved.name != RANDOMNESS_CORE || shortest[&resolved.version] == index - 1
    });

    for resolved in builds {
        let is_direct = resolved.chain.len() == 2;
        let problem = if SYSTEM_RANDOMNESS_CRATES.contains(&resolved.name.as_str()) {
            (!is_direct).then(|| {
                format!(
                    "`{}`, {layer}, reaches `{}`, the system's randomness, in its normal build \
                     ({})",
                    package.name,
                    resolved.name,
                    resolved.path()
                )
            })
        } else if resolved.name == RANDOMNESS_CORE {
            let series = resolved.series();
            let asked: Vec<&str> = resolved
                .features
                .iter()
                .map(String::as_str)
                .filter(|feature| reads_system(feature, &series))
                .collect();
            // A direct dependency that asks them itself is the finding of `takes_directly`.
            let is_taken_with_them_by_the_package =
                is_direct && versions_taken_with_them.contains(&resolved.version);

            (!asked.is_empty() && !is_taken_with_them_by_the_package).then(|| {
                format!(
                    "`{}`, {layer}, builds `{RANDOMNESS_CORE}` with the system's randomness \
                     (`{}`), asked in its normal build ({})",
                    package.name,
                    asked.join("`, `"),
                    resolved.path()
                )
            })
        } else {
            None
        };

        if let Some(problem) = problem {
            // The manifest knows the first dependency of the chain by its rename, when it has one.
            let first = resolved.chain[1].as_str();
            let key = package
                .dependencies
                .iter()
                .find(|dependency| dependency.name == first)
                .map_or(first, |dependency| dependency.key());
            findings.push(dependency_finding(context, RULE, package, key, problem)?);
        }
    }

    Ok(findings)
}

/// Whether the feature `feature` of `rand_core` reads the system's randomness in the version of
/// `series` (major and minor, as Cargo resolves it; empty when unknown).
fn reads_system(feature: &str, series: &str) -> bool {
    RANDOMNESS_CORE_SYSTEM_FEATURES
        .iter()
        .any(|(system, version)| *system == feature && (version.is_empty() || *version == series))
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

/// Whether `package` asks the system's features of its dependency `rand_core`, which resolves to
/// the version of `series`, through the dependency or through a feature of its own.
fn asks_system_features(package: &Package, dependency: &Dependency, series: &str) -> bool {
    let key = dependency.key();
    let asked_by_the_crate = package.features.values().flatten().any(|entry| {
        entry.split_once('/').is_some_and(|(of, feature)| {
            of.trim_end_matches('?') == key && reads_system(feature, series)
        })
    });
    let asked_by_the_dependency = dependency
        .features
        .iter()
        .any(|feature| reads_system(feature, series));

    asked_by_the_crate || asked_by_the_dependency
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_std_feature_reads_the_system_in_the_series_0_6_only() {
        assert!(reads_system("std", "0.6"));
        // A series is compared whole: no prefix of it counts.
        assert!(!reads_system("std", "0.60"));
        assert!(!reads_system("std", "0.9"));
        assert!(!reads_system("std", ""));
    }

    #[test]
    fn the_getrandom_and_os_rng_features_read_the_system_in_every_series() {
        for series in ["0.6", "0.60", "0.9", ""] {
            assert!(reads_system("getrandom", series), "{series}");
            assert!(reads_system("os_rng", series), "{series}");
        }
        assert!(!reads_system("alloc", "0.6"));
    }
}
