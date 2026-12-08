//! The two lists as the Typst tables of x-spec (decision X-20): `generated/rules-table.typ` with
//! the columns Reguła, Opis, Sprawdza, and `generated/tests-table.typ` with Test, Opis, Poziom,
//! Decyzja.

use crate::rules::{Check, Rule};
use crate::tests::ListedTest;

pub const RULES_TABLE: &str = "generated/rules-table.typ";
pub const TESTS_TABLE: &str = "generated/tests-table.typ";

/// The first line of each table.
const HEADER: &str =
    "// Plik pisze `cargo run -p x-check -- tables` w repozytorium x. Nie edytuj ręcznie.\n";

/// This tool in the tables.
const THIS_TOOL: &str = "sprawdzarka";

pub fn rules_table(rules: &[Rule]) -> String {
    let mut table = String::from(HEADER);
    table.push_str("#table(\n");
    table.push_str("  columns: (auto, 1fr, auto),\n");
    table.push_str("  align: left,\n");
    table.push_str("  table.header[*Reguła*][*Opis*][*Sprawdza*],\n");

    for rule in rules {
        let checked_by = match rule.check {
            Check::Tool(_) | Check::TheLists => THIS_TOOL.to_owned(),
            Check::Elsewhere(mechanism) => mechanism.table_name().to_owned(),
            Check::ElsewhereAndTool(mechanism, _) => {
                format!("{}, {THIS_TOOL}", mechanism.table_name())
            }
        };

        table.push_str(&format!(
            "  [R-{}], [{}], [{checked_by}],\n",
            rule.number, rule.sentence
        ));
    }

    table.push_str(")\n");
    table
}

pub fn tests_table(tests: &[ListedTest]) -> String {
    let mut table = String::from(HEADER);
    table.push_str("#table(\n");
    table.push_str("  columns: (auto, 1fr, auto, auto),\n");
    table.push_str("  align: left,\n");
    table.push_str("  table.header[*Test*][*Opis*][*Poziom*][*Decyzja*],\n");

    for test in tests {
        table.push_str(&format!(
            "  [T-{}], [{}], [{}], [{}],\n",
            test.number,
            test.sentence,
            test.level,
            test.decisions.join(", ")
        ));
    }

    table.push_str(")\n");
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::RULES;
    use crate::tests::TESTS;

    /// The characters Typst reads as markup outside raw text.
    const MARKUP: &[char] = &['_', '*', '#', '$', '<', '>', '@', '[', ']', '\\', '~'];

    /// The text outside backticks.
    fn outside_raw(text: &str) -> String {
        text.split('`').step_by(2).collect()
    }

    #[test]
    fn every_sentence_writes_code_in_backticks_only() {
        let sentences = RULES
            .iter()
            .map(|rule| rule.sentence)
            .chain(TESTS.iter().map(|test| test.sentence));

        for sentence in sentences {
            assert_eq!(sentence.matches('`').count() % 2, 0, "{sentence}");
            assert!(
                !outside_raw(sentence).contains(MARKUP),
                "markup outside backticks: {sentence}"
            );
        }
    }

    #[test]
    fn a_table_has_one_row_per_entry() {
        let rows = rules_table(RULES).matches("\n  [R-").count();

        assert_eq!(rows, RULES.len());
        assert_eq!(tests_table(TESTS).matches("\n  [T-").count(), TESTS.len());
    }
}
