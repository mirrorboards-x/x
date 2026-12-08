//! R-14: a release holds no test crate and not the localnet keys (decisions X-13 and X-24). The
//! terminal's normal build without features contains none of `TEST_CRATES`, its default features
//! do not turn `localnet-keys` on, and the release workflow builds without features.

use crate::cargo_graph::enabled_features;
use crate::context::Context;
use crate::lists::{LOCALNET_KEYS_FEATURE, RELEASE_WORKFLOW, TERMINAL, TEST_CRATES};
use crate::report::{Finding, ToolError};
use crate::repository::{line_containing, manifest_line_of_dependency, read_text};

const RULE: u16 = 14;

/// The arguments that turn features on.
const FEATURE_ARGUMENTS: &[&str] = &["--features", "--all-features", " -F "];

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let Some(terminal) = context.workspace.package_named(TERMINAL) else {
        findings.push(Finding::new(
            RULE,
            "hosts",
            None,
            format!("there is no `{TERMINAL}`, the program a release builds"),
        ));
        return Ok(findings);
    };
    let manifest = context.display(&terminal.manifest_path);
    let manifest_text = read_text(&terminal.manifest_path)?;

    for built in context.workspace.normal_build(terminal) {
        if TEST_CRATES.contains(&built.name.as_str()) {
            findings.push(Finding::new(
                RULE,
                manifest.clone(),
                manifest_line_of_dependency(&manifest_text, &built.chain[1]),
                format!(
                    "the release of `{TERMINAL}` contains the test crate `{}` ({})",
                    built.name,
                    built.chain.join(" → ")
                ),
            ));
        }
    }

    let defaults = enabled_features(terminal, &["default".to_owned()]);
    if defaults.contains(LOCALNET_KEYS_FEATURE) {
        findings.push(Finding::new(
            RULE,
            manifest.clone(),
            line_containing(&manifest_text, "default ="),
            format!("the default features of `{TERMINAL}` turn `{LOCALNET_KEYS_FEATURE}` on"),
        ));
    }

    let workflow = context.root().join(RELEASE_WORKFLOW);
    if !workflow.is_file() {
        findings.push(Finding::new(
            RULE,
            RELEASE_WORKFLOW,
            None,
            "there is no release workflow".to_owned(),
        ));
        return Ok(findings);
    }

    let text = read_text(&workflow)?;
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }

        let padded = format!(" {line} ");
        if let Some(argument) = FEATURE_ARGUMENTS
            .iter()
            .find(|argument| padded.contains(**argument))
        {
            findings.push(Finding::new(
                RULE,
                RELEASE_WORKFLOW,
                Some(index + 1),
                format!("the release builds with `{}`", argument.trim()),
            ));
        }
    }

    Ok(findings)
}
