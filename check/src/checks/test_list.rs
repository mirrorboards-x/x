//! R-16: the test list, the tests and x-spec agree (decision X-20). Every listed test has its
//! number, in order, a level, decisions x-spec has and places that exist: a file with the test
//! function, marked as a test and not `#[ignore]`d, or a script with its text. Every built
//! decision a test enforces names a test of the list; a decision with a stage (`stage:`), accepted
//! and not yet built, needs none until it is built. Every test x-spec names is on the list, and
//! lists the decision that names it, also a decision with a stage.

use std::path::Path;

use syn::visit::{self, Visit};

use crate::report::{Finding, ToolError};
use crate::repository::read_text;
use crate::rust_source::{attribute_name, parse_rust_file};
use crate::spec::Spec;
use crate::tests::{Place, TESTS, listed_test};

const RULE: u16 = 16;

/// Where the list is, as findings show it.
pub const TEST_LIST: &str = "check/src/tests.rs";

/// The attributes that make a function a test of one target.
const TEST_ATTRIBUTES: &[&str] = &["test", "wasm_bindgen_test"];
/// The attribute of a scenario, a test natively and as WASM.
const SCENARIO_ATTRIBUTE: &str = "scenario";
/// The attribute that keeps a test from running.
const IGNORE_ATTRIBUTE: &str = "ignore";

/// The highest level of the chapter "Testy, CI i wydania".
const HIGHEST_LEVEL: u8 = 5;

pub fn check(spec: &Spec, root: &Path) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for (index, listed) in TESTS.iter().enumerate() {
        let mut found =
            |problem: String| findings.push(Finding::new(RULE, TEST_LIST, None, problem));
        let expected = u16::try_from(index + 1).unwrap_or(u16::MAX);

        if listed.number != expected {
            found(format!(
                "the test at place {expected} is numbered T-{}",
                listed.number
            ));
        }
        if listed.level > HIGHEST_LEVEL {
            found(format!(
                "T-{} has the level {}, beyond {HIGHEST_LEVEL}",
                listed.number, listed.level
            ));
        }
        if listed.decisions.is_empty() || listed.places.is_empty() {
            found(format!("T-{} has no decision or no place", listed.number));
        }
        for decision in listed.decisions {
            if spec.decision(decision).is_none() {
                found(format!(
                    "T-{} names `{decision}`, which x-spec does not have",
                    listed.number
                ));
            }
        }

        for place in listed.places {
            if let Some(problem) = missing(root, place)? {
                findings.push(Finding::new(
                    RULE,
                    place.file(),
                    None,
                    format!("T-{}: {problem}", listed.number),
                ));
            }
        }
    }

    findings.extend(decision_findings(spec));

    for mention in &spec.tests {
        if listed_test(mention.number).is_none() {
            findings.push(Finding::new(
                RULE,
                format!("x-spec/{}", mention.file),
                Some(mention.line),
                format!(
                    "x-spec names T-{}, which is not on the list",
                    mention.number
                ),
            ));
        }
    }

    Ok(findings)
}

/// The findings of x-spec's decisions: a built decision a test enforces without a test of the list,
/// and a decision that names a listed test which does not list it. A decision with a stage is not
/// built yet, so it needs no test; a test it names is held to the same rules.
fn decision_findings(spec: &Spec) -> Vec<Finding> {
    let mut findings = Vec::new();

    for decision in &spec.decisions {
        let named = decision.named('T');
        let names_a_listed_test = named.iter().any(|number| listed_test(*number).is_some());
        if decision.is_enforced_by_a_test() && decision.stage.is_none() && !names_a_listed_test {
            findings.push(
                Finding::new(
                    RULE,
                    format!("x-spec/{}", decision.file),
                    Some(decision.line),
                    format!(
                        "a test enforces `{}`, and it names no test of the list",
                        decision.id
                    ),
                )
                .with_fix("add the test to check/src/tests.rs and name its T-n in the decision"),
            );
        }

        for number in named {
            let lists_it = listed_test(number)
                .is_some_and(|listed| listed.decisions.contains(&decision.id.as_str()));
            if listed_test(number).is_some() && !lists_it {
                findings.push(Finding::new(
                    RULE,
                    TEST_LIST,
                    None,
                    format!("`{}` names T-{number}, which does not list it", decision.id),
                ));
            }
        }
    }

    findings
}

/// What is missing at a place, if anything.
fn missing(root: &Path, place: &Place) -> Result<Option<String>, ToolError> {
    let path = root.join(place.file());
    if !path.is_file() {
        return Ok(Some("the file does not exist".to_owned()));
    }

    let (name, attributes): (&str, &[&str]) = match place {
        Place::Script { text, .. } => {
            let holds = read_text(&path)?.contains(text);
            return Ok((!holds).then(|| format!("the script does not hold `{text}`")));
        }
        Place::Test { name, .. } => (name, TEST_ATTRIBUTES),
        Place::Scenario { name, .. } => (name, &[SCENARIO_ATTRIBUTE]),
    };

    let file = parse_rust_file(&path)?;
    let mut functions = Functions::default();
    functions.visit_file(&file.syntax);

    let marked = functions.found.iter().find(|(found, marks)| {
        found == name && marks.iter().any(|mark| attributes.contains(&mark.as_str()))
    });

    Ok(match marked {
        None => Some(format!(
            "there is no function `{name}` marked `#[{}]`",
            attributes.join("]` or `#[")
        )),
        Some((_, marks)) if marks.iter().any(|mark| mark == IGNORE_ATTRIBUTE) => Some(format!(
            "the test `{name}` is marked `#[{IGNORE_ATTRIBUTE}]`, so it never runs"
        )),
        Some(_) => None,
    })
}

/// The names of an attribute: its own, and inside `cfg_attr(<condition>, …)` those it adds.
fn attribute_names(attribute: &syn::Attribute) -> Vec<String> {
    let mut names = vec![attribute_name(attribute)];

    if let syn::Meta::List(list) = &attribute.meta
        && list.path.is_ident("cfg_attr")
        && let Ok(added) = list.parse_args_with(
            syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        )
    {
        names.extend(added.iter().skip(1).filter_map(|meta| {
            meta.path()
                .segments
                .last()
                .map(|segment| segment.ident.to_string())
        }));
    }

    names
}

/// Every function of a file with the names of its attributes.
#[derive(Default)]
struct Functions {
    found: Vec<(String, Vec<String>)>,
}

impl<'ast> Visit<'ast> for Functions {
    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.found.push((
            function.sig.ident.to_string(),
            function.attrs.iter().flat_map(attribute_names).collect(),
        ));

        visit::visit_item_fn(self, function);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::Decision;

    /// A spec with one decision `X-99`, enforced by `enforced_by`, with `stage`.
    fn spec_of(enforced_by: &str, stage: Option<&str>) -> Spec {
        Spec {
            decisions: vec![Decision {
                id: "X-99".to_owned(),
                enforced_by: enforced_by.to_owned(),
                stage: stage.map(str::to_owned),
                file: "chapters/10-moduly.typ".to_owned(),
                line: 1,
            }],
            rules: Vec::new(),
            tests: Vec::new(),
        }
    }

    #[test]
    fn a_built_decision_a_test_enforces_without_a_listed_test_is_refused() {
        let findings = decision_findings(&spec_of("test. Scenariusz to sprawdza.", None));

        assert_eq!(findings.len(), 1);
        assert!(findings[0].problem.contains("names no test of the list"));
    }

    #[test]
    fn a_decision_with_a_stage_needs_no_test_yet() {
        let spec = spec_of("test. Scenariusz to sprawdzi.", Some("XS3 1a"));

        assert!(decision_findings(&spec).is_empty());
    }

    #[test]
    fn a_decision_with_a_stage_naming_a_test_that_does_not_list_it_is_refused() {
        let spec = spec_of("test. Scenariusz to sprawdzi (T-1).", Some("XS3 1a"));
        let findings = decision_findings(&spec);

        assert_eq!(findings.len(), 1);
        assert_eq!(
            findings[0].problem,
            "`X-99` names T-1, which does not list it"
        );
    }

    /// `missing` of a test `name` in a file of `text`, in a directory of its own.
    fn missing_in(text: &str, name: &'static str) -> Option<String> {
        let root =
            std::env::temp_dir().join(format!("x-check-test-list-{}-{name}", std::process::id()));
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("tests/listed.rs"), text).unwrap();

        let place = Place::Test {
            file: "tests/listed.rs",
            name,
        };
        let problem = missing(&root, &place).unwrap();
        let _ = std::fs::remove_dir_all(&root);

        problem
    }

    #[test]
    fn a_listed_test_marked_ignore_is_refused() {
        for text in [
            "#[test]\n#[ignore]\nfn listed() {}\n",
            "#[ignore = \"slow\"]\n#[test]\nfn listed() {}\n",
            "#[test]\n#[cfg_attr(not(feature = \"slow\"), ignore)]\nfn listed() {}\n",
        ] {
            let problem = missing_in(text, "listed").expect("the test is refused");

            assert!(problem.contains("`#[ignore]`"), "{text}: {problem}");
        }
    }

    #[test]
    fn a_listed_test_that_runs_is_taken() {
        assert_eq!(missing_in("#[test]\nfn runs() {}\n", "runs"), None);
    }
}
