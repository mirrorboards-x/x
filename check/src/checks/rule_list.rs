//! R-15: the rule list and x-spec agree (decision X-20). Every rule has its number, in order, a
//! sentence and decisions x-spec has; every rule x-spec names is on the list, and lists the
//! decision that names it; every exception names a decision x-spec has and allows a finding that
//! exists.

use crate::report::Finding;
use crate::rules::{Check, EXCEPTIONS, RULES, rule};
use crate::spec::Spec;

const RULE: u16 = 15;

/// Where the list is, as findings show it.
pub const RULE_LIST: &str = "check/src/rules.rs";

/// The findings about the list. `used` says which exceptions allowed a finding in this run;
/// `judges_use` is false when the run cannot tell, e.g. on a tree other than this repository.
pub fn check(spec: &Spec, used: &[bool], judges_use: bool) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut found = |problem: String| findings.push(Finding::new(RULE, RULE_LIST, None, problem));

    for (index, listed) in RULES.iter().enumerate() {
        let expected = u16::try_from(index + 1).unwrap_or(u16::MAX);
        if listed.number != expected {
            found(format!(
                "the rule at place {expected} is numbered R-{}",
                listed.number
            ));
        }
        if listed.sentence.trim().is_empty() || listed.fix.trim().is_empty() {
            found(format!("R-{} has no sentence or no fix", listed.number));
        }
        if listed.decisions.is_empty() {
            found(format!("R-{} names no decision", listed.number));
        }
        for decision in listed.decisions {
            if spec.decision(decision).is_none() {
                found(format!(
                    "R-{} names `{decision}`, which x-spec does not have",
                    listed.number
                ));
            }
        }
    }

    for mention in &spec.rules {
        if rule(mention.number).is_none() {
            findings.push(Finding::new(
                RULE,
                format!("x-spec/{}", mention.file),
                Some(mention.line),
                format!(
                    "x-spec names R-{}, which is not on the list",
                    mention.number
                ),
            ));
        }
    }

    for decision in &spec.decisions {
        for number in decision.named('R') {
            let lists_it =
                rule(number).is_some_and(|listed| listed.decisions.contains(&decision.id.as_str()));
            if rule(number).is_some() && !lists_it {
                findings.push(Finding::new(
                    RULE,
                    RULE_LIST,
                    None,
                    format!("`{}` names R-{number}, which does not list it", decision.id),
                ));
            }
        }
    }

    for (index, exception) in EXCEPTIONS.iter().enumerate() {
        let place = format!(
            "the exception of R-{} for `{}`",
            exception.rule, exception.path
        );
        let mut found =
            |problem: String| findings.push(Finding::new(RULE, RULE_LIST, None, problem));

        match rule(exception.rule).map(|listed| listed.check) {
            Some(Check::Tool(_) | Check::ElsewhereAndTool(_, _)) => {}
            _ => found(format!("{place} is for a rule this tool does not check")),
        }
        if spec.decision(exception.decision).is_none() {
            found(format!(
                "{place} names `{}`, which x-spec does not have",
                exception.decision
            ));
        }
        if exception.reason.trim().is_empty() {
            found(format!("{place} gives no reason"));
        }
        if judges_use && !used.get(index).copied().unwrap_or(false) {
            found(format!("{place} allows no finding; remove it"));
        }
    }

    findings
}
