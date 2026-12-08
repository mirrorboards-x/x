//! R-20: the `clippy.toml` of the framework and of the routers carries the whole lists of
//! decision X-8 (`CLIPPY_LISTS`), and clippy with `-D warnings` in `bin/check-all.sh` refuses
//! what they name. No crate of those layers hides its layer's file with a `clippy.toml` of its
//! own, and no code there switches the lints off with `allow` or `expect`.

use std::path::Path;

use syn::visit::Visit;

use crate::context::Context;
use crate::lists::{CLIPPY_LAYERS, CLIPPY_LISTS};
use crate::report::{Finding, ToolError};
use crate::repository::{crate_rust_files, read_text};
use crate::rust_source::{line_of, parse_rust_file};

const RULE: u16 = 20;

const CLIPPY_FILES: &[&str] = &["clippy.toml", ".clippy.toml"];

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for layer in CLIPPY_LAYERS {
        let configuration = context
            .repository
            .layer_directory(*layer)
            .join("clippy.toml");
        check_configuration(context, &configuration, &mut findings)?;

        for crate_directory in context.crates_of(*layer)? {
            for name in CLIPPY_FILES {
                let own = crate_directory.join(name);
                if own.is_file() {
                    findings.push(
                        Finding::new(
                            RULE,
                            context.display(&own),
                            None,
                            format!("the crate's own `{name}` hides the lists of its layer"),
                        )
                        .with_fix(
                            "remove it; the layer's clippy.toml holds for every crate of the layer",
                        ),
                    );
                }
            }

            for path in crate_rust_files(&crate_directory)? {
                let file = parse_rust_file(&path)?;
                let mut switches = Switches::default();
                switches.visit_file(&file.syntax);

                for (line, lint) in switches.found {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(line),
                        format!("the code switches off `clippy::{lint}`"),
                    ));
                }
            }
        }
    }

    Ok(findings)
}

/// Every path of every list is in the layer's `clippy.toml`.
fn check_configuration(
    context: &Context,
    configuration: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), ToolError> {
    if !configuration.is_file() {
        findings.push(Finding::new(
            RULE,
            context.display(configuration),
            None,
            "missing from the layout".to_owned(),
        ));
        return Ok(());
    }

    let text = read_text(configuration)?;
    let table: toml::Table = text
        .parse()
        .map_err(|error| ToolError(format!("cannot parse {}: {error}", configuration.display())))?;

    for list in CLIPPY_LISTS {
        let present: Vec<&str> = table
            .get(list.key)
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| match entry {
                toml::Value::String(path) => Some(path.as_str()),
                toml::Value::Table(entry) => entry.get("path").and_then(toml::Value::as_str),
                _ => None,
            })
            .collect();

        for path in list.paths {
            if !present.contains(path) {
                findings.push(Finding::new(
                    RULE,
                    context.display(configuration),
                    None,
                    format!("`{}` lacks `{path}`", list.key),
                ));
            }
        }
    }

    Ok(())
}

/// The lints of the lists that a file's attributes switch off.
#[derive(Default)]
struct Switches {
    found: Vec<(usize, &'static str)>,
}

impl<'ast> Visit<'ast> for Switches {
    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        let syn::Meta::List(list) = &attribute.meta else {
            return;
        };
        let switches_off = ["allow", "expect", "warn"]
            .iter()
            .any(|level| list.path.is_ident(level));
        if !switches_off {
            return;
        }

        let lints = list.tokens.to_string().replace(' ', "");
        for clippy_list in CLIPPY_LISTS {
            let named = lints
                .split(',')
                .any(|lint| lint == format!("clippy::{}", clippy_list.lint));
            if named {
                let line = list
                    .path
                    .segments
                    .first()
                    .map(|segment| line_of(segment.ident.span()))
                    .unwrap_or_default();
                self.found.push((line, clippy_list.lint));
            }
        }
    }
}
