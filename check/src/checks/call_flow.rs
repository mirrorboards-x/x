//! R-17: a host reaches the operations only through the call flow (decision X-14): it names
//! nothing of Korea's registry (`KOREA_REGISTRY`) and no route or `handler` of a router, the
//! bodies of macro calls included.
//!
//! Who builds a call context is no rule: no port of a call takes a context from the operation,
//! so a context built anywhere but the flow reaches no port and grants nothing.

use crate::context::Context;
use crate::lists::{KOREA_REGISTRY, Layer};
use crate::report::{Finding, ToolError};
use crate::repository::crate_rust_files;
use crate::rust_source::{parse_rust_file, used_paths};

const RULE: u16 = 17;

/// The module of a router that holds its operations.
const ROUTES: &str = "routes";
/// The function of an operation.
const HANDLER: &str = "handler";
/// A router crate as a path's first segment.
const ROUTER_CRATE_IN_PATHS: &str = "x_router_";

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for host in context.crates_of(Layer::Hosts)? {
        for path in crate_rust_files(&host)? {
            let file = parse_rust_file(&path)?;
            for used in used_paths(&file.syntax) {
                let joined = used.joined();
                let names_the_registry = KOREA_REGISTRY.iter().any(|registry| {
                    joined == *registry || joined.starts_with(&format!("{registry}::"))
                }) || joined == "korea_core::neutral::*";
                let names_an_operation = used
                    .segments
                    .first()
                    .is_some_and(|first| first.starts_with(ROUTER_CRATE_IN_PATHS))
                    && used
                        .segments
                        .iter()
                        .any(|segment| segment == ROUTES || segment == HANDLER);

                if names_the_registry || names_an_operation {
                    findings.push(Finding::new(
                        RULE,
                        context.display(&path),
                        Some(used.line),
                        format!("the host reaches an operation past the call flow: `{joined}`"),
                    ));
                }
            }
        }
    }

    Ok(findings)
}
