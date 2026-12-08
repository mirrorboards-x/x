//! A mounted router: a neutral router with its two ports types, taken from the host's port set,
//! behind one interface that knows no router type. A query gets the reading ports and a command
//! the full ones (decision X-7).

use std::marker::PhantomData;

use korea_core::neutral::contract::{self, ContractError};
use korea_core::neutral::{
    CallError, CallFuture, Example, NeutralRouter, OperationDescription, PlanConsent,
    RouterOperation, Value, plan_consent, plan_of,
};
use korea_core::routing::Transport;
use x_core::CallContext;
use x_ports::port_set::{FromPortSet, FromPortSetRead, PortSet};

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

    /// A query through Korea's registry, on the router's reading ports.
    fn query<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        request: Value,
    ) -> CallFuture<'a>;

    /// A command through Korea's registry, on the router's full ports; Korea computes its plan
    /// again on the reading ports when the request carries the plan's digest.
    fn command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        request: Value,
    ) -> CallFuture<'a>;
}

/// The router `R` with its two ports types and its operations as the flow sees them.
pub(crate) struct Router<R: NeutralRouter> {
    ports: R::Ports,
    command_ports: R::CommandPorts,
    operations: Vec<MountedOperation>,
    router: PhantomData<fn() -> R>,
}

impl<R> Router<R>
where
    R: NeutralRouter<Context = CallContext>,
    R::Ports: FromPortSetRead,
    R::CommandPorts: FromPortSet,
{
    pub(crate) fn mount(ports: &PortSet) -> Self {
        Self {
            ports: R::Ports::from_port_set_read(&ports.read()),
            command_ports: R::CommandPorts::from_port_set(ports),
            operations: mounted_operations::<R>(),
            router: PhantomData,
        }
    }
}

impl<R> MountedRouter for Router<R>
where
    R: NeutralRouter<Context = CallContext>,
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
        request: Value,
    ) -> CallFuture<'a> {
        Box::pin(korea_core::neutral::query::<R>(
            operation_id,
            context,
            &self.ports,
            request,
        ))
    }

    fn command<'a>(
        &'a self,
        operation_id: &'a str,
        context: &'a CallContext,
        request: Value,
    ) -> CallFuture<'a> {
        Box::pin(korea_core::neutral::command::<R>(
            operation_id,
            context,
            &self.ports,
            &self.command_ports,
            request,
        ))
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

            MountedOperation {
                operation_id: operation.operation_id(R::NAMESPACE),
                kind: operation.kind,
                description: operation.description.clone(),
                examples: operation.examples,
                validate_request: operation.validate_request,
                plan,
            }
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
