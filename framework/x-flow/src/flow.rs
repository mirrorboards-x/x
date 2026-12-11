//! The seven steps of one call (x-spec, "Jeden przebieg wywołania").
//!
//! Cancellation is cooperative: the flow puts the caller's signal in the call's context, to
//! which the ports of the call are bound, and every wait of a port reacts to it. The flow's own
//! wait, the person's answer on a plan, ends at the signal itself.
//!
//! A call ends when [`CallFlow::call`] returns: the flow holds the call's life
//! ([`CallLife`](x_ports::port_set::CallLife)) for the whole call and drops it on every way out,
//! an early return and a panic included, so the ports of the call refuse every operation from
//! then on (`call_ended`).

use std::rc::Rc;

use korea_core::neutral::{
    CallError, Identity, NetworkNeed, NeutralRouter, PLAN_DIGEST_FIELD, PLAN_FIELD, PlanConsent,
    Value,
};
use korea_core::routing::Transport;
use x_core::failures::{KEY_LABEL_INVALID, KEY_REQUIRED, NETWORK_REQUIRED};
use x_core::{CallContext, CallContextOptions, Cancellation, KeyLabel, NamedKey, Network};
use x_ports::port_set::{
    CallBinding, CallPorts, FromCallPorts, FromCallPortsRead, PortSet, SimplePorts,
};
use x_ports::signer::KeyInfo;
use x_ports::signer::failures::KEY_FOR_ANOTHER_CHAIN;

use crate::failures::{
    COMMAND_WITHOUT_PLAN, CONSENT_REFUSED, CONSENT_REQUIRED, KEY_NOT_TAKEN, NETWORK_NOT_TAKEN,
    NETWORK_UNKNOWN,
};
use crate::mounted::{CommandPlan, MountedOperation, MountedRouter, Router, RouterContract};
use crate::person::{Consent, ConsentAnswer, ConsentQuestion, PersonAtHost};
use crate::who_acts::WhoActs;

/// The ports of a host, the networks it knows and the routers it mounts.
pub struct CallFlow {
    ports: PortSet,
    networks: Vec<Network>,
    routers: Vec<Box<dyn MountedRouter>>,
}

/// One call, as a host gives it.
pub struct CallOptions {
    /// The id in the contract, e.g. `identity.query.show`.
    pub operation_id: String,
    /// The request as JSON.
    pub request: Value,
    /// The network named in the call; the flow never picks one (decision X-10).
    pub network: Option<String>,
    /// The label of the acting key named in the call; the flow never picks one (decision X-11).
    pub key: Option<KeyLabel>,
    pub cancellation: Cancellation,
    pub person: PersonAtHost,
}

impl CallFlow {
    /// The flow on the host's simple ports and its networks, with no router yet. The port set is
    /// built here, once, and lives as long as the flow; the ports of each call are derived from
    /// it.
    pub fn new(simple: SimplePorts, networks: Vec<Network>) -> Self {
        Self::on_ports(PortSet::new(simple), networks)
    }

    /// The flow on a port set the host built itself, e.g. with its own limits of the chain's
    /// waits ([`PortSet::with_chain_limits`]).
    pub fn on_ports(ports: PortSet, networks: Vec<Network>) -> Self {
        Self {
            ports,
            networks,
            routers: Vec::new(),
        }
    }

    /// Mounts the router `R`; its two ports types are filled from the ports of each call. Two
    /// routers with one namespace are a mistake in the host's list, so mounting the second
    /// panics.
    pub fn mount<R>(mut self) -> Self
    where
        R: NeutralRouter<Context = CallContext> + 'static,
        R::Ports: FromCallPortsRead + 'static,
        R::CommandPorts: FromCallPorts + 'static,
    {
        let is_mounted = self
            .routers
            .iter()
            .any(|router| router.namespace() == R::NAMESPACE);
        assert!(
            !is_mounted,
            "two routers have the namespace `{}`; a host mounts each router once",
            R::NAMESPACE
        );

        self.routers.push(Box::new(Router::<R>::mount()));

        self
    }

    /// Removes the data keys that expired and wipes them ([`PortSet::sweep_data_keys`]): the call
    /// flow itself does it at every call, and a host that serves for long should call this on a
    /// timer. The timers of the engines and of the S3 host are future work (X-23, X-39, X-42).
    pub fn sweep_data_keys(&self) {
        self.ports.sweep_data_keys();
    }

    /// The networks the host knows.
    pub fn networks(&self) -> &[Network] {
        &self.networks
    }

    /// Every mounted operation, router by router in the order they were mounted.
    pub fn operations(&self) -> Vec<MountedOperation> {
        self.routers
            .iter()
            .flat_map(|router| router.operations().iter().cloned())
            .collect()
    }

    /// Every mounted router's contract, in the order they were mounted.
    pub fn contracts(
        &self,
    ) -> Result<Vec<RouterContract>, korea_core::neutral::contract::ContractError> {
        self.routers
            .iter()
            .map(|router| router.contract())
            .collect()
    }

    /// Runs one query or command through the seven steps.
    pub async fn call(&self, options: CallOptions) -> Result<Value, CallError> {
        // 1. The operation, found among the mounted routers, and its request checked: its key
        // labels first, so a wrong one is `key_label_invalid` wherever it is given.
        let (router, operation) = self.find_operation(&options.operation_id)?;
        refuse_wrong_key_labels(operation, &options.request)?;
        (operation.validate_request)(options.request.clone())?;

        // 2. The network.
        let network = self.network_for(operation, options.network.as_deref())?;

        // 3. The keys: the acting key and every key a field of the request names, a delegated
        // key with the active key of its identity, read from the call's network.
        let acting_key = self.acting_key_for(operation, options.key.as_ref()).await?;
        let named_keys = self.named_keys_for(operation, &options.request).await?;
        if let Some(network) = &network {
            for key in acting_key.iter().chain(&named_keys) {
                refuse_a_key_for_another_chain(key, network)?;
            }
        }
        let delegated = DelegatedKeys {
            ports: &self.ports,
            network: network.as_ref(),
            cancellation: &options.cancellation,
        };
        let acting_key = match acting_key {
            Some(key) => Some(delegated.named_key_of(key).await?),
            None => None,
        };
        let mut resolved = Vec::new();
        for key in named_keys {
            resolved.push(delegated.named_key_of(key).await?);
        }
        let named_keys = resolved;

        // 4. The context, the ports of the call, bound to its network and its context, and who
        // acts shown once. The call lives while `_life` does: on every way out of this function
        // it is dropped, and the call's ports refuse every operation from then on.
        let PersonAtHost {
            show_who_acts,
            consent,
        } = options.person;
        if let (Some(acting_key), Some(show_who_acts)) = (&acting_key, show_who_acts) {
            show_who_acts(&WhoActs {
                label: acting_key.label.to_string(),
                address: acting_key.address().to_string(),
                network: network.as_ref().map(|network| network.name.clone()),
                chain_id: network.as_ref().map(|network| network.chain_id.clone()),
            });
        }
        let context = Rc::new(CallContext::new(CallContextOptions {
            acting_key,
            named_keys,
            cancellation: options.cancellation,
        }));
        let (ports, _life) = self.ports.for_call(CallBinding {
            network,
            context: context.clone(),
        });
        let call = Call {
            router,
            context: &context,
            ports: &ports,
        };

        // 5. and 6. The plan and consent of a command, then the operation.
        let answer = match (&operation.kind, &operation.plan) {
            (Transport::Command, Some(plan)) => {
                run_command(&call, operation, plan, options.request, consent).await
            }
            (Transport::Command, None) => Err(CallError::from(COMMAND_WITHOUT_PLAN.failure(
                format!("the command {} has no plan", operation.operation_id),
            ))),
            (Transport::Query | Transport::Stream, _) => {
                call.invoke(&operation.operation_id, Transport::Query, options.request)
                    .await
            }
        };

        // 7. The result: the response, or the error with the effects the ports reported.
        answer.map_err(|error| error.with_effects(context.effects_as_json()))
    }

    fn find_operation(
        &self,
        operation_id: &str,
    ) -> Result<(&dyn MountedRouter, &MountedOperation), CallError> {
        self.routers
            .iter()
            .find_map(|router| {
                router
                    .operations()
                    .iter()
                    .find(|operation| operation.operation_id == operation_id)
                    .map(|operation| (router.as_ref(), operation))
            })
            .ok_or_else(|| CallError::unknown_operation(operation_id))
    }

    fn network_for(
        &self,
        operation: &MountedOperation,
        named: Option<&str>,
    ) -> Result<Option<Network>, CallError> {
        match (operation.description.network, named) {
            (NetworkNeed::Required, None) => Err(NETWORK_REQUIRED
                .failure(format!(
                    "{} reaches a network; name one with --network",
                    operation.operation_id
                ))
                .into()),
            (NetworkNeed::Required, Some(name)) => self
                .networks
                .iter()
                .find(|network| network.name == name)
                .cloned()
                .map(Some)
                .ok_or_else(|| {
                    NETWORK_UNKNOWN
                        .failure(format!("the host knows no network `{name}`"))
                        .into()
                }),
            (NetworkNeed::None, None) => Ok(None),
            (NetworkNeed::None, Some(name)) => Err(NETWORK_NOT_TAKEN
                .failure(format!(
                    "{} never reaches a network, and `{name}` was named",
                    operation.operation_id
                ))
                .into()),
        }
    }

    async fn acting_key_for(
        &self,
        operation: &MountedOperation,
        named: Option<&KeyLabel>,
    ) -> Result<Option<KeyInfo>, CallError> {
        let label = match (operation.description.identity, named) {
            (Identity::Required, None) => {
                return Err(KEY_REQUIRED
                    .failure(format!(
                        "{} acts with a key; name one with --key",
                        operation.operation_id
                    ))
                    .into());
            }
            (Identity::None, Some(label)) => {
                return Err(KEY_NOT_TAKEN
                    .failure(format!(
                        "{} acts with no key, and `{label}` was named",
                        operation.operation_id
                    ))
                    .into());
            }
            (Identity::None | Identity::Optional, None) => return Ok(None),
            (Identity::Required | Identity::Optional, Some(label)) => label,
        };

        Ok(Some(self.ports.signer().key(label).await?))
    }

    /// The keys the fields of the request of the type `KeyLabel` name, through the signer:
    /// `key_not_found` for a label it does not hold, before anything is sent. Step 1 checked the
    /// request, so such a field holds a label or nothing.
    async fn named_keys_for(
        &self,
        operation: &MountedOperation,
        request: &Value,
    ) -> Result<Vec<KeyInfo>, CallError> {
        let mut keys = Vec::new();

        for field in &operation.key_fields {
            let label = request
                .get(field)
                .and_then(Value::as_str)
                .and_then(|text| KeyLabel::parse(text).ok());
            if let Some(label) = label {
                keys.push(self.ports.signer().key(&label).await?);
            }
        }

        Ok(keys)
    }
}

/// `key_label_invalid` for a field of the request that names a key and holds no key label: text
/// that is no label, or a value that is no text. A field that is missing or `null` names none.
fn refuse_wrong_key_labels(operation: &MountedOperation, request: &Value) -> Result<(), CallError> {
    for field in &operation.key_fields {
        match request.get(field) {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) => {
                KeyLabel::parse(text).map_err(|problem| {
                    KEY_LABEL_INVALID.failure(format!("the field `{field}`: {problem}"))
                })?;
            }
            Some(other) => {
                return Err(KEY_LABEL_INVALID
                    .failure(format!(
                        "the field `{field}` holds {other}, and a key label is text"
                    ))
                    .into());
            }
        }
    }

    Ok(())
}

/// `key_for_another_chain` for a key whose listing excludes the chain of the call's network, so
/// a call whose later transaction that key would sign sends nothing at all.
fn refuse_a_key_for_another_chain(key: &KeyInfo, network: &Network) -> Result<(), CallError> {
    if key.signs_for.admits(network) {
        return Ok(());
    }

    Err(KEY_FOR_ANOTHER_CHAIN
        .failure(format!(
            "the key `{}` signs for {}, and the network {} is the chain {}; nothing was sent",
            key.label,
            key.signs_for.describe(),
            network.name,
            network.chain_id
        ))
        .into())
}

/// What step 3 resolves a delegated key with: the call's network, read through ports of the
/// call bound to no key, and the call's cancellation.
struct DelegatedKeys<'call> {
    ports: &'call PortSet,
    network: Option<&'call Network>,
    cancellation: &'call Cancellation,
}

impl DelegatedKeys<'_> {
    /// The key as the context names it. A delegated key acts for the active key its identity
    /// has on the call's network now, which the flow reads once per call, before the operation
    /// runs (decision X-29): `approval_out_of_scope` when there is no such identity or it has no
    /// active key, and `network_required` for a call that reaches no network.
    async fn named_key_of(&self, key: KeyInfo) -> Result<NamedKey, CallError> {
        let delegated = match key.delegation {
            None => None,
            Some(delegation) => {
                let network = self.network.ok_or_else(|| {
                    NETWORK_REQUIRED.failure(format!(
                        "the delegated key `{}` acts for the active key of the identity {}, \
                         which x reads from a network; name one with --network",
                        key.label, delegation.identity
                    ))
                })?;
                let context = Rc::new(CallContext::new(CallContextOptions {
                    acting_key: None,
                    named_keys: Vec::new(),
                    cancellation: self.cancellation.clone(),
                }));
                let (ports, _life) = self.ports.for_call(CallBinding {
                    network: Some(network.clone()),
                    context,
                });

                Some(
                    ports
                        .chain
                        .reading()
                        .delegated(&key.label, delegation)
                        .await?,
                )
            }
        };

        Ok(NamedKey {
            label: key.label,
            public_key: key.public_key,
            delegated,
        })
    }
}

/// One call's router, context and ports: what step 6 runs an operation with.
struct Call<'call> {
    router: &'call dyn MountedRouter,
    context: &'call CallContext,
    ports: &'call CallPorts,
}

impl Call<'_> {
    /// Step 6 for one operation of the call. A call cancelled before the operation starts ends
    /// here.
    async fn invoke(
        &self,
        operation_id: &str,
        kind: Transport,
        request: Value,
    ) -> Result<Value, CallError> {
        if self.context.cancellation().is_cancelled() {
            return Err(x_core::Failure::cancelled().into());
        }

        match kind {
            Transport::Command => {
                self.router
                    .command(operation_id, self.context, self.ports, request)
                    .await
            }
            Transport::Query | Transport::Stream => {
                self.router
                    .query(operation_id, self.context, self.ports, request)
                    .await
            }
        }
    }
}

/// Steps 5 and 6 for a command. A command whose plan needs no consent and one consented to in
/// advance run at once; for the others the flow calls the plan, asks the person and calls the
/// command with the plan's digest, which Korea checks against the plan computed again.
async fn run_command(
    call: &Call<'_>,
    operation: &MountedOperation,
    plan: &CommandPlan,
    mut request: Value,
    consent: Consent,
) -> Result<Value, CallError> {
    let command_id = &operation.operation_id;

    if plan.consent == PlanConsent::NotRequired {
        return call.invoke(command_id, Transport::Command, request).await;
    }

    let ask = match consent {
        Consent::GivenInAdvance => {
            return call.invoke(command_id, Transport::Command, request).await;
        }
        Consent::NobodyToAsk => return Err(nobody_to_ask(command_id)),
        Consent::Ask(ask) => ask,
    };

    let shown_plan = call
        .invoke(&plan.operation_id, Transport::Query, request.clone())
        .await?;
    let digest = shown_plan[PLAN_FIELD]["digest"].clone();

    let question = ConsentQuestion {
        command_id: command_id.clone(),
        plan_id: plan.operation_id.clone(),
        plan: shown_plan,
    };
    let answer = call
        .context
        .until_cancelled(async { Ok(ask(question).await) })
        .await?;

    match answer {
        ConsentAnswer::Given => {}
        ConsentAnswer::Refused => {
            return Err(CONSENT_REFUSED
                .failure(format!(
                    "the person did not consent to the plan of {command_id}; nothing was changed"
                ))
                .into());
        }
        ConsentAnswer::NobodyToAsk => return Err(nobody_to_ask(command_id)),
    }

    if let Some(fields) = request.as_object_mut() {
        fields.insert(PLAN_DIGEST_FIELD.to_owned(), digest);
    }

    call.invoke(command_id, Transport::Command, request).await
}

fn nobody_to_ask(command_id: &str) -> CallError {
    CONSENT_REQUIRED
        .failure(format!(
            "the plan of {command_id} needs a person's consent and there is nobody to ask; \
             nothing was changed"
        ))
        .into()
}
