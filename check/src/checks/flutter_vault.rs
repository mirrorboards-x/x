//! R-24: the Flutter host takes the vault's protocol client and no other crate of the vault
//! (decisions X-63 and X-26), in what it takes itself and in what its normal build reaches
//! through the members of x, as R-14 walks the terminal's, with every feature of the host on. The
//! vault's own host comes into the app's one native library, not into `x-host-flutter`: no
//! dependency of the host's, of any kind, is a crate of the vault but `xvault-client`, and the
//! test vault `xvault-host-test` as a development dependency only; the members the host's build
//! reaches take no crate of the vault but the client either, in a normal dependency or in a
//! build dependency. The client comes without its `socket` feature, asked by a dependency or by a
//! feature of the host or of a member in the build (`xvault-client/socket`): the host talks to
//! the vault over the memory link.

use crate::cargo_graph::{DependencyKind, Package, every_feature};
use crate::checks::dependency_finding;
use crate::context::Context;
use crate::lists::{
    FLUTTER_HOST, VAULT_CLIENT, VAULT_CLIENT_SOCKET_FEATURE, VAULT_CRATE_PREFIX, VAULT_TEST_CRATE,
};
use crate::report::{Finding, ToolError};

const RULE: u16 = 24;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let Some(host) = context.workspace.package_named(FLUTTER_HOST) else {
        findings.push(Finding::new(
            RULE,
            "hosts",
            None,
            format!("there is no `{FLUTTER_HOST}`, the host the vault's client is checked in"),
        ));
        return Ok(findings);
    };

    // The host's own dependencies, of every kind.
    for dependency in &host.dependencies {
        let name = dependency.name.as_str();
        if !name.starts_with(VAULT_CRATE_PREFIX) {
            continue;
        }
        let kind = dependency.kind;

        let problem = if name == VAULT_CLIENT {
            socket_problem(host, dependency.key(), &dependency.features, kind)
        } else if name == VAULT_TEST_CRATE && kind == DependencyKind::Development {
            None
        } else {
            let beyond = if kind == DependencyKind::Development {
                "its protocol client and its test vault"
            } else {
                "its protocol client"
            };
            Some(format!(
                "`{}` takes `{name}` as a {} dependency, a crate of the vault other than {beyond}",
                host.name,
                kind.name()
            ))
        };

        if let Some(problem) = problem {
            findings.push(dependency_finding(
                context,
                RULE,
                host,
                dependency.key(),
                problem,
            )?);
        }
    }

    // What the host's normal build reaches through the members of x, with every feature of the
    // host on: a feature that is no default one is the host's too.
    let reached = context.workspace.normal_build(host, &every_feature(host));
    for built in &reached {
        // The host's own dependencies are above.
        if built.chain.len() <= 2 {
            continue;
        }
        let Some(member) = built
            .chain
            .get(built.chain.len() - 2)
            .and_then(|name| context.workspace.package_named(name))
        else {
            continue;
        };

        if built.name.starts_with(VAULT_CRATE_PREFIX) && built.name != VAULT_CLIENT {
            // The manifest knows the dependency by its rename, when it has one.
            let key = member
                .dependencies
                .iter()
                .find(|dependency| dependency.name == built.name)
                .map_or(built.name.as_str(), |dependency| dependency.key());
            findings.push(dependency_finding(
                context,
                RULE,
                member,
                key,
                format!(
                    "`{}` reaches `{}`, a crate of the vault other than its protocol client ({})",
                    host.name,
                    built.name,
                    built.chain.join(" → ")
                ),
            )?);
        }
    }

    // The members in that build, which take the client with its socket.
    for built in &reached {
        let Some(member) = context.workspace.package_named(&built.name) else {
            continue;
        };
        for dependency in &member.dependencies {
            if dependency.name.starts_with(VAULT_CRATE_PREFIX)
                && dependency.name != VAULT_CLIENT
                && dependency.kind == DependencyKind::Build
            {
                findings.push(dependency_finding(
                    context,
                    RULE,
                    member,
                    dependency.key(),
                    format!(
                        "`{}` takes `{}` as a build dependency, a crate of the vault other than \
                         its protocol client (in the build of `{}`)",
                        member.name, dependency.name, host.name
                    ),
                )?);
            }
            if dependency.name != VAULT_CLIENT || dependency.kind == DependencyKind::Development {
                continue;
            }
            if let Some(problem) = socket_problem(
                member,
                dependency.key(),
                &dependency.features,
                dependency.kind,
            ) {
                findings.push(dependency_finding(
                    context,
                    RULE,
                    member,
                    dependency.key(),
                    format!("{problem} (in the build of `{}`)", host.name),
                )?);
            }
        }
    }

    Ok(findings)
}

/// The finding when `package` turns the client's `socket` on, through the dependency `key` with
/// `features` or through a feature of its own (`xvault-client/socket`).
fn socket_problem(
    package: &Package,
    key: &str,
    features: &[String],
    kind: DependencyKind,
) -> Option<String> {
    let asked_by_the_crate = package.features.values().flatten().any(|entry| {
        entry.split_once('/').is_some_and(|(of, feature)| {
            of.trim_end_matches('?') == key && feature == VAULT_CLIENT_SOCKET_FEATURE
        })
    });
    let asked_by_the_dependency = features
        .iter()
        .any(|feature| feature == VAULT_CLIENT_SOCKET_FEATURE);

    (asked_by_the_crate || asked_by_the_dependency).then(|| {
        format!(
            "`{}` takes `{VAULT_CLIENT}` with the feature `{VAULT_CLIENT_SOCKET_FEATURE}`, the \
             daemon's socket, as a {} dependency",
            package.name,
            kind.name()
        )
    })
}
