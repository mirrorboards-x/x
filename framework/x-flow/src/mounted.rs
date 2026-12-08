//! A mounted router: a neutral router with its two ports types, filled from the ports of each
//! call, behind one interface that knows no router type. A query gets the reading ports and a
//! command the full ones (decision X-7).

use std::collections::BTreeSet;
use std::marker::PhantomData;

use korea_core::neutral::contract::{self, ContractError};
use korea_core::neutral::{
    CallError, CallFuture, Example, NeutralRouter, OperationDescription, PlanConsent,
    RouterOperation, Value, plan_consent, plan_of,
};
use korea_core::routing::Transport;
use x_core::{CallContext, KeyLabel};
use x_ports::port_set::{CallPorts, FromCallPorts, FromCallPortsRead};

/// An operation of a mounted router, as a host sees it: what the contract says, never its
/// handler.
#[derive(Debug, Clone)]
pub struct MountedOperation {
    /// The id in the contract, e.g. `identity.query.show`.
    pub operation_id: String,
    pub kind: Transport,
    pub description: OperationDescription,
    pub examples: &'static [Example],
    /// Checks a request as the call will, without running the operation.
    pub validate_request: fn(Value) -> Result<(), CallError>,
    /// For a command: its plan and whether running it needs consent, as the plan's type says.
    pub plan: Option<CommandPlan>,
    /// The fields of the request that name a key of the signer: its top-level fields of the
    /// type `KeyLabel` or `Option<KeyLabel>`, as the request's schema says (decision X-11).
    pub key_fields: Vec<String>,
}

/// The plan of a command: the query of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    /// The id in the contract, e.g. `identity.query.create`.
    pub operation_id: String,
    pub consent: PlanConsent,
}

/// One router's contract: a host's contract is the sum of these, and a host adds nothing.
#[derive(Debug, Clone)]
pub struct RouterContract {
    pub namespace: &'static str,
    /// The contract as JSON text in Korea's canonical form, the same in every build.
    pub json: String,
    /// The SHA-256 of the canonical form in hex, as the router's snapshot records it.
    pub sha256: String,
}

/// What the flow needs of a router, whatever its type.
pub(crate) trait MountedRouter {
    fn namespace(&self) -> &'static str;

    fn operations(&self) -> &[MountedOperation];

    fn contract(&self) -> Result<RouterContract, ContractError>;

    /// A query through Korea's registry, on the router's reading ports, filled from the call's.
    fn query<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
    ) -> CallFuture<'a>;

    /// A command through Korea's registry, on the router's full ports, filled from the call's;
    /// Korea computes its plan again on the reading ports when the request carries the plan's
    /// digest.
    fn command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
    ) -> CallFuture<'a>;
}

/// The router `R` with its operations as the flow sees them. It holds no ports: each call gets
/// its own, bound to the call's network and keys.
pub(crate) struct Router<R: NeutralRouter> {
    operations: Vec<MountedOperation>,
    router: PhantomData<fn() -> R>,
}

impl<R> Router<R>
where
    R: NeutralRouter<Context = CallContext>,
{
    pub(crate) fn mount() -> Self {
        Self {
            operations: mounted_operations::<R>(),
            router: PhantomData,
        }
    }
}

impl<R> MountedRouter for Router<R>
where
    R: NeutralRouter<Context = CallContext>,
    R::Ports: FromCallPortsRead,
    R::CommandPorts: FromCallPorts,
{
    fn namespace(&self) -> &'static str {
        R::NAMESPACE
    }

    fn operations(&self) -> &[MountedOperation] {
        &self.operations
    }

    fn contract(&self) -> Result<RouterContract, ContractError> {
        let canonical = contract::canonical::<R>()?;

        Ok(RouterContract {
            namespace: R::NAMESPACE,
            json: canonical.compact(),
            sha256: contract::sha256(&canonical),
        })
    }

    fn query<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
    ) -> CallFuture<'a> {
        Box::pin(async move {
            let ports = R::Ports::from_call_ports_read(&ports.read());

            korea_core::neutral::query::<R>(operation_id, context, &ports, request).await
        })
    }

    fn command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
    ) -> CallFuture<'a> {
        Box::pin(async move {
            let command_ports = R::CommandPorts::from_call_ports(ports);
            let ports = R::Ports::from_call_ports_read(&ports.read());

            korea_core::neutral::command::<R>(
                operation_id,
                context,
                &ports,
                &command_ports,
                request,
            )
            .await
        })
    }
}

/// The operations of the router `R`, each with a command's plan and its consent, and the fields
/// of its request that name keys, found in the schemas of the router's contract. A router whose
/// contract cannot be written is a mistake of its build, so mounting it panics.
fn mounted_operations<R: NeutralRouter>() -> Vec<MountedOperation> {
    let operations = R::operations();
    let document = contract::document::<R>()
        .unwrap_or_else(|error| panic!("the contract of `{}` fails: {error}", R::NAMESPACE));
    let document = serde_json::to_value(document).expect("a contract serializes to JSON");
    let components = document["components"]["schemas"]
        .as_object()
        .cloned()
        .unwrap_or_default();

    operations
        .iter()
        .map(|operation| {
            let plan = match operation.kind {
                Transport::Command => command_plan::<R>(operation, &operations),
                Transport::Query | Transport::Stream => None,
            };

            let operation_id = operation.operation_id(R::NAMESPACE);
            let key_fields = key_fields_of(
                &operation_id,
                &operation.description.request.name,
                &components,
            );

            MountedOperation {
                operation_id,
                kind: operation.kind,
                description: operation.description.clone(),
                examples: operation.examples,
                validate_request: operation.validate_request,
                plan,
                key_fields,
            }
        })
        .collect()
}

/// The fields of a request that name a key of the signer, found in the whole request schema:
/// a top-level property whose schema is the key label's (`KeyLabel`) or the key label's or
/// `null` (`Option<KeyLabel>`). They follow from the request's types, so no router lists them.
///
/// The scan resolves every `$ref` through the contract's `components` and descends into
/// `properties`, `items`, `allOf`, `oneOf`, `anyOf` and `additionalProperties`, once per schema,
/// so a recursive schema ends. A key label anywhere else, e.g. in a nested object
/// (`Option<Nested>` with `Nested { key: KeyLabel }`), in a list (`Vec<KeyLabel>`), in a
/// flattened struct (`allOf`) or in another alternative (`oneOf`), is a mistake of the router
/// the flow cannot resolve, so mounting it panics: the flow fails closed rather than let an
/// operation sign with a key it did not resolve (decision X-11).
fn key_fields_of(
    operation_id: &str,
    request: &str,
    components: &serde_json::Map<String, Value>,
) -> Vec<String> {
    let reference = format!("{COMPONENTS}{}", KeyLabel::SCHEMA_NAME);
    let is_label = |schema: &Value| schema.get("$ref").and_then(Value::as_str) == Some(&reference);
    let is_null = |schema: &Value| schema.get("type").and_then(Value::as_str) == Some("null");
    let names_a_key = |schema: &Value| {
        let alternatives = schema.get("oneOf").and_then(Value::as_array);

        is_label(schema)
            || matches!(
                alternatives.map(Vec::as_slice),
                Some([first, second])
                    if (is_null(first) && is_label(second)) || (is_label(first) && is_null(second))
            )
    };
    let mut scan = LabelScan {
        operation_id,
        reference: &reference,
        components,
        visited: BTreeSet::from([request.to_owned()]),
    };

    let schema = components.get(request).cloned().unwrap_or(Value::Null);
    let mut key_fields = Vec::new();
    for (keyword, value) in schema.as_object().into_iter().flatten() {
        if keyword != "properties" {
            scan.refuse_labels_in(keyword, value, &format!("its `{keyword}`"));
            continue;
        }

        for (name, field) in value.as_object().into_iter().flatten() {
            if names_a_key(field) {
                key_fields.push(name.clone());
            } else {
                scan.refuse_labels_in_schema(field, &format!("its field `{name}`"));
            }
        }
    }

    key_fields
}

/// Where a contract's components are referenced from.
const COMPONENTS: &str = "#/components/schemas/";

/// The walk of [`key_fields_of`] through every schema a request reaches, which panics at a key
/// label it finds.
struct LabelScan<'a> {
    operation_id: &'a str,
    reference: &'a str,
    components: &'a serde_json::Map<String, Value>,
    /// The components walked so far, so a recursive schema ends.
    visited: BTreeSet<String>,
}

impl LabelScan<'_> {
    /// The keyword `keyword` of a schema, with `value`, reached through `place` of the request:
    /// the keywords that hold schemas are walked; the others hold none.
    fn refuse_labels_in(&mut self, keyword: &str, value: &Value, place: &str) {
        match keyword {
            "properties" => {
                for schema in value
                    .as_object()
                    .into_iter()
                    .flat_map(|fields| fields.values())
                {
                    self.refuse_labels_in_schema(schema, place);
                }
            }
            "allOf" | "oneOf" | "anyOf" => {
                for schema in value.as_array().into_iter().flatten() {
                    self.refuse_labels_in_schema(schema, place);
                }
            }
            "items" | "additionalProperties" => self.refuse_labels_in_schema(value, place),
            _ => {}
        }
    }

    /// Panics at a key label in `schema`, reached through `place` of the request.
    fn refuse_labels_in_schema(&mut self, schema: &Value, place: &str) {
        if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
            assert!(
                target != self.reference,
                "the request of {} holds a key label in {place}, a shape the call flow does not \
                 resolve; a key label is a top-level field of the request, `KeyLabel` or \
                 `Option<KeyLabel>` (decision X-11)",
                self.operation_id
            );
            let name = target.strip_prefix(COMPONENTS).unwrap_or(target);
            let components = self.components;
            if self.visited.insert(name.to_owned())
                && let Some(component) = components.get(name)
            {
                self.refuse_labels_in_schema(component, place);
            }
        }

        for (keyword, value) in schema.as_object().into_iter().flatten() {
            self.refuse_labels_in(keyword, value, place);
        }
    }
}

fn command_plan<R: NeutralRouter>(
    command: &RouterOperation<R>,
    operations: &[RouterOperation<R>],
) -> Option<CommandPlan> {
    let plan = plan_of(command, operations)?;
    let consent = plan_consent(&plan.output)?;

    Some(CommandPlan {
        operation_id: plan.operation_id(R::NAMESPACE),
        consent,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::key_fields_of;

    /// The components of a contract: `schemas`, and the key label's own schema.
    fn components(schemas: Value) -> Map<String, Value> {
        let mut components = schemas.as_object().unwrap().clone();
        components.insert("KeyLabel".to_owned(), json!({"type": "string"}));

        components
    }

    fn label() -> Value {
        json!({"$ref": "#/components/schemas/KeyLabel"})
    }

    fn reference(name: &str) -> Value {
        json!({"$ref": format!("#/components/schemas/{name}")})
    }

    fn optional(schema: Value) -> Value {
        json!({"oneOf": [{"type": "null"}, schema]})
    }

    fn scan(schemas: Value) -> Vec<String> {
        key_fields_of("test.command.run", "Request", &components(schemas))
    }

    #[test]
    fn a_top_level_label_and_an_optional_one_are_key_fields() {
        let fields = scan(json!({"Request": {"type": "object", "properties": {
            "key": label(),
            "other": optional(label()),
            "name": {"type": "string"},
        }}}));

        assert_eq!(fields, ["key", "other"]);
    }

    #[test]
    #[should_panic(
        expected = "the request of test.command.run holds a key label in its field `nested`"
    )]
    fn a_label_in_a_nested_object_panics() {
        scan(json!({
            "Request": {"type": "object", "properties": {"nested": optional(reference("Nested"))}},
            "Nested": {"type": "object", "properties": {"key": label()}},
        }));
    }

    #[test]
    #[should_panic(expected = "a key label in its field `nested`")]
    fn a_label_in_a_list_of_nested_objects_panics() {
        scan(json!({
            "Request": {"type": "object", "properties": {
                "nested": optional(json!({"type": "array", "items": reference("Nested")})),
            }},
            "Nested": {"type": "object", "properties": {"key": label()}},
        }));
    }

    #[test]
    #[should_panic(expected = "a key label in its field `keys`")]
    fn a_list_of_labels_panics() {
        scan(json!({"Request": {"type": "object", "properties": {
            "keys": {"type": "array", "items": label()},
        }}}));
    }

    #[test]
    #[should_panic(expected = "a key label in its field `keys`")]
    fn a_map_of_labels_panics() {
        scan(json!({"Request": {"type": "object", "properties": {
            "keys": {"type": "object", "additionalProperties": label()},
        }}}));
    }

    #[test]
    #[should_panic(expected = "a key label in its `allOf`")]
    fn a_label_in_a_flattened_struct_panics() {
        scan(json!({
            "Request": {"allOf": [reference("Flattened"), {"type": "object", "properties": {}}]},
            "Flattened": {"type": "object", "properties": {"key": label()}},
        }));
    }

    #[test]
    #[should_panic(expected = "a key label in its field `either`")]
    fn a_label_among_other_alternatives_panics() {
        scan(json!({"Request": {"type": "object", "properties": {
            "either": {"oneOf": [label(), {"type": "integer"}]},
            "any": {"anyOf": [{"type": "null"}, {"type": "string"}]},
        }}}));
    }

    #[test]
    fn a_recursive_schema_without_a_label_ends() {
        let fields = scan(json!({
            "Request": {"type": "object", "properties": {"tree": reference("Tree"), "key": label()}},
            "Tree": {"type": "object", "properties": {
                "children": {"type": "array", "items": reference("Tree")},
            }},
        }));

        assert_eq!(fields, ["key"]);
    }

    #[test]
    #[should_panic(expected = "a key label in its field `tree`")]
    fn a_label_deep_in_a_recursive_schema_panics() {
        scan(json!({
            "Request": {"type": "object", "properties": {"tree": reference("Tree")}},
            "Tree": {"type": "object", "properties": {
                "children": {"type": "array", "items": reference("Tree")},
                "owner": optional(reference("Owner")),
            }},
            "Owner": {"type": "object", "properties": {"key": label()}},
        }));
    }
}
