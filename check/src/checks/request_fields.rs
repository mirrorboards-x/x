//! R-9: no request field is named like a flag of the framework (decision X-17). The terminal
//! builds its commands from the contract snapshots, so they are what this rule reads: the
//! properties of every operation's request schema in `contracts/*.openapi.json`.

use serde_json::Value;

use crate::context::Context;
use crate::lists::FRAMEWORK_FLAGS;
use crate::report::{Finding, ToolError};
use crate::repository::{files_under, line_containing, read_text};

const RULE: u16 = 9;

const CONTRACT_SUFFIX: &str = ".openapi.json";

pub fn check(context: &Context) -> Result<Vec<Finding>, ToolError> {
    let mut findings = Vec::new();

    for contract in files_under(&context.root().join("contracts"), CONTRACT_SUFFIX)? {
        let text = read_text(&contract)?;
        let document: Value = serde_json::from_str(&text)
            .map_err(|error| ToolError(format!("cannot parse {}: {error}", contract.display())))?;

        for (operation_id, field) in request_fields(&document) {
            if !FRAMEWORK_FLAGS.contains(&field.as_str()) {
                continue;
            }

            findings.push(Finding::new(
                RULE,
                context.display(&contract),
                line_containing(&text, &format!("\"{field}\":")),
                format!("the request of `{operation_id}` has the field `{field}`, a flag of the framework"),
            ));
        }
    }

    Ok(findings)
}

/// Every field of every operation's request, with the operation's id.
fn request_fields(document: &Value) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let Some(paths) = document["paths"].as_object() else {
        return fields;
    };

    for item in paths.values() {
        let Some(methods) = item.as_object() else {
            continue;
        };

        for operation in methods.values() {
            let operation_id = operation["operationId"].as_str().unwrap_or_default();
            let schema = &operation["requestBody"]["content"]["application/json"]["schema"];
            let schema = resolve(document, schema);

            for field in schema["properties"]
                .as_object()
                .into_iter()
                .flat_map(|p| p.keys())
            {
                fields.push((operation_id.to_owned(), field.clone()));
            }
        }
    }

    fields
}

/// The schema a `$ref` names, or the schema itself.
fn resolve<'a>(document: &'a Value, schema: &'a Value) -> &'a Value {
    let Some(reference) = schema["$ref"].as_str() else {
        return schema;
    };

    reference
        .strip_prefix("#/")
        .map(|pointer| format!("/{pointer}"))
        .and_then(|pointer| document.pointer(&pointer))
        .unwrap_or(&Value::Null)
}
