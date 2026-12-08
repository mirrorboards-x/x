//! `x-check`, the rule checker of x (x-spec, decision X-20): the one list of rules
//! ([`rules`]), the one list of tests ([`tests`]) and the checks that read the repository.
//!
//! ```text
//! cargo run -p x-check                           check the repository with every rule
//! cargo run -p x-check -- --rule R-3 --rule R-4  check with these rules only
//! cargo run -p x-check -- --root <directory>     check another tree, e.g. a test's fixture
//! cargo run -p x-check -- tables                 write the tables into x-spec/generated
//! cargo run -p x-check -- tables --check         fail when the tables there differ
//! ```
//!
//! x-spec lies beside x in the mirror (`../x-spec`); `--spec <directory>` names another place.
//! Exit code 0 without findings, 1 with findings or stale tables, 2 when the tool could not run.

mod cargo_graph;
mod checks;
mod context;
mod lists;
mod report;
mod repository;
mod rules;
mod rust_source;
mod spec;
mod tests;
mod typst_table;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::checks::{rule_list, test_list};
use crate::context::Context;
use crate::report::{Finding, ToolError};
use crate::rules::{Check, EXCEPTIONS, RULES, Rule, exception_for};
use crate::spec::Spec;
use crate::tests::TESTS;
use crate::typst_table::{RULES_TABLE, TESTS_TABLE, rules_table, tests_table};

const USAGE: &str = "usage: x-check [--root <directory>] [--spec <directory>] [--rule R-<n>]...\n       \
                     x-check tables [--check] [--spec <directory>]";

enum Command {
    Check {
        root: PathBuf,
        spec: PathBuf,
        /// The rules to run; every rule when empty.
        selected: Vec<u16>,
    },
    Tables {
        spec: PathBuf,
        only_compare: bool,
    },
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let command = match parse_arguments(&arguments) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("x-check: {error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let result = match command {
        Command::Check {
            root,
            spec,
            selected,
        } => run_check(&root, &spec, &selected),
        Command::Tables { spec, only_compare } => write_tables(&spec, only_compare),
    };

    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("x-check could not run: {error}");
            ExitCode::from(2)
        }
    }
}

fn parse_arguments(arguments: &[String]) -> Result<Command, ToolError> {
    // The repository this crate lies in: `check/` is directly under its root.
    let mut root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut spec = None;
    let mut selected = Vec::new();
    let mut tables = false;
    let mut only_compare = false;

    let mut remaining = arguments.iter();
    while let Some(argument) = remaining.next() {
        let mut value = |what: &str| {
            remaining
                .next()
                .cloned()
                .ok_or_else(|| ToolError(format!("{argument} needs {what}")))
        };

        match argument.as_str() {
            "tables" if !tables => tables = true,
            "--check" if tables => only_compare = true,
            "--root" if !tables => root = PathBuf::from(value("a directory")?),
            "--spec" => spec = Some(PathBuf::from(value("a directory")?)),
            "--rule" if !tables => selected.push(parse_rule_number(&value("a rule, e.g. R-3")?)?),
            other => return Err(ToolError(format!("unexpected argument `{other}`"))),
        }
    }

    let spec = spec.unwrap_or_else(|| root.join("../x-spec"));

    Ok(if tables {
        Command::Tables { spec, only_compare }
    } else {
        Command::Check {
            root,
            spec,
            selected,
        }
    })
}

fn parse_rule_number(text: &str) -> Result<u16, ToolError> {
    text.strip_prefix("R-")
        .and_then(|number| number.parse::<u16>().ok())
        .filter(|number| rules::rule(*number).is_some())
        .ok_or_else(|| {
            ToolError(format!(
                "`{text}` is not a rule of the list, R-1…R-{}",
                RULES.len()
            ))
        })
}

/// What a rule gave in this run, for the summary.
enum RuleResult {
    Checked,
    Elsewhere(&'static str),
    ElsewhereAndChecked(&'static str),
}

/// Runs the selected rules, prints the findings and the summary; true without findings.
fn run_check(root: &Path, spec_directory: &Path, selected: &[u16]) -> Result<bool, ToolError> {
    let context = Context::open(root)?;
    let selected: Vec<&Rule> = RULES
        .iter()
        .filter(|rule| selected.is_empty() || selected.contains(&rule.number))
        .collect();

    let mut findings: Vec<Finding> = Vec::new();
    let mut results = Vec::new();

    for rule in &selected {
        let result = match rule.check {
            Check::Tool(check) => {
                findings.extend(with_fix(rule, check(&context)?));
                RuleResult::Checked
            }
            Check::ElsewhereAndTool(mechanism, check) => {
                findings.extend(with_fix(rule, check(&context)?));
                RuleResult::ElsewhereAndChecked(mechanism.english_name())
            }
            Check::Elsewhere(mechanism) => RuleResult::Elsewhere(mechanism.english_name()),
            Check::TheLists => RuleResult::Checked,
        };
        results.push((rule.number, result));
    }

    let mut used = vec![false; EXCEPTIONS.len()];
    findings.retain(|found| match exception_for(found) {
        Some(index) => {
            used[index] = true;
            false
        }
        None => true,
    });

    let checks_the_lists: Vec<u16> = selected
        .iter()
        .filter(|rule| matches!(rule.check, Check::TheLists))
        .map(|rule| rule.number)
        .collect();
    if !checks_the_lists.is_empty() {
        let spec = Spec::read(spec_directory)?;
        // Whether an exception is still needed shows only when every rule ran on this
        // repository, the one the exceptions are about.
        let judges_use =
            selected.len() == RULES.len() && context.root().join(rule_list::RULE_LIST).is_file();

        if checks_the_lists.contains(&15) {
            findings.extend(with_fix_of(15, rule_list::check(&spec, &used, judges_use)));
        }
        if checks_the_lists.contains(&16) {
            findings.extend(with_fix_of(16, test_list::check(&spec, context.root())?));
        }
    }

    findings.sort();
    findings.dedup();
    print_findings(&findings);
    print_summary(
        &results,
        findings.len(),
        used.iter().filter(|used| **used).count(),
    );

    Ok(findings.is_empty())
}

/// The findings with the rule's fix where they have none of their own.
fn with_fix(rule: &Rule, findings: Vec<Finding>) -> Vec<Finding> {
    findings
        .into_iter()
        .map(|found| {
            if found.fix.is_empty() {
                found.with_fix(rule.fix)
            } else {
                found
            }
        })
        .collect()
}

fn with_fix_of(number: u16, findings: Vec<Finding>) -> Vec<Finding> {
    match rules::rule(number) {
        Some(rule) => with_fix(rule, findings),
        None => findings,
    }
}

fn print_findings(findings: &[Finding]) {
    let mut previous_rule = None;

    for found in findings {
        if previous_rule.is_some_and(|rule| rule != found.rule) {
            println!();
        }
        previous_rule = Some(found.rule);

        println!("{found}");
    }

    if !findings.is_empty() {
        println!();
    }
}

fn print_summary(results: &[(u16, RuleResult)], finding_count: usize, exceptions_used: usize) {
    let mut checked = Vec::new();
    let mut elsewhere = Vec::new();

    for (number, result) in results {
        match result {
            RuleResult::Checked => checked.push(format!("R-{number}")),
            RuleResult::Elsewhere(mechanism) => elsewhere.push(format!("R-{number} ({mechanism})")),
            RuleResult::ElsewhereAndChecked(mechanism) => {
                checked.push(format!("R-{number}"));
                elsewhere.push(format!("R-{number} ({mechanism})"));
            }
        }
    }

    if !checked.is_empty() {
        println!("Rules checked: {}", checked.join(", "));
    }
    if !elsewhere.is_empty() {
        println!("Enforced elsewhere: {}", elsewhere.join(", "));
    }
    println!(
        "Findings: {finding_count}. Exceptions used: {exceptions_used} of {} (in {}).",
        EXCEPTIONS.len(),
        rule_list::RULE_LIST
    );
}

/// Writes the tables into x-spec, or with `only_compare` says whether they are current; true
/// when they are (or now are).
fn write_tables(spec: &Path, only_compare: bool) -> Result<bool, ToolError> {
    if !spec.join("generated").is_dir() {
        return Err(ToolError(format!(
            "x-spec is not at {}: lay it beside x with `mctl sync --path \
             mirrorboards/mirrorboards-x/x-spec`, or give its directory with --spec",
            spec.display()
        )));
    }

    let mut current = true;
    for (file, text) in [
        (RULES_TABLE, rules_table(RULES)),
        (TESTS_TABLE, tests_table(TESTS)),
    ] {
        let path = spec.join(file);
        let written = std::fs::read_to_string(&path).unwrap_or_default();
        if written == text {
            continue;
        }

        if only_compare {
            println!(
                "x-spec/{file} differs from the lists; write it with `cargo run -p x-check -- tables`"
            );
            current = false;
        } else {
            std::fs::write(&path, text)
                .map_err(|error| ToolError(format!("cannot write {}: {error}", path.display())))?;
            println!("wrote x-spec/{file}");
        }
    }

    Ok(current)
}
