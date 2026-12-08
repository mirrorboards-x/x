//! R-7: every operation has at least one example, and every example belongs to an operation
//! (decision X-19). The operation `src/routes/<groups…>/<_kind>/<name>.rs` has its examples in
//! `examples/<groups…>/<_kind>/<name>/*.json`.

use std::collections::BTreeSet;
use std::path::Path;

use crate::context::Context;
use crate::lists::Layer;
use crate::report::{Finding, ToolError};
use crate::repository::{files_under, rust_files_under};

const RULE: u16 = 7;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for router in context.crates_of(Layer::Routers)? {
        let routes = router.join("src/routes");
        let examples = router.join("examples");

        let operations: BTreeSet<String> = rust_files_under(&routes)?
            .iter()
            .map(|file| relative(&routes, file).trim_end_matches(".rs").to_owned())
            .collect();
        let examples_of: Vec<(String, std::path::PathBuf)> = files_under(&examples, "")?
            .into_iter()
            .map(|file| {
                let operation = file
                    .parent()
                    .map(|directory| relative(&examples, directory))
                    .unwrap_or_default();
                (operation, file)
            })
            .collect();

        for operation in &operations {
            let has_an_example = examples_of.iter().any(|(of, file)| {
                of == operation
                    && file
                        .extension()
                        .is_some_and(|extension| extension == "json")
            });
            if !has_an_example {
                findings.push(Finding::new(
                    RULE,
                    context.display(&routes.join(format!("{operation}.rs"))),
                    None,
                    format!("the operation `{operation}` has no example"),
                ));
            }
        }

        for (operation, file) in &examples_of {
            let is_json = file
                .extension()
                .is_some_and(|extension| extension == "json");
            if !is_json {
                findings.push(Finding::new(
                    RULE,
                    context.display(file),
                    None,
                    "an example is a `.json` file".to_owned(),
                ));
            } else if !operations.contains(operation) {
                findings.push(Finding::new(
                    RULE,
                    context.display(file),
                    None,
                    format!("the example belongs to no operation: there is no `src/routes/{operation}.rs`"),
                ));
            }
        }
    }

    Ok(findings)
}

/// The path under `base`, with `/`.
fn relative(base: &Path, path: &Path) -> String {
    let inside = path.strip_prefix(base).unwrap_or(path);

    inside
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}
