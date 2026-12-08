//! R-12: the port traits of x-ports come from the closed list (decision X-6). Every trait of the
//! list is in x-ports, and a public trait of x-ports outside the list is no port: a host or a
//! port implementation that implements one is refused. Other public traits of x-ports serve the
//! routers, like `FromCallPorts`.

use crate::context::Context;
use crate::lists::{Layer, PORT_INTERFACES, PORTS};
use crate::report::{Finding, ToolError};
use crate::repository::rust_files_under;
use crate::rust_source::{line_of, parse_rust_file, trait_implementations};

const RULE: u16 = 12;

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    let interfaces = context
        .repository
        .layer_directory(Layer::Framework)
        .join(PORT_INTERFACES);
    let listed: Vec<&str> = PORTS
        .iter()
        .flat_map(|port| port.traits.iter().copied())
        .collect();

    let mut public_traits = Vec::new();
    for path in rust_files_under(&interfaces.join("src"))? {
        let file = parse_rust_file(&path)?;
        for item in &file.syntax.items {
            if let syn::Item::Trait(declared) = item
                && matches!(declared.vis, syn::Visibility::Public(_))
            {
                public_traits.push((
                    declared.ident.to_string(),
                    path.clone(),
                    line_of(declared.ident.span()),
                ));
            }
        }
    }

    for name in &listed {
        if !public_traits
            .iter()
            .any(|(declared, _, _)| declared == name)
        {
            findings.push(Finding::new(
                RULE,
                context.display(&interfaces),
                None,
                format!("the port trait `{name}` of the list is not in `{PORT_INTERFACES}`"),
            ));
        }
    }

    let unlisted: Vec<&String> = public_traits
        .iter()
        .map(|(name, _, _)| name)
        .filter(|name| !listed.contains(&name.as_str()))
        .collect();

    for layer in [Layer::Hosts, Layer::Ports] {
        for crate_directory in context.crates_of(layer)? {
            for path in rust_files_under(&crate_directory.join("src"))? {
                let file = parse_rust_file(&path)?;
                for implementation in trait_implementations(&file.syntax) {
                    if unlisted.contains(&&implementation.trait_name) {
                        findings.push(Finding::new(
                            RULE,
                            context.display(&path),
                            Some(implementation.line),
                            format!(
                                "{} implements `{}` of `{PORT_INTERFACES}`, which is no port of the list",
                                layer.name(),
                                implementation.trait_name
                            ),
                        ));
                    }
                }
            }
        }
    }

    Ok(findings)
}
