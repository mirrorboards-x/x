//! The specification x-spec as the lists need it: its decisions with what enforces each and the
//! stage of a decision not yet built, and the rules and tests its chapters name. Only `chapters/`
//! is read; `generated/` is this tool's own output.

use std::path::Path;

use crate::report::ToolError;
use crate::repository::{files_under, read_text};

/// A decision `X-n` of a chapter.
pub struct Decision {
    pub id: String,
    /// The text of `enforced-by`, e.g. `konstrukcja i test. … (T-7).`
    pub enforced_by: String,
    /// The stage of `stage:`, e.g. `XS3 1a`: the owner accepted the decision, or its change, and
    /// it is built in that stage of its module, so nothing enforces it yet. `None` for a built
    /// decision.
    pub stage: Option<String>,
    /// The chapter, relative to the specification's root.
    pub file: String,
    pub line: usize,
}

impl Decision {
    /// The kind of enforcement: the words before the first period, e.g. `konstrukcja i test`.
    pub fn kind(&self) -> &str {
        self.enforced_by
            .split('.')
            .next()
            .unwrap_or_default()
            .trim()
    }

    /// A test enforces the decision: its kind names `test`.
    pub fn is_enforced_by_a_test(&self) -> bool {
        self.kind().split_whitespace().any(|word| word == "test")
    }

    /// The numbers of the rules (`R`) or tests (`T`) that `enforced-by` names.
    pub fn named(&self, letter: char) -> Vec<u16> {
        mentions(&self.enforced_by, letter)
            .into_iter()
            .map(|(number, _)| number)
            .collect()
    }
}

/// A rule or test a chapter names, at its line.
pub struct Mention {
    pub number: u16,
    pub file: String,
    pub line: usize,
}

pub struct Spec {
    pub decisions: Vec<Decision>,
    /// Every `R-n` the chapters name.
    pub rules: Vec<Mention>,
    /// Every `T-n` the chapters name.
    pub tests: Vec<Mention>,
}

impl Spec {
    pub fn read(root: &Path) -> Result<Self, ToolError> {
        let chapters = root.join("chapters");
        if !chapters.is_dir() {
            return Err(ToolError(format!(
                "x-spec is not at {}: lay it beside x with `mctl sync --path \
                 mirrorboards/mirrorboards-x/x-spec`, or give its directory with --spec",
                root.display()
            )));
        }

        let mut spec = Spec {
            decisions: Vec::new(),
            rules: Vec::new(),
            tests: Vec::new(),
        };

        for path in files_under(&chapters, ".typ")? {
            let text = read_text(&path)?;
            let file = format!("chapters/{}", crate::repository::file_name(&path));

            spec.decisions.extend(decisions_of(&text, &file)?);
            for (letter, mentioned) in [('R', &mut spec.rules), ('T', &mut spec.tests)] {
                mentioned.extend(mentions(&text, letter).into_iter().map(|(number, offset)| {
                    Mention {
                        number,
                        file: file.clone(),
                        line: line_at(&text, offset),
                    }
                }));
            }
        }

        Ok(spec)
    }

    pub fn decision(&self, id: &str) -> Option<&Decision> {
        self.decisions.iter().find(|decision| decision.id == id)
    }
}

/// The decisions of one chapter: every `#decision("X-n", …, stage: "…", enforced-by: […], …)`,
/// where `stage:` is optional, opens its own line and stands between the id and `enforced-by:`.
fn decisions_of(text: &str, file: &str) -> Result<Vec<Decision>, ToolError> {
    const OPENING: &str = "#decision(";
    const STAGE: &str = "stage:";
    const ENFORCED_BY: &str = "enforced-by:";

    let mut decisions = Vec::new();
    let mut rest = 0;

    while let Some(found) = text[rest..].find(OPENING) {
        let start = rest + found + OPENING.len();
        let unreadable = || {
            ToolError(format!(
                "{file}:{}: a decision x-check cannot read",
                line_at(text, start)
            ))
        };

        let id_start = start + text[start..].find('"').ok_or_else(unreadable)? + 1;
        let id_end = id_start + text[id_start..].find('"').ok_or_else(unreadable)?;
        let id = text[id_start..id_end].to_owned();

        let field = id_end + text[id_end..].find(ENFORCED_BY).ok_or_else(unreadable)?;
        // The field opens its own line, so a `stage:` inside the title or a note is no field.
        let stage_field = text[id_end..field]
            .match_indices(STAGE)
            .map(|(found, _)| id_end + found)
            .find(|at| {
                text[..*at]
                    .rsplit('\n')
                    .next()
                    .is_some_and(|before| before.trim().is_empty())
            });
        let stage = match stage_field {
            None => None,
            Some(at) => {
                let after = at + STAGE.len();
                let value = text[after..field].trim_start();
                let value = value.strip_prefix('"').ok_or_else(unreadable)?;
                let end = value.find('"').ok_or_else(unreadable)?;
                let stage = value[..end].trim();
                if stage.is_empty() {
                    return Err(unreadable());
                }
                Some(stage.to_owned())
            }
        };
        let open = field + text[field..].find('[').ok_or_else(unreadable)?;
        let close = matching_bracket(text, open).ok_or_else(unreadable)?;

        decisions.push(Decision {
            id,
            enforced_by: text[open + 1..close]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            stage,
            file: file.to_owned(),
            line: line_at(text, start),
        });
        rest = close;
    }

    Ok(decisions)
}

/// The `]` that closes the `[` at `open`, skipping raw text in backticks.
fn matching_bracket(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut in_raw = false;

    for (offset, character) in text[open..].char_indices() {
        match character {
            '`' => in_raw = !in_raw,
            '[' if !in_raw => depth += 1,
            ']' if !in_raw => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }

    None
}

/// Every `<letter>-<number>` of a text, not inside a longer word, with its byte offset.
pub fn mentions(text: &str, letter: char) -> Vec<(u16, usize)> {
    let prefix = format!("{letter}-");
    let mut found = Vec::new();

    for (offset, _) in text.match_indices(&prefix) {
        let stands_alone = text[..offset]
            .chars()
            .next_back()
            .is_none_or(|before| !before.is_alphanumeric());
        let digits: String = text[offset + prefix.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();

        if let (true, Ok(number)) = (stands_alone, digits.parse::<u16>()) {
            found.push((number, offset));
        }
    }

    found
}

fn line_at(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAPTER: &str = r#"
#decision(
  "X-11",
  [Działający to jawnie wskazany klucz],
  status: accepted-by-owner("2026-12-08"),
  enforced-by: [konstrukcja i test. Przebieg nie ma domyślnego klucza; operacja z
    `identity = "required"` bez `--key` kończy się kodem `key_required` (T-7).],
)[
  Treść, która wspomina R-3 i ATR-4.
]

#decision(
  "X-20",
  [Jedna lista],
  status: accepted-by-owner("2026-12-08"),
  enforced-by: [narzędzie. Sprawdzarka odrzuca test z listy, którego nie ma (R-16).],
)[Treść.]

#decision(
  "X-33",
  [Decyzja przyjęta, jeszcze niezbudowana],
  status: accepted-by-owner("2026-12-11", note: [Wiersz XS-40 z xs3-spec.]),
  stage: "XS3 1a",
  enforced-by: [test. Scenariusz sprawdzi to w etapie budowy.],
)[Treść.]
"#;

    #[test]
    fn a_decision_gives_its_enforcement_and_what_it_names() {
        let decisions = decisions_of(CHAPTER, "chapters/x.typ").unwrap();

        assert_eq!(decisions.len(), 3);
        assert_eq!(decisions[0].id, "X-11");
        assert_eq!(decisions[0].kind(), "konstrukcja i test");
        assert!(decisions[0].is_enforced_by_a_test());
        assert_eq!(decisions[0].named('T'), [7]);
        assert_eq!(decisions[0].line, 2);
    }

    #[test]
    fn a_test_named_after_the_kind_does_not_make_a_decision_one_a_test_enforces() {
        let decisions = decisions_of(CHAPTER, "chapters/x.typ").unwrap();

        assert_eq!(decisions[1].kind(), "narzędzie");
        assert!(!decisions[1].is_enforced_by_a_test());
        assert_eq!(decisions[1].named('R'), [16]);
    }

    #[test]
    fn a_decision_with_a_stage_gives_it_and_one_without_gives_none() {
        let decisions = decisions_of(CHAPTER, "chapters/x.typ").unwrap();

        assert_eq!(decisions[0].stage, None);
        assert_eq!(decisions[1].stage, None);
        assert_eq!(decisions[2].id, "X-33");
        assert_eq!(decisions[2].stage.as_deref(), Some("XS3 1a"));
        assert!(decisions[2].is_enforced_by_a_test());
        assert!(decisions[2].named('T').is_empty());
    }

    #[test]
    fn a_stage_inside_a_note_is_no_field() {
        let chapter = "#decision(\n  \"X-33\",\n  [Decyzja],\n  status: accepted-by-owner(\"2026-12-11\", note: [stage: \"XS3 1a\"]),\n  \
                       enforced-by: [test. Scenariusz.],\n)[Treść.]\n";

        assert_eq!(
            decisions_of(chapter, "chapters/x.typ").unwrap()[0].stage,
            None
        );
    }

    #[test]
    fn a_stage_without_a_quoted_name_is_unreadable() {
        for stage in ["stage: XS3,", "stage: \"\","] {
            let chapter = format!(
                "#decision(\n  \"X-33\",\n  [Decyzja],\n  status: accepted-by-owner(\"2026-12-11\"),\n  \
                 {stage}\n  enforced-by: [test. Scenariusz.],\n)[Treść.]\n"
            );

            assert!(decisions_of(&chapter, "chapters/x.typ").is_err(), "{stage}");
        }
    }

    #[test]
    fn a_mention_inside_a_longer_word_is_none() {
        let numbers: Vec<u16> = mentions(CHAPTER, 'R').into_iter().map(|(n, _)| n).collect();

        assert_eq!(numbers, [3, 16]);
    }
}
