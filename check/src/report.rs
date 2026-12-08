//! What a check gives back: findings, or an error of the tool itself.

use std::fmt;

/// One breach of a rule at one place.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// `3` for R-3.
    pub rule: u16,
    /// The path relative to the repository's root, with `/`.
    pub path: String,
    /// The line, when the finding is inside a file.
    pub line: Option<usize>,
    /// What is wrong, without a final period.
    pub problem: String,
    /// What to do, without a final period; empty for the fix of the rule's entry in the list.
    pub fix: String,
}

impl Finding {
    /// A finding whose fix is the one of its rule's entry.
    pub fn new(rule: u16, path: impl Into<String>, line: Option<usize>, problem: String) -> Self {
        Self {
            rule,
            path: path.into(),
            line,
            problem,
            fix: String::new(),
        }
    }

    /// The finding with a fix of its own instead of the rule's.
    pub fn with_fix(self, fix: impl Into<String>) -> Self {
        Self {
            fix: fix.into(),
            ..self
        }
    }
}

impl fmt::Display for Finding {
    /// `R-<n> <path>:<line>: <what is wrong>. <what to do>.`
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let location = match self.line {
            Some(line) => format!("{}:{line}", self.path),
            None => self.path.clone(),
        };

        write!(
            formatter,
            "R-{} {location}: {}. {}.",
            self.rule,
            self.problem,
            capitalized(&self.fix)
        )
    }
}

/// The text with a capital first letter, unless it starts with a name from code, like `lib.rs`,
/// whose spelling must stay.
fn capitalized(text: &str) -> String {
    let first_word = text.split_whitespace().next().unwrap_or_default();
    if first_word.contains(['.', '-', '_', '`']) {
        return text.to_owned();
    }

    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// The tool could not run: a file it cannot read or parse, or `cargo metadata` failed.
#[derive(Debug)]
pub struct ToolError(pub String);

impl fmt::Display for ToolError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
