//! R-23: only the router `key` takes the signer port (decision X-11). Every other router's
//! sources name nothing of the signer's module (`SIGNER_MODULE`), the macro calls' bodies
//! included, and none of its types holds a whole port set (`PORT_SET_TYPES`), from which it
//! could keep the signer under no type of that module. Such a router reaches the signer only
//! through the chain port, which signs with a key the call names. Its tests may use the signer:
//! they are no ports.

use syn::visit::{self, Visit};

use crate::context::Context;
use crate::lists::{Layer, PORT_SET_TYPES, SIGNER_MODULE, SIGNER_ROUTER, router_crate};
use crate::report::{Finding, ToolError};
use crate::repository::{file_name, rust_files_under};
use crate::rust_source::{Aliases, line_of, parse_rust_file, used_paths};

const RULE: u16 = 23;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for router in context.crates_of(Layer::Routers)? {
        if file_name(&router) == router_crate(SIGNER_ROUTER) {
            continue;
        }

        for path in rust_files_under(&router.join("src"))? {
            let file = parse_rust_file(&path)?;

            for used in used_paths(&file.syntax) {
                let joined = used.joined();
                if joined == SIGNER_MODULE || joined.starts_with(&format!("{SIGNER_MODULE}::")) {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(used.line),
                        format!("a router other than `{SIGNER_ROUTER}` names the signer port: `{joined}`"),
                    ));
                }
            }

            let mut holders = PortSetFields {
                aliases: Aliases::of(&file.syntax),
                found: Vec::new(),
            };
            holders.visit_file(&file.syntax);
            for (line, type_name) in holders.found {
                findings.push(Finding::new(
                    RULE,
                    context.display(&path),
                    Some(line),
                    format!(
                        "a router other than `{SIGNER_ROUTER}` holds a whole port set, \
                         `{type_name}`, and with it the signer"
                    ),
                ));
            }
        }
    }

    Ok(findings)
}

/// The fields of a file whose type names a port set: its line and the type's name.
struct PortSetFields {
    aliases: Aliases,
    found: Vec<(usize, String)>,
}

impl<'ast> Visit<'ast> for PortSetFields {
    fn visit_field(&mut self, field: &'ast syn::Field) {
        let mut types = TypePaths::default();
        types.visit_type(&field.ty);

        for path in types.paths {
            let resolved = self.aliases.resolve(&path);
            if let Some(name) = resolved.last()
                && PORT_SET_TYPES.contains(&name.as_str())
            {
                let line = line_of(path.segments[0].ident.span());
                self.found.push((line, name.clone()));
            }
        }

        visit::visit_field(self, field);
    }
}

/// Every path in a type.
#[derive(Default)]
struct TypePaths {
    paths: Vec<syn::Path>,
}

impl<'ast> Visit<'ast> for TypePaths {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.paths.push(path.clone());

        visit::visit_path(self, path);
    }
}
