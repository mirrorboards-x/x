//! The examples of the mounted routers as calls (decision X-19): every example runs as a
//! scenario through the flow and, in the terminal, as a command, and gives its response.
//!
//! An example is a request and a response. What the example does not say, a host's call
//! gives: the network of an operation that reaches one and the key of one that takes a key.
//! A command's example runs with consent given in advance.

use korea_core::neutral::{Identity, NetworkNeed, Value};
use korea_core::routing::Transport;
use x_core::{Cancellation, KeyLabel};

use crate::flow::CallOptions;
use crate::mounted::MountedOperation;
use crate::person::{Consent, PersonAtHost};

/// One example of one operation, ready to be called.
#[derive(Debug, Clone, PartialEq)]
pub struct ExampleCall {
    /// The operation's id in the contract, e.g. `identity.query.show`.
    pub operation_id: String,
    /// The example's name, its file name without `.json`.
    pub name: String,
    pub request: Value,
    pub response: Value,
    pub reaches_a_network: bool,
    pub takes_a_key: bool,
    pub is_a_command: bool,
}

impl ExampleCall {
    /// The call's options on the network `network` with the key `key` where the operation
    /// takes them; consent given in advance.
    pub fn options(&self, network: &str, key: &str) -> CallOptions {
        CallOptions {
            operation_id: self.operation_id.clone(),
            request: self.request.clone(),
            network: self.reaches_a_network.then(|| network.to_owned()),
            key: self
                .takes_a_key
                .then(|| KeyLabel::parse(key).expect("the key of the examples has a valid label")),
            cancellation: Cancellation::new(),
            person: PersonAtHost {
                show_who_acts: None,
                consent: Consent::GivenInAdvance,
            },
        }
    }
}

/// Every example of `operations`, in their order.
pub fn example_calls(operations: &[MountedOperation]) -> Vec<ExampleCall> {
    operations
        .iter()
        .flat_map(|operation| {
            operation.examples.iter().map(move |example| {
                let data = example.data();

                ExampleCall {
                    operation_id: operation.operation_id.clone(),
                    name: example.name.to_owned(),
                    request: data.request,
                    response: data.response.unwrap_or(Value::Null),
                    reaches_a_network: operation.description.network == NetworkNeed::Required,
                    takes_a_key: operation.description.identity != Identity::None,
                    is_a_command: operation.kind == Transport::Command,
                }
            })
        })
        .collect()
}
