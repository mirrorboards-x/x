//! R-20: the `clippy.toml` of the framework and of the routers carries the whole lists of
//! decision X-8 (`CLIPPY_LISTS`), and clippy with `-D warnings` in `bin/check-all.sh` refuses
//! what they name. No crate of those layers hides its layer's file with a `clippy.toml` of its
//! own, and no code there switches the lints off with `allow`, `expect` or `warn`: not by name,
//! not by a group that holds them (`clippy::all`, `clippy::style`, … and `warnings`), and not
//! inside a `cfg_attr`. A finding names the lint and the item it is switched off on, so an
//! exception allows that one switch, never a whole file.

use std::path::Path;

use syn::parse::Parser as _;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{CLIPPY_GROUPS, CLIPPY_LAYERS, CLIPPY_LISTS, WARNINGS_GROUP};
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
                let mut switches = Switches {
                    items: vec![file_item(&path)],
                    found: Vec::new(),
                };
                switches.visit_file(&file.syntax);

                for (line, lint, item) in switches.found {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(line),
                        format!("the code switches off `{lint}` on {item}"),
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

/// The item a file's inner attributes are on: its module, or the crate at a crate's root.
fn file_item(path: &Path) -> String {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let is_a_binary = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|directory| directory == "bin");

    match stem.as_str() {
        "lib" | "main" => "the crate root".to_owned(),
        _ if is_a_binary => format!("the program `{stem}`"),
        "mod" => {
            let module = path
                .parent()
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("the module `{module}`")
        }
        _ => format!("the module `{stem}`"),
    }
}

/// The lints that switch off a lint of the lists, as an attribute names them: each list's lint,
/// the groups of clippy that hold them and `warnings`.
fn switches_off_a_list(lint: &str) -> bool {
    let compact = lint.replace(' ', "");
    let Some(clippy_lint) = compact.strip_prefix("clippy::") else {
        return compact == WARNINGS_GROUP;
    };

    CLIPPY_LISTS.iter().any(|list| list.lint == clippy_lint) || CLIPPY_GROUPS.contains(&clippy_lint)
}

/// Every lint of the lists a file's attributes switch off, with the item it is switched off on.
struct Switches {
    /// The items being read, the innermost last.
    items: Vec<String>,
    found: Vec<(usize, String, String)>,
}

impl Switches {
    /// The lints an attribute's meta switches off: `allow(…)`, `expect(…)` and `warn(…)`, also
    /// inside `cfg_attr(<condition>, …)`.
    fn read_meta(&mut self, meta: &syn::Meta) {
        let syn::Meta::List(list) = meta else {
            return;
        };
        let Ok(inner) =
            Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated.parse2(list.tokens.clone())
        else {
            return;
        };

        if list.path.is_ident("cfg_attr") {
            // The condition first, then the attributes it adds.
            for added in inner.iter().skip(1) {
                self.read_meta(added);
            }
            return;
        }

        let switches_off = ["allow", "expect", "warn"]
            .iter()
            .any(|level| list.path.is_ident(level));
        if !switches_off {
            return;
        }

        for lint in &inner {
            let syn::Meta::Path(lint) = lint else {
                continue;
            };
            let name = lint
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect::<Vec<_>>()
                .join("::");
            if switches_off_a_list(&name) {
                let line = lint
                    .segments
                    .first()
                    .map(|segment| line_of(segment.ident.span()))
                    .unwrap_or_default();
                let item = self.items.last().cloned().unwrap_or_default();
                self.found.push((line, name, item));
            }
        }
    }

    fn within(&mut self, item: String, read: impl FnOnce(&mut Self)) {
        self.items.push(item);
        read(self);
        self.items.pop();
    }
}

/// How a finding names an item.
fn item_name(item: &syn::Item) -> String {
    let named = |kind: &str, ident: &syn::Ident| format!("the {kind} `{ident}`");

    match item {
        syn::Item::Fn(function) => named("function", &function.sig.ident),
        syn::Item::Mod(module) => named("module", &module.ident),
        syn::Item::Struct(structure) => named("struct", &structure.ident),
        syn::Item::Enum(enumeration) => named("enum", &enumeration.ident),
        syn::Item::Union(union) => named("union", &union.ident),
        syn::Item::Trait(declared) => named("trait", &declared.ident),
        syn::Item::TraitAlias(alias) => named("trait", &alias.ident),
        syn::Item::Type(alias) => named("type", &alias.ident),
        syn::Item::Const(constant) => named("constant", &constant.ident),
        syn::Item::Static(value) => named("static", &value.ident),
        syn::Item::Impl(implementation) => {
            let type_name =
                crate::rust_source::type_name(&implementation.self_ty).unwrap_or_default();
            match &implementation.trait_ {
                Some((_, path, _)) => {
                    let trait_name = path
                        .segments
                        .last()
                        .map(|segment| segment.ident.to_string())
                        .unwrap_or_default();
                    format!("the impl of `{trait_name}` for `{type_name}`")
                }
                None => format!("the impl of `{type_name}`"),
            }
        }
        syn::Item::Macro(invocation) => match &invocation.ident {
            Some(ident) => named("macro", ident),
            None => "a macro call".to_owned(),
        },
        syn::Item::Use(_) => "an import".to_owned(),
        syn::Item::ExternCrate(external) => named("extern crate", &external.ident),
        syn::Item::ForeignMod(_) => "an extern block".to_owned(),
        _ => "an item".to_owned(),
    }
}

impl<'ast> Visit<'ast> for Switches {
    fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
        self.read_meta(&attribute.meta);
    }

    fn visit_item(&mut self, item: &'ast syn::Item) {
        self.within(item_name(item), |switches| {
            visit::visit_item(switches, item)
        });
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        let name = format!("the function `{}`", function.sig.ident);
        self.within(name, |switches| {
            visit::visit_impl_item_fn(switches, function)
        });
    }

    fn visit_trait_item_fn(&mut self, function: &'ast syn::TraitItemFn) {
        let name = format!("the function `{}`", function.sig.ident);
        self.within(name, |switches| {
            visit::visit_trait_item_fn(switches, function)
        });
    }
}
