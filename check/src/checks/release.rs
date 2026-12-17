//! R-14: a release holds no test crate and not the localnet keys (decisions X-13 and X-24). The
//! terminal's normal build with the release's features, its defaults, contains none of
//! `TEST_CRATES` as Cargo resolves the features of the whole build (a rename and a feature
//! another member turns on included), and neither does the normal build of the browser's host and
//! of the Flutter host with every feature on, which a feature of a router turns on as well; its
//! default features do not turn `localnet-keys` on; and
//! no cargo command of the release workflow turns a feature on, in any form (`--features`,
//! `--features=…`, `-F`, `-F…`, `-rF…`, `--all-features`).

use crate::cargo_graph::{enabled_features, every_feature};
use crate::context::Context;
use crate::lists::{
    BROWSER_HOST, FLUTTER_HOST, LOCALNET_KEYS_FEATURE, RELEASE_WORKFLOW, TERMINAL, TEST_CRATES,
};
use crate::report::{Finding, ToolError};
use crate::repository::{line_containing, manifest_line_of_dependency, read_text};

const RULE: u16 = 14;

/// The long arguments that turn features on, alone or as `--features=…`.
const FEATURE_ARGUMENTS: &[&str] = &["--features", "--all-features"];
/// The short argument that turns features on, alone, joined to its value or in a cluster.
const FEATURE_SHORT: char = 'F';
/// The short arguments of cargo that take a value: in a cluster, what follows one is its value.
const SHORT_WITH_VALUE: &[char] = &['p', 'j', 'Z', 'C', 'o', 't'];
/// What ends one command of a shell line.
const COMMAND_SEPARATORS: &[&str] = &["&&", "||", ";", "|", "&"];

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

    for built in context
        .workspace
        .normal_build(terminal, &["default".to_owned()])
    {
        if TEST_CRATES.contains(&built.name.as_str()) {
            findings.push(Finding::new(
                RULE,
                manifest.clone(),
                manifest_line_of_dependency(&manifest_text, &built.first_key),
                format!(
                    "the release of `{TERMINAL}` contains the test crate `{}` ({})",
                    built.name,
                    built.chain.join(" → ")
                ),
            ));
        }
    }

    // The browser's host and the Flutter host ship in an app: their builds with every feature on
    // hold no test crate either, whatever feature of a router turns one on.
    for name in [BROWSER_HOST, FLUTTER_HOST] {
        let Some(host) = context.workspace.package_named(name) else {
            findings.push(Finding::new(
                RULE,
                "hosts",
                None,
                format!("there is no `{name}`, a host an app ships, whose build is checked here"),
            ));
            continue;
        };
        let manifest = context.display(&host.manifest_path);
        let manifest_text = read_text(&host.manifest_path)?;
        for built in context.workspace.normal_build(host, &every_feature(host)) {
            if TEST_CRATES.contains(&built.name.as_str()) {
                findings.push(Finding::new(
                    RULE,
                    manifest.clone(),
                    manifest_line_of_dependency(&manifest_text, &built.first_key),
                    format!(
                        "the build of `{name}` with every feature contains the test crate `{}` ({})",
                        built.name,
                        built.chain.join(" → ")
                    ),
                ));
            }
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
    for (line, argument) in feature_arguments(&text) {
        findings.push(Finding::new(
            RULE,
            RELEASE_WORKFLOW,
            Some(line),
            format!("the release builds with `{argument}`"),
        ));
    }

    Ok(findings)
}

/// Every argument of a cargo command in `text` that turns features on, with its line. A line
/// ending in `\\` goes on in the next; a `#` starts a comment.
pub fn feature_arguments(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut command_line = String::new();
    let mut first_line = 0;

    for (index, line) in text.lines().enumerate() {
        let code = line.split(" #").next().unwrap_or_default();
        if code.trim_start().starts_with('#') {
            continue;
        }
        if command_line.is_empty() {
            first_line = index + 1;
        }

        match code.trim_end().strip_suffix('\\') {
            Some(continued) => {
                command_line.push_str(continued);
                command_line.push(' ');
            }
            None => {
                command_line.push_str(code);
                found.extend(
                    feature_arguments_of_line(&command_line)
                        .into_iter()
                        .map(|argument| (first_line, argument)),
                );
                command_line.clear();
            }
        }
    }
    found.extend(
        feature_arguments_of_line(&command_line)
            .into_iter()
            .map(|argument| (first_line, argument)),
    );

    found
}

/// The arguments that turn features on in the cargo commands of one shell line.
fn feature_arguments_of_line(line: &str) -> Vec<String> {
    let mut spaced = line.to_owned();
    for separator in [";", "|", "&", "(", ")", "`", "\"", "'"] {
        spaced = spaced.replace(separator, &format!(" {separator} "));
    }
    let words: Vec<&str> = spaced.split_whitespace().collect();

    let mut found = Vec::new();
    let mut in_cargo = false;
    for (index, word) in words.iter().enumerate() {
        let joined_separator = COMMAND_SEPARATORS.contains(word)
            || (*word == "|" && words.get(index + 1) == Some(&"|"))
            || (*word == "&" && words.get(index + 1) == Some(&"&"));
        if joined_separator || ["(", ")", "`"].contains(word) {
            in_cargo = false;
            continue;
        }
        if *word == "cargo" || word.ends_with("/cargo") {
            in_cargo = true;
            continue;
        }
        if in_cargo && turns_features_on(word) {
            found.push((*word).to_owned());
        }
    }

    found
}

/// `--features`, `--features=…`, `--all-features`, `-F`, `-F…`, or a cluster of short
/// arguments with `F` before any that takes a value, e.g. `-rF`.
fn turns_features_on(word: &str) -> bool {
    if let Some(long) = word.strip_prefix("--") {
        let name = long.split('=').next().unwrap_or_default();
        return FEATURE_ARGUMENTS.contains(&format!("--{name}").as_str());
    }

    let Some(cluster) = word.strip_prefix('-') else {
        return false;
    };
    for short in cluster.chars() {
        if short == FEATURE_SHORT {
            return true;
        }
        if SHORT_WITH_VALUE.contains(&short) || !short.is_ascii_alphabetic() {
            return false;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_form_of_a_feature_argument_of_cargo_is_found() {
        let workflow = "\
      - run: cargo build --release --features localnet-keys
      - run: cargo build --features=localnet-keys
      - run: |
          cargo zigbuild --release \\
            -F localnet-keys \\
            --target x
      - run: cargo build -Flocalnet-keys && echo -F
      - run: cargo build -rF localnet-keys
      - run: /home/runner/.cargo/bin/cargo build --all-features
      - run: echo --features; cargo build -p x-host-terminal -j 2
      # cargo build --features in a comment
";

        let found = feature_arguments(workflow);

        assert_eq!(
            found,
            vec![
                (1, "--features".to_owned()),
                (2, "--features=localnet-keys".to_owned()),
                (4, "-F".to_owned()),
                (7, "-Flocalnet-keys".to_owned()),
                (8, "-rF".to_owned()),
                (9, "--all-features".to_owned()),
            ]
        );
    }
}
