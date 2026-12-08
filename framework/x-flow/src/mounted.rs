//! A mounted router: a neutral router with its two ports types, filled from the ports of each
//! call, behind one interface that knows no router type. A query gets the reading ports and a
//! command the full ones (decision X-7).

use std::marker::PhantomData;

use korea_core::SchemaRef;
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
    /// The fields of the request that name a key of the signer: those of the type `KeyLabel`
    /// or `Option<KeyLabel>`, as the request's schema says (decision X-11).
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

/// The operations of the router `R`, each with a command's plan and its consent.
fn mounted_operations<R: NeutralRouter>() -> Vec<MountedOperation> {
    let operations = R::operations();

    operations
        .iter()
        .map(|operation| {
            let plan = match operation.kind {
                Transport::Command => command_plan::<R>(operation, &operations),
                Transport::Query | Transport::Stream => None,
            };

            let operation_id = operation.operation_id(R::NAMESPACE);
            let key_fields = key_fields_of(&operation_id, &operation.description.request);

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

/// The fields of a request whose schema is the key label's, alone or with `null`: the fields of
/// the types `KeyLabel` and `Option<KeyLabel>`, which name a key of the signer. They follow
/// from the request's types, so no router lists them. A field that holds labels in any other
/// shape, e.g. a list, is a mistake of the router the flow cannot resolve, so mounting it
/// panics.
fn key_fields_of(operation_id: &str, request: &SchemaRef) -> Vec<String> {
    let reference = format!("#/components/schemas/{}", KeyLabel::SCHEMA_NAME);
    let is_label = |schema: &Value| schema.get("$ref").and_then(Value::as_str) == Some(&reference);
    let is_null = |schema: &Value| schema.get("type").and_then(Value::as_str) == Some("null");

    request
        .object_properties()
        .into_iter()
        .filter_map(|(name, schema)| {
            let alternatives = schema.get("oneOf").and_then(Value::as_array);
            let names_a_key = is_label(&schema)
                || matches!(
                    alternatives.map(Vec::as_slice),
                    Some([first, second])
                        if (is_null(first) && is_label(second))
                            || (is_label(first) && is_null(second))
                );
            if names_a_key {
                return Some(name);
            }

            assert!(
                !schema.to_string().contains(&reference),
                "the field `{name}` of the request of {operation_id} holds key labels in a shape \
                 the call flow does not resolve; a field that names a key is `KeyLabel` or \
                 `Option<KeyLabel>` (decision X-11)"
            );
            None
        })
        .collect()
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
