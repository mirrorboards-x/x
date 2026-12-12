//! A mounted router: a neutral router with its two ports types, filled from the ports of each
//! call, behind one interface that knows no router type. A query and a stream that reads get the
//! reading ports and a command and a stream that changes the full ones (decision X-7).

use std::collections::BTreeSet;
use std::marker::PhantomData;

use futures::StreamExt;
use korea_core::neutral::contract::{self, ContractError};
use korea_core::neutral::{
    CallError, CallFuture, Example, NeutralRouter, OperationDescription, PlanConsent,
    RouterOperation, STREAM_ENDED_WITHOUT_ANSWER, StreamPart, Value, ValueStream, plan_consent,
    plan_of,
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
    /// For a command and a stream that changes: its plan and whether running it needs consent,
    /// as the plan's type says. A stream without a plan only reads.
    pub plan: Option<ChangePlan>,
    /// The fields of the request that name a key of the signer: its top-level fields of the
    /// type `KeyLabel` or `Option<KeyLabel>`, as the request's schema says (decision X-11).
    pub key_fields: Vec<String>,
}

impl MountedOperation {
    /// Whether the operation changes something: a command, and a stream that has a plan. It
    /// runs on the full ports, after the plan and the person's consent.
    pub fn changes(&self) -> bool {
        match self.kind {
            Transport::Command => true,
            Transport::Stream => self.plan.is_some(),
            Transport::Query => false,
        }
    }
}

/// The plan of a command or of a stream that changes: the query of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangePlan {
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

    /// A stream that reads through Korea's registry, on the router's reading ports, filled from
    /// the call's: opens it and drives it to its end, handing each item to `on_item`, and gives
    /// the answer that ends it or its error. The stream is never dropped before its end.
    fn subscribe<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
        on_item: &'a mut dyn FnMut(Value),
    ) -> CallFuture<'a>;

    /// A stream that changes, on the router's full ports; Korea computes its plan again on the
    /// reading ports when the request carries the plan's digest, before it opens the stream.
    fn subscribe_command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
        on_item: &'a mut dyn FnMut(Value),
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

    fn subscribe<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
        on_item: &'a mut dyn FnMut(Value),
    ) -> CallFuture<'a> {
        Box::pin(async move {
            let ports = R::Ports::from_call_ports_read(&ports.read());
            let stream =
                korea_core::neutral::subscribe::<R>(operation_id, context, &ports, request).await?;

            drive(stream, context, on_item).await
        })
    }

    fn subscribe_command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        ports: &'a CallPorts,
        request: Value,
        on_item: &'a mut dyn FnMut(Value),
    ) -> CallFuture<'a> {
        Box::pin(async move {
            let command_ports = R::CommandPorts::from_call_ports(ports);
            let ports = R::Ports::from_call_ports_read(&ports.read());
            let stream = korea_core::neutral::subscribe_command::<R>(
                operation_id,
                context,
                &ports,
                &command_ports,
                request,
            )
            .await?;

            drive(stream, context, on_item).await
        })
    }
}

/// Reads `stream` to its end and hands each item to `on_item`, as long as the call is not
/// cancelled: the stream is never dropped while it waits. Its ports end it with `cancelled` at
/// their next wait, after they recorded what they did, so a cancel stops the items going to the
/// host and nothing else (decision X-33). The answer or the error that ends it is the result.
async fn drive(
    mut stream: ValueStream<'_>,
    context: &CallContext,
    on_item: &mut dyn FnMut(Value),
) -> Result<Value, CallError> {
    while let Some(part) = stream.next().await {
        match part? {
            StreamPart::Item(item) => {
                if !context.cancellation().is_cancelled() {
                    on_item(item);
                }
                // A stream is a producer and a consumer in one task, which pass items to each
                // other without waiting. Each item gives the executor its turn, so the other
                // tasks of a native host (a `cancel` message of the engine among them) run
                // between two items. On WASM that is a microtask: no event of the page runs
                // between two items, so a stream that waits at no port still holds the page, and
                // a cancel from a page's event cannot reach it before it ends.
                give_the_executor_its_turn().await;
            }
            StreamPart::Response(response) => return Ok(response),
        }
    }

    Err(CallError::new(
        STREAM_ENDED_WITHOUT_ANSWER.kind,
        STREAM_ENDED_WITHOUT_ANSWER.code,
        "the stream ended with neither its response nor an error",
    ))
}

/// The operations of the router `R`, each with the plan and consent of a command or of a stream
/// that changes, and the fields of its request that name keys, found in the schemas of the
/// router's contract. A router whose contract cannot be written is a mistake of its build, so
/// mounting it panics.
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
                Transport::Command | Transport::Stream => {
                    plan_of_a_change::<R>(operation, &operations)
                }
                Transport::Query => None,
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
/// a top-level property whose schema is the key label's (`KeyLabel`), the key label's or `null`
/// (`Option<KeyLabel>`), or the key label's as its one alternative. They follow from the
/// request's types, so no router lists them.
///
/// A schema is the key label's by a reference to its component or, where utoipa inlined it (a
/// tuple, `#[schema(inline)]`), by its format, [`KeyLabel::SCHEMA_FORMAT`]. A request that is a
/// reference is the schema it points at. The scan resolves every `$ref` through the contract's
/// `components`, a reference to a component the contract lacks panics, and descends into
/// `properties`, `items`, `prefixItems`, `allOf`, `oneOf`, `anyOf` and `additionalProperties`,
/// once per component, so a recursive schema ends; the request itself is a component like any
/// other, so a request that holds itself is walked below its top level too. A key label
/// anywhere else, e.g. in a nested object (`Option<Nested>` with `Nested { key: KeyLabel }`), in
/// a list (`Vec<KeyLabel>`), in a tuple (`(KeyLabel, u8)`), in a flattened struct (`allOf`), in
/// another alternative (`oneOf`) or in a request below its top level, is a mistake of the router
/// the flow cannot resolve, so mounting it panics: the flow fails closed rather than let an
/// operation sign with a key it did not resolve (decision X-11).
fn key_fields_of(
    operation_id: &str,
    request: &str,
    components: &serde_json::Map<String, Value>,
) -> Vec<String> {
    let reference = format!("{COMPONENTS}{}", KeyLabel::SCHEMA_NAME);
    let mut scan = LabelScan {
        operation_id,
        reference: &reference,
        components,
        visited: BTreeSet::new(),
    };
    let is_null = |schema: &Value| schema.get("type").and_then(Value::as_str) == Some("null");
    let names_a_key = |schema: &Value| {
        let alternatives = schema.get("oneOf").and_then(Value::as_array);

        scan.is_label(schema)
            || match alternatives.map(Vec::as_slice) {
                Some([only]) => scan.is_label(only),
                Some([first, second]) => {
                    (is_null(first) && scan.is_label(second))
                        || (scan.is_label(first) && is_null(second))
                }
                _ => false,
            }
    };

    let schema = scan.request_schema(request);
    let mut key_fields = Vec::new();
    let mut other_fields = Vec::new();
    let mut other_keywords = Vec::new();
    for (keyword, value) in schema.as_object().into_iter().flatten() {
        if keyword != "properties" {
            other_keywords.push((keyword, value));
            continue;
        }

        for (name, field) in value.as_object().into_iter().flatten() {
            if names_a_key(field) {
                key_fields.push(name.clone());
            } else {
                other_fields.push((name, field));
            }
        }
    }

    for (keyword, value) in other_keywords {
        scan.refuse_labels_in(keyword, value, &format!("its `{keyword}`"));
    }
    for (name, field) in other_fields {
        scan.refuse_labels_in_schema(field, &format!("its field `{name}`"));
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

impl<'a> LabelScan<'a> {
    /// Whether `schema` is the key label's: a reference to its component, or a copy of it,
    /// which its format marks.
    fn is_label(&self, schema: &Value) -> bool {
        schema.get("$ref").and_then(Value::as_str) == Some(self.reference)
            || schema.get("format").and_then(Value::as_str) == Some(KeyLabel::SCHEMA_FORMAT)
    }

    /// The component `target` refers to; a reference the contract does not resolve panics.
    fn component(&self, target: &str) -> (String, &'a Value) {
        let name = target.strip_prefix(COMPONENTS).unwrap_or(target);
        let components = self.components;
        let component = components.get(name).unwrap_or_else(|| {
            panic!(
                "the request of {} refers to `{target}`, which the contract's components lack; \
                 the call flow cannot tell which keys it names (decision X-11)",
                self.operation_id
            )
        });

        (name.to_owned(), component)
    }

    /// The schema of the request component `request`, its references followed: a request that
    /// is a reference is the schema it points at.
    fn request_schema(&self, request: &str) -> Value {
        let (_, mut schema) = self.component(&format!("{COMPONENTS}{request}"));
        let mut followed = BTreeSet::from([request.to_owned()]);

        while let Some(target) = schema.get("$ref").and_then(Value::as_str) {
            let (name, component) = self.component(target);
            assert!(
                followed.insert(name),
                "the request of {} is a reference that leads back to itself",
                self.operation_id
            );
            schema = component;
        }

        schema.clone()
    }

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
            "allOf" | "oneOf" | "anyOf" | "prefixItems" => {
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
        assert!(
            !self.is_label(schema),
            "the request of {} holds a key label in {place}, a shape the call flow does not \
             resolve; a key label is a top-level field of the request, `KeyLabel` or \
             `Option<KeyLabel>` (decision X-11)",
            self.operation_id
        );

        if let Some(target) = schema.get("$ref").and_then(Value::as_str) {
            let (name, component) = self.component(target);
            if self.visited.insert(name) {
                self.refuse_labels_in_schema(component, place);
            }
        }

        for (keyword, value) in schema.as_object().into_iter().flatten() {
            self.refuse_labels_in(keyword, value, place);
        }
    }
}

/// The plan of a command, or of a stream that has one: the query of the same name, with the
/// consent its type says.
fn plan_of_a_change<R: NeutralRouter>(
    change: &RouterOperation<R>,
    operations: &[RouterOperation<R>],
) -> Option<ChangePlan> {
    let plan = plan_of(change, operations)?;
    let consent = plan_consent(&plan.output)?;

    Some(ChangePlan {
        operation_id: plan.operation_id(R::NAMESPACE),
        consent,
    })
}

/// Pending once, with the waker woken at once: the task goes to the back of the executor's
/// queue and every task already there runs first. It needs no runtime. Natively that lets other
/// tasks run; on WASM the wake is a microtask, which runs before any event of the page.
async fn give_the_executor_its_turn() {
    let mut given = false;

    std::future::poll_fn(|task| {
        if given {
            return std::task::Poll::Ready(());
        }
        given = true;
        task.waker().wake_by_ref();

        std::task::Poll::Pending
    })
    .await;
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, Value, json};

    use super::key_fields_of;

    /// The key label's schema as utoipa copies it where it inlines it: its format marks it.
    fn inlined_label() -> Value {
        json!({"type": "string", "format": "key-label", "pattern": "^[a-z][a-z0-9_-]{0,79}$"})
    }

    /// The components of a contract: `schemas`, and the key label's own schema.
    fn components(schemas: Value) -> Map<String, Value> {
        let mut components = schemas.as_object().unwrap().clone();
        components.insert("KeyLabel".to_owned(), inlined_label());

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

    /// An inlined label (`#[schema(inline)]`), optional or as utoipa wraps a required one, the
    /// one alternative of a `oneOf`, is a key field like a referenced one.
    #[test]
    fn an_inlined_label_is_a_key_field() {
        let fields = scan(json!({"Request": {"type": "object", "properties": {
            "optional": optional(inlined_label()),
            "required": {"oneOf": [inlined_label()]},
        }}}));

        assert_eq!(fields, ["optional", "required"]);
    }

    #[test]
    #[should_panic(expected = "a key label in its field `pair`")]
    fn a_label_in_a_tuple_panics() {
        scan(json!({"Request": {"type": "object", "properties": {
            "pair": {
                "type": ["array", "null"],
                "prefixItems": [inlined_label(), {"type": "integer"}],
                "items": false,
            },
        }}}));
    }

    #[test]
    #[should_panic(expected = "a key label in its field `children`")]
    fn a_label_below_the_top_level_of_a_request_that_holds_itself_panics() {
        scan(json!({
            "Request": {"type": "object", "properties": {
                "key": label(),
                "children": {"type": "array", "items": reference("Request")},
            }},
        }));
    }

    #[test]
    fn a_request_that_is_a_reference_is_the_schema_it_points_at() {
        let fields = scan(json!({
            "Request": reference("Inner"),
            "Inner": {"type": "object", "properties": {"key": label()}},
        }));

        assert_eq!(fields, ["key"]);
    }

    #[test]
    #[should_panic(
        expected = "refers to `#/components/schemas/Request`, which the contract's \
                               components lack"
    )]
    fn a_request_the_components_lack_panics() {
        scan(json!({"Other": {"type": "object"}}));
    }

    #[test]
    #[should_panic(
        expected = "refers to `#/components/schemas/Missing`, which the contract's \
                               components lack"
    )]
    fn a_reference_the_components_lack_panics() {
        scan(json!({"Request": {"type": "object", "properties": {
            "nested": optional(reference("Missing")),
        }}}));
    }
}
