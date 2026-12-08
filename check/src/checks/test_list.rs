//! R-16: the test list, the tests and x-spec agree (decision X-20). Every listed test has its
//! number, in order, a level, decisions x-spec has and places that exist: a file with the test
//! function, marked as a test, or a script with its text. Every decision a test enforces names a
//! test of the list; every test x-spec names is on the list, and lists the decision that names it.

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

    for decision in &spec.decisions {
        let named = decision.named('T');
        let names_a_listed_test = named.iter().any(|number| listed_test(*number).is_some());
        if decision.is_enforced_by_a_test() && !names_a_listed_test {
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

    let marked = functions.found.iter().any(|(found, marks)| {
        found == name && marks.iter().any(|mark| attributes.contains(&mark.as_str()))
    });

    Ok((!marked).then(|| {
        format!(
            "there is no function `{name}` marked `#[{}]`",
            attributes.join("]` or `#[")
        )
    }))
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
            function.attrs.iter().map(attribute_name).collect(),
        ));

        visit::visit_item_fn(self, function);
    }
}
